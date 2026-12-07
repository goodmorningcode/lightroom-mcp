local J=require 'JSON'
local U=require 'Util'
local Context=require 'DevelopContext'
local Tasks=import 'LrTasks'
local Path=import 'LrPathUtils'
local Geometry=require 'MaskGeometry'
local M={}
local required={'getAllMasks','getSelectedMask','selectMask','goToMasking','getValue','getRange','setValue','createNewMask','deleteMask','invertMask','stopTracking','selectTool'}
local keys={}
for _,tool in ipairs(J.decode(U.read(Path.child(_PLUGIN.path,'tools.json')))) do
    if tool.name=='set_mask_settings' then for key in pairs(tool.validation.properties.settings.properties) do keys[#keys+1]=key end end
end
table.sort(keys)
function M.supported()return Context.supported(required)end
local function open(a,ctx)
    local s=Context.open(a,required,ctx);s.enter('goToMasking');return s
end
local function masks(s)
    local raw=s.call('getAllMasks') or {};local out=J.array()
    U.check(type(raw)=='table' and (#raw>0 or next(raw)==nil),'UNSUPPORTED_MASK_DATA','Lightroom returned an unrecognized mask list')
    for _,mask in ipairs(raw) do
        U.check(type(mask)=='table' and type(mask.ID)=='string' and type(mask.Tools)=='table','UNSUPPORTED_MASK_DATA','Lightroom returned an unrecognized mask structure')
        out[#out+1]={id=mask.ID,name=mask.Name or J.null,hidden=mask.Hidden or false,tools=U.clone(mask.Tools)}
    end
    table.sort(out,function(a,b)return a.id<b.id end);return out
end
local function select(s,id)
    local found=false;for _,mask in ipairs(masks(s)) do if mask.id==id then found=true end end
    U.check(found,'MASK_NOT_FOUND','Mask ID does not belong to this photo; refresh list_masks')
    s.call('selectMask',id)
    U.check(s.call('getSelectedMask')==id,'MASK_SELECTION_FAILED','Lightroom did not select the requested mask')
end
local function guardMask(s,id)
    U.check(s.call('getSelectedMask')==id,'MASK_SELECTION_CHANGED','Selected mask changed; inspect results before retrying')
end
local function settings(s,id)
    local values,ranges={},{}
    for _,key in ipairs(keys) do
        guardMask(s,id)
        local ok,value,lo,hi=Tasks.pcall(function()
            local v=s.call('getValue',key);local low,high=s.call('getRange',key);return v,low,high
        end)
        s.guard()
        if ok and type(value)=='number' and type(lo)=='number' and type(hi)=='number' then
            values[key]=value;ranges[key]={minimum=lo,maximum=hi}
        end
    end
    guardMask(s,id);return values,ranges
end
function M.list(a,ctx)
    local s=open(a,ctx);local rows=masks(s);local shapes,approximate=Geometry.readAll(s.photo,a.space)
    for _,mask in ipairs(rows) do mask.geometry=shapes[mask.id] end
    return {photo_ref=s.photo_ref,masks=rows,selected_mask=s.call('getSelectedMask') or J.null,space=a.space or 'displayed',geometry_approximate=approximate}
end
function M.get(a,ctx)
    local s=open(a,ctx);select(s,a.mask_id);local values,ranges=settings(s,a.mask_id)
    local geometry,approximate=Geometry.read(s.photo,a.mask_id,a.space)
    return {photo_ref=s.photo_ref,mask_id=a.mask_id,settings=values,ranges=ranges,geometry=geometry or J.null,space=a.space or 'displayed',geometry_approximate=approximate}
end
function M.set(a,ctx)
    local s=open(a,ctx);select(s,a.mask_id);local values,ranges=settings(s,a.mask_id)
    U.expect(values,a.expected_settings)
    local ordered={}
    for key,value in pairs(a.settings) do
        local range=ranges[key];U.check(range,'SETTING_UNAVAILABLE','Local adjustment unavailable: '..key)
        U.check(value>=range.minimum and value<=range.maximum,'INVALID_ARGUMENT',key..' is outside the current SDK range')
        ordered[#ordered+1]=key
    end
    table.sort(ordered);s.snapshot()
    -- Snapshot creation can yield; reject a concurrent local edit before changing values.
    local current=settings(s,a.mask_id);U.expect(current,a.expected_settings)
    for _,key in ipairs(ordered) do guardMask(s,a.mask_id);s.call('setValue',key,a.settings[key]) end
    -- Finish Lightroom's deferred local edit before returning: a following export
    -- or geometry write must observe the committed mask state, not old sliders.
    Geometry.commitLocal(s);s.call('goToMasking');select(s,a.mask_id)
    local after,afterRanges=settings(s,a.mask_id)
    for key,value in pairs(a.settings) do U.check(U.equal(after[key],value),'MASK_READBACK_MISMATCH','Local setting was not confirmed; inspect mask before retrying: '..key) end
    return {photo_ref=s.photo_ref,mask_id=a.mask_id,settings=after,ranges=afterRanges,snapshot_name=s.snapshot_name or J.null}
end
function M.geometry(a,ctx)
    local s=open(a,ctx);select(s,a.mask_id);return Geometry.write(s,a,ctx,false)
end
-- Documented LrDevelopController component operations (Lightroom Classic 13+).
local COMBINE={add='addToCurrentMask',subtract='subtractFromCurrentMask',intersect='intersectWithCurrentMask'}
-- createNewMask(maskType, maskSubtype) with documented aiSelection subtypes; third
-- value: minimum Lightroom Classic major version (people SDK 12, others SDK 11).
-- Range masks are left out: Lightroom waits for a click on the photo.
local KIND={subject={'aiSelection','subject',11},sky={'aiSelection','sky',11},background={'aiSelection','background',11},people={'aiSelection','people',12}}
local function missing(a,generic)
    return a.mask_type=='people' and 'Lightroom found no people in this photo or is still computing.' or generic
end
local function kind(a)
    local k=KIND[a.mask_type]
    U.check(U.atLeast(k[3],0),'UNSUPPORTED_FEATURE',a.mask_type..' masks need Lightroom Classic '..k[3]..' or later')
    return k
end
local function combine(s,a,ctx,k)
    local fn=COMBINE[a.operation]
    U.check(Context.supported({fn}),'UNSUPPORTED_FEATURE','This Lightroom version cannot combine mask components')
    U.expect(s.photo:getDevelopSettings(),a.expected_settings)
    select(s,a.mask_id)
    local function current()
        local ids,target={},nil
        for _,mask in ipairs(masks(s)) do ids[#ids+1]=mask.id;if mask.id==a.mask_id then target=mask end end
        return target,#ids
    end
    local before,count=current();local tools=#before.tools
    s.snapshot();U.expect(s.photo:getDevelopSettings(),a.expected_settings);select(s,a.mask_id)
    if ctx then ctx.progress('detect_mask') end
    s.call(fn,k[1],k[2])
    -- While detection runs, Lightroom's controller list can be briefly incomplete
    -- or empty; only the final state counts. Polling is not a retry: nothing is
    -- written again.
    local n=count
    for _=1,100 do
        local target;target,n=current()
        if target and n==count and #target.tools>tools then return {photo_ref=s.photo_ref,mask_id=a.mask_id,mask=target,operation=a.operation,snapshot_name=s.snapshot_name or J.null} end
        Tasks.sleep(.1)
    end
    local stored=s.photo:getDevelopSettings().MaskGroupBasedCorrections
    U.fail('MASK_CREATION_UNCONFIRMED',missing(a,'Lightroom did not add a component in time.')..' It may still finish; inspect list_masks before retrying (masks before '..count..', after '..n..', catalog '..(type(stored)=='table' and #stored or 0)..')')
end
function M.create(a,ctx)
    local geometric=a.mask_type=='radial' or a.mask_type=='linear'
    -- Version check before the photo is selected: an unsupported type changes nothing.
    local k=not geometric and kind(a)
    local s=open(a,ctx)
    U.check((a.operation==nil)==(a.mask_id==nil),'INVALID_ARGUMENT','operation and mask_id go together')
    U.check(not (geometric and a.operation),'INVALID_ARGUMENT','Radial and linear masks cannot be combined into an existing mask')
    if geometric then return Geometry.write(s,a,ctx,true) end
    U.check(not a.geometry,'INVALID_ARGUMENT','Only radial and linear masks accept geometry')
    if a.operation then return combine(s,a,ctx,k) end
    U.expect(s.photo:getDevelopSettings(),a.expected_settings)
    local before={};for _,mask in ipairs(masks(s)) do before[mask.id]=true end
    s.snapshot();U.expect(s.photo:getDevelopSettings(),a.expected_settings);s.guard()
    if ctx then ctx.progress('detect_mask') end
    s.call('createNewMask',k[1],k[2])
    for _=1,100 do
        local added=J.array();for _,mask in ipairs(masks(s)) do if not before[mask.id] then added[#added+1]=mask end end
        if #added==1 and #added[1].tools>0 then return {photo_ref=s.photo_ref,mask_id=added[1].id,mask=added[1],snapshot_name=s.snapshot_name or J.null} end
        U.check(#added<=1,'MASK_CREATION_UNCONFIRMED','Multiple masks appeared; inspect list_masks before retrying')
        Tasks.sleep(.1)
    end
    U.fail('MASK_CREATION_UNCONFIRMED',missing(a,'AI detection did not produce a mask in time.')..' It may still finish; inspect list_masks before retrying')
end
function M.delete(a,ctx)
    local s=open(a,ctx);select(s,a.mask_id);s.snapshot();guardMask(s,a.mask_id);s.call('deleteMask',a.mask_id)
    for _,mask in ipairs(masks(s)) do U.check(mask.id~=a.mask_id,'MASK_DELETE_UNCONFIRMED','Mask still exists; inspect before retrying') end
    return {photo_ref=s.photo_ref,mask_id=a.mask_id,deleted=true,snapshot_name=s.snapshot_name or J.null}
end
function M.invert(a,ctx)
    local s=open(a,ctx);select(s,a.mask_id);s.snapshot();guardMask(s,a.mask_id)
    U.check(s.call('invertMask',a.mask_id)==true,'MASK_INVERT_UNCONFIRMED','Lightroom did not confirm inversion; inspect before retrying')
    return {photo_ref=s.photo_ref,mask_id=a.mask_id,inverted=true,snapshot_name=s.snapshot_name or J.null,masks=masks(s)}
end
return M
