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
    if tool.name=='set_mask_settings' then for key in pairs(tool.inputSchema.properties.settings.properties) do keys[#keys+1]=key end end
end
table.sort(keys)
function M.supported()return Context.supported(required)end
local function open(a,ctx)
    local s=Context.open(a,required,ctx);s.call('goToMasking');return s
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
    local s=open(a,ctx);return {photo_ref=s.photo_ref,masks=masks(s),selected_mask=s.call('getSelectedMask') or J.null}
end
function M.get(a,ctx)
    local s=open(a,ctx);select(s,a.mask_id);local values,ranges=settings(s,a.mask_id)
    return {photo_ref=s.photo_ref,mask_id=a.mask_id,settings=values,ranges=ranges,geometry=Geometry.read(s.photo,a.mask_id) or J.null}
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
function M.create(a,ctx)
    local s=open(a,ctx)
    if a.mask_type=='radial' or a.mask_type=='linear' then return Geometry.write(s,a,ctx,true) end
    U.check(not a.geometry,'INVALID_ARGUMENT','AI masks do not accept geometry')
    U.expect(s.photo:getDevelopSettings(),a.expected_settings)
    local before={};for _,mask in ipairs(masks(s)) do before[mask.id]=true end
    s.snapshot();U.expect(s.photo:getDevelopSettings(),a.expected_settings);s.guard()
    if ctx then ctx.progress('detect_mask') end
    s.call('createNewMask','aiSelection',a.mask_type)
    for _=1,100 do
        local added=J.array();for _,mask in ipairs(masks(s)) do if not before[mask.id] then added[#added+1]=mask end end
        if #added==1 and #added[1].tools>0 then return {photo_ref=s.photo_ref,mask_id=added[1].id,mask=added[1],snapshot_name=s.snapshot_name or J.null} end
        U.check(#added<=1,'MASK_CREATION_UNCONFIRMED','Multiple masks appeared; inspect list_masks before retrying')
        Tasks.sleep(.1)
    end
    U.fail('MASK_CREATION_UNCONFIRMED','AI detection did not produce a mask in time. It may still finish; inspect list_masks before retrying')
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
