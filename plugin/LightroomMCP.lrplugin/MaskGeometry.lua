-- Geometry is serialized Camera Raw state, not a documented controller setter.
-- Keep this narrow: one geometric component, full-list preservation and readback.
local C=require 'Catalog'
local U=require 'Util'
local J=require 'JSON'
local UUID=import 'LrUUID'
local Tasks=import 'LrTasks'
local G={}
local field='MaskGroupBasedCorrections'
local function dimensions(photo)
    local w,h=photo:getRawMetadata('width'),photo:getRawMetadata('height')
    U.check(type(w)=='number' and type(h)=='number' and w>0 and h>0,'GEOMETRY_UNAVAILABLE','Native photo dimensions are unavailable')
    return w,h
end
local function atan2(y,x)
    if x>0 then return math.atan(y/x) end
    if x<0 then return math.atan(y/x)+(y>=0 and math.pi or -math.pi) end
    return y>=0 and math.pi/2 or -math.pi/2
end
local function component(group)
    local ms=group.CorrectionMasks
    if type(ms)~='table' or #ms~=1 then return nil end
    local m=ms[1]
    if m.What=='Mask/CircularGradient' or m.What=='Mask/Gradient' then return m end
end
local function locate(groups,id)
    for _,g in ipairs(groups or {}) do if g.CorrectionID==id then return g end end
    U.fail('MASK_NOT_FOUND','Mask ID does not belong to this photo; refresh list_masks')
end
function G.decode(photo,group)
    local m=component(group);if not m then return nil end
    local w,h=dimensions(photo)
    if m.What=='Mask/CircularGradient' then
        for _,k in ipairs({'Left','Right','Top','Bottom','Angle','Feather'}) do if type(m[k])~='number' then return nil end end
        local a=math.rad(m.Angle);local dx=(m.Right-m.Left)*w;local dy=(m.Bottom-m.Top)*h
        return {type='radial',center_x=(m.Left+m.Right)/2,center_y=(m.Top+m.Bottom)/2,
            width=(dx*math.cos(a)+dy*math.sin(a))/w,height=(-dx*math.sin(a)+dy*math.cos(a))/h,angle=m.Angle,feather=m.Feather}
    end
    for _,k in ipairs({'FullX','FullY','ZeroX','ZeroY'}) do if type(m[k])~='number' then return nil end end
    local dx=(m.ZeroX-m.FullX)*w;local dy=(m.ZeroY-m.FullY)*h
    return {type='linear',center_x=(m.FullX+m.ZeroX)/2,center_y=(m.FullY+m.ZeroY)/2,
        angle=math.deg(atan2(dy,dx)),feather=math.sqrt(dx*dx+dy*dy)/h}
end
-- Displayed frame: the photo as previewed, after orientation and crop (not perspective).
-- Lightroom stores mask geometry in uncropped native coordinates; crop corners are
-- native too, rotated by CropAngle about the crop center. All mapping is in pixels.
local ORIENT={'AB','BA','CD','DC','AD','DA','CB','BC'}
local CORNER={A={0,0},B={1,0},C={1,1},D={0,1}}
local NEXT={A='BD',B='AC',C='BD',D='AC'}
local PERSPECTIVE={'PerspectiveVertical','PerspectiveHorizontal','PerspectiveRotate','PerspectiveAspect','PerspectiveX','PerspectiveY','PerspectiveUpright'}
local function round(v)return math.floor(v*1e6+.5)/1e6 end
local function wrap(a)a=(a+180)%360-180;if a<=-180 then a=a+360 end;return a end
function G.frame(photo,settings)
    local w,h=dimensions(photo);settings=settings or photo:getDevelopSettings()
    local o=photo:getRawMetadata('orientation')
    if type(o)=='number' then o=ORIENT[o] end
    if type(o)~='string' or not o:match('^[ABCD][ABCD]$') or not NEXT[o:sub(1,1)]:find(o:sub(2,2),1,true) then o='AB' end
    local x,y=o:sub(1,1),o:sub(2,2);local n=NEXT[x];local z=n:sub(1,1)==y and n:sub(2,2) or n:sub(1,1)
    local X,Y,Z=CORNER[x],CORNER[y],CORNER[z]
    local l,t=settings.CropLeft or 0,settings.CropTop or 0;local r,b=settings.CropRight or 1,settings.CropBottom or 1
    local th=math.rad(settings.CropAngle or 0);local e1={math.cos(th),math.sin(th)};local e2={-e1[2],e1[1]}
    local dx,dy=(r-l)*w,(b-t)*h;local cw,ch=dx*e1[1]+dy*e1[2],dx*e2[1]+dy*e2[2]
    local cx,cy=(l+r)/2*w,(t+b)/2*h
    -- Native pixel position of crop-local fractions (p,q), before orientation.
    local function native(p,q)return cx+(p-.5)*cw*e1[1]+(q-.5)*ch*e2[1],cy+(p-.5)*cw*e1[2]+(q-.5)*ch*e2[2] end
    local function at(u,v)return native(X[1]+u*(Y[1]-X[1])+v*(Z[1]-X[1]),X[2]+u*(Y[2]-X[2])+v*(Z[2]-X[2])) end
    local ox,oy=at(0,0);local ux,uy=at(1,0);local vx,vy=at(0,1)
    local f={w=w,h=h,o={ox,oy},u={ux-ox,uy-oy},v={vx-ox,vy-oy}}
    f.W=math.sqrt(f.u[1]^2+f.u[2]^2);f.H=math.sqrt(f.v[1]^2+f.v[2]^2)
    U.check(f.W>0 and f.H>0,'GEOMETRY_UNAVAILABLE','Crop has no area')
    for _,k in ipairs(PERSPECTIVE) do local v=settings[k];if type(v)=='number' and v~=0 then f.approximate=true end end
    if type(settings.PerspectiveScale)=='number' and settings.PerspectiveScale~=100 then f.approximate=true end
    return f
end
-- Displayed pixel vector <-> native pixel vector (an isometry: rotation and/or mirror).
local function toNativeVec(f,a,b)return (f.u[1]*a/f.W+f.v[1]*b/f.H),(f.u[2]*a/f.W+f.v[2]*b/f.H) end
local function toDisplayVec(f,a,b)return (a*f.u[1]+b*f.u[2])/f.W,(a*f.v[1]+b*f.v[2])/f.H end
local function toNativePoint(f,u,v)local a,b=toNativeVec(f,u*f.W,v*f.H);return (f.o[1]+a)/f.w,(f.o[2]+b)/f.h end
local function toDisplayPoint(f,x,y)local a,b=toDisplayVec(f,x*f.w-f.o[1],y*f.h-f.o[2]);return a/f.W,b/f.H end
-- Displayed linear angle 0 = strongest at the top fading downward; positive turns clockwise.
function G.toNative(f,g)
    local n={type=g.type,feather=g.feather};n.center_x,n.center_y=toNativePoint(f,g.center_x,g.center_y)
    local a=math.rad(g.angle)
    if g.type=='radial' then
        local x,y=toNativeVec(f,math.cos(a),math.sin(a));n.angle=wrap(math.deg(atan2(y,x)))
        n.width=g.width*f.W/f.w;n.height=g.height*f.H/f.h
    else
        local len=g.feather*f.H;local x,y=toNativeVec(f,-math.sin(a)*len,math.cos(a)*len)
        n.angle=wrap(math.deg(atan2(y,x)));n.feather=math.sqrt(x*x+y*y)/f.h
    end
    return n
end
function G.toDisplay(f,n)
    local g={type=n.type};g.center_x,g.center_y=toDisplayPoint(f,n.center_x,n.center_y)
    local a=math.rad(n.angle)
    if n.type=='radial' then
        local x,y=toDisplayVec(f,math.cos(a),math.sin(a));g.angle=wrap(math.deg(atan2(y,x)))
        g.width=n.width*f.w/f.W;g.height=n.height*f.h/f.H;g.feather=n.feather
    else
        local len=n.feather*f.h;local x,y=toDisplayVec(f,math.cos(a)*len,math.sin(a)*len)
        g.angle=wrap(math.deg(atan2(-x,y)));g.feather=math.sqrt(x*x+y*y)/f.H
    end
    for k,v in pairs(g) do if type(v)=='number' then g[k]=round(v) end end
    return g
end
function G.present(f,n,space)
    if not n then return nil end
    if space=='native' then return n end
    return G.toDisplay(f,n)
end
function G.read(photo,id,space)
    local settings=photo:getDevelopSettings()
    for _,group in ipairs(settings[field] or {}) do
        if group.CorrectionID==id then local f=G.frame(photo,settings);return G.present(f,G.decode(photo,group),space),f.approximate or nil end
    end
    return nil
end
function G.readAll(photo,space)
    local settings=photo:getDevelopSettings();local out={};local f
    for _,group in ipairs(settings[field] or {}) do
        if group.CorrectionID and component(group) then
            f=f or G.frame(photo,settings);out[group.CorrectionID]=G.present(f,G.decode(photo,group),space)
        end
    end
    return out,f and f.approximate or nil
end
local function encode(photo,g,m)
    local w,h=dimensions(photo);local a=math.rad(g.angle)
    if g.type=='radial' then
        local dx=(g.width*w*math.cos(a)-g.height*h*math.sin(a))/2
        local dy=(g.width*w*math.sin(a)+g.height*h*math.cos(a))/2
        m.What='Mask/CircularGradient';m.Left=g.center_x-dx/w;m.Right=g.center_x+dx/w
        m.Top=g.center_y-dy/h;m.Bottom=g.center_y+dy/h;m.Angle=g.angle;m.Feather=g.feather
    else
        local dx=g.feather*h*math.cos(a)/2;local dy=g.feather*h*math.sin(a)/2
        m.What='Mask/Gradient';m.FullX=g.center_x-dx/w;m.ZeroX=g.center_x+dx/w
        m.FullY=g.center_y-dy/h;m.ZeroY=g.center_y+dy/h
    end
end
-- Exact identity/state comparison for concurrency, including IDs (U.equal intentionally ignores IDs).
local function same(a,b)
    if type(a)~=type(b) then return false end
    if type(a)~='table' then return a==b end
    for k,v in pairs(a) do if not same(v,b[k]) then return false end end
    for k in pairs(b) do if a[k]==nil then return false end end
    return true
end
local function matches(a,b)
    if not a or a.type~=b.type then return false end
    for k,v in pairs(b) do
        if type(v)=='number' then
            local delta=math.abs(a[k]-v)
            if k=='angle' then delta=math.abs((a[k]-v+180)%360-180) end
            if delta>1e-4 then return false end
        elseif a[k]~=v then return false end
    end
    return true
end
local function freshGroup(photo,g)
    local id=UUID.generateUUID()
    local m={MaskID=UUID.generateUUID(),MaskSyncID=UUID.generateUUID():gsub('-',''),MaskName=g.type=='radial' and 'Radial Gradient' or 'Linear Gradient',
        MaskActive=true,MaskBlendMode=0,MaskInverted=false,MaskValue=1}
    if g.type=='radial' then m.Version=2;m.Flipped=true;m.Midpoint=50;m.Roundness=0 end
    encode(photo,g,m)
    local group={What='Correction',CorrectionID=id,CorrectionSyncID=UUID.generateUUID():gsub('-',''),CorrectionName='MCP '..g.type..' mask',
        CorrectionActive=true,CorrectionAmount=1,CorrectionReferenceX=g.center_x,CorrectionReferenceY=g.center_y,CorrectionMasks={m},LocalCurveRefineSaturation=100,LocalToningHue=240}
    for _,k in ipairs({'Blacks2012','Brightness','Clarity','Clarity2012','Contrast','Contrast2012','Defringe','Dehaze','Exposure','Exposure2012','Grain','Highlights2012','Hue','LuminanceNoise','Moire','Saturation','Shadows2012','Sharpness','Temperature','Texture','Tint','ToningSaturation','Whites2012'}) do group['Local'..k]=0 end
    return group
end
local function controllerHas(s,groups)
    local visible=s.call('getAllMasks') or {}
    if #visible~=#groups then return false end
    local ids={};for _,mask in ipairs(visible) do ids[mask.ID]=true end
    for _,g in ipairs(groups) do if not ids[g.CorrectionID] then return false end end
    return true
end
local function settledState(s)
    -- Controller slider writes are published asynchronously to catalog state. Two
    -- quiet intervals prevent an older slider update from overwriting a new group.
    local previous,stable=nil,0
    for _=1,30 do
        s.guard();local current=U.clone(s.photo:getDevelopSettings())
        if previous and same(current[field],previous[field]) and current.EnableMaskGroupBasedCorrections==previous.EnableMaskGroupBasedCorrections then stable=stable+1 else stable=0 end
        if stable>=2 then return current end
        previous=current;Tasks.sleep(.1)
    end
    U.fail('MASK_STATE_UNSETTLED','Mask controller/catalog state is still changing; inspect before editing geometry')
end
function G.commitLocal(s)
    -- Commit the controller's local slider tracking state before replacing the
    -- serialized mask list; otherwise its deferred commit can restore an old list.
    s.call('stopTracking',true)
    s.call('selectTool','loupe')
    return settledState(s)
end
function G.write(s,a,ctx,creating)
    local before=G.commitLocal(s);U.expect(before,a.expected_settings)
    local groups=U.clone(before[field] or {})
    U.check(type(groups)=='table' and (#groups>0 or next(groups)==nil),'UNSUPPORTED_MASK_DATA','Unrecognized mask group structure')
    local id,group
    local f=G.frame(s.photo,before);local space=a.space or 'displayed'
    local function shaped(g,kind)
        g=U.clone(g);U.check(g.type==nil or g.type==kind,'INVALID_ARGUMENT','geometry.type must be '..kind);g.type=kind
        U.check((g.width~=nil)==(kind=='radial') and (g.height~=nil)==(kind=='radial'),'INVALID_ARGUMENT',kind=='radial' and 'Radial geometry needs width and height' or 'Linear geometry has no width or height')
        U.check(kind=='radial' or g.feather>0,'INVALID_ARGUMENT','Linear feather must be above 0')
        return g
    end
    local native
    if creating then
        local g=shaped(a.geometry,a.mask_type);native=space=='native' and g or G.toNative(f,g)
        U.check(before.EnableMaskGroupBasedCorrections~=false,'MASKS_DISABLED','Enable masking in Lightroom before adding a mask')
        group=freshGroup(s.photo,native);id=group.CorrectionID;groups[#groups+1]=group
    else
        id=a.mask_id;group=locate(groups,id)
        local previous=G.decode(s.photo,group)
        U.check(previous,'UNSUPPORTED_MASK_GEOMETRY','Only a single radial/linear component can be positioned')
        local g=shaped(a.geometry,previous.type);native=space=='native' and g or G.toNative(f,g)
        U.check(matches(G.present(f,previous,space),shaped(a.expected_geometry,previous.type)),'STALE_EDIT','Mask geometry changed; inspect before retrying')
        local mask=component(group)
        encode(s.photo,native,mask)
        -- Camera Raw caches the rendered shape by its sync identity. Keep user-visible
        -- mask/component IDs stable, but invalidate that cache after geometry changes.
        mask.MaskSyncID=UUID.generateUUID():gsub('-','')
        group.CorrectionSyncID=UUID.generateUUID():gsub('-','')
        group.CorrectionReferenceX=native.center_x;group.CorrectionReferenceY=native.center_y
    end
    s.snapshot()
    local current=s.photo:getDevelopSettings()
    U.check(same(current[field],before[field]) and current.EnableMaskGroupBasedCorrections==before.EnableMaskGroupBasedCorrections,'STALE_EDIT','Masks changed before geometry write')
    U.expect(current,a.expected_settings);s.guard()
    if ctx then ctx.progress('apply_mask_geometry') end
    C.write(s.catalog,'Lightroom MCP mask geometry',function()
        s.guard();s.photo:applyDevelopSettings(U.sdk({[field]=groups}),'Lightroom MCP: mask geometry')
    end)
    Tasks.sleep(.1);s.call('goToMasking')
    -- Camera Raw can publish its controller list before the catalog settings settle.
    local verified=0
    for _=1,30 do
        s.guard();local after=s.photo:getDevelopSettings();local actual=after[field] or {}
        local byId,unidentified={}
        for _,g in ipairs(actual) do
            if g.CorrectionID==nil then unidentified=g else byId[g.CorrectionID]=g end
        end
        local found=byId[id]
        local preserved=#actual==#groups
        for _,old in ipairs(before[field] or {}) do
            if old.CorrectionID~=id then
                local retained=byId[old.CorrectionID]
                if old.CorrectionID==nil then retained=unidentified end
                if not same(old,retained) then preserved=false end
            end
        end
        local adjustments=true
        if found then for k,v in pairs(group) do
            if k~='CorrectionMasks' and k~='CorrectionReferenceX' and k~='CorrectionReferenceY' and not U.equal(v,found[k]) then adjustments=false end
        end end
        local geometry=found and G.decode(s.photo,found)
        if geometry and matches(geometry,native) and preserved and adjustments and controllerHas(s,actual) then
            verified=verified+1
        else verified=0 end
        if verified>=3 then
            return {photo_ref=s.photo_ref,mask_id=id,geometry=G.present(f,geometry,space),space=space,geometry_approximate=f.approximate or nil,snapshot_name=s.snapshot_name or J.null}
        end
        Tasks.sleep(.1)
    end
    U.fail('MASK_GEOMETRY_UNCONFIRMED','Geometry/preservation readback failed; inspect masks and snapshot before retrying')
end
return G
