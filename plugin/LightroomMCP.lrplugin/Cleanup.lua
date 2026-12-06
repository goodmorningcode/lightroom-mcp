local J=require 'JSON'
local U=require 'Util'
local Context=require 'DevelopContext'
local Tasks=import 'LrTasks'
local R={}
local required={'getAllSpots','goToRemove','setSelectedSpotIndex','getSelectedSpotIndex','getSelectedSpotParams','getSelectedSpotType','deleteSelectedSpot','moveSelectedSpot','setSelectedSpotType'}
function R.supported()return Context.supported(required)end
local function spots(s)
    local raw=s.call('getAllSpots') or {};local out=J.array()
    U.check(type(raw)=='table' and (#raw>0 or next(raw)==nil),'UNSUPPORTED_CLEANUP_DATA','Lightroom returned an unrecognized cleanup list')
    for i,spot in ipairs(raw) do out[#out+1]={spot_index=i,spot=U.clone(spot)} end
    return out
end
local function select(s,index)
    local rows=spots(s);U.check(rows[index],'SPOT_NOT_FOUND','Cleanup spot index does not exist; refresh list_cleanup_spots')
    s.call('goToRemove')
    local ok,message=s.call('setSelectedSpotIndex',index)
    U.check(ok==true,'SPOT_SELECTION_FAILED',message or 'Lightroom did not select this cleanup spot')
    U.check(s.call('getSelectedSpotIndex')==index,'SPOT_SELECTION_CHANGED','Cleanup selection changed; inspect before retrying')
end
local function state(s,index)
    U.check(s.call('getSelectedSpotIndex')==index,'SPOT_SELECTION_CHANGED','Cleanup selection changed; inspect before retrying')
    local rows=spots(s);U.check(rows[index],'SPOT_NOT_FOUND','Cleanup spot no longer exists')
    local kind,generative=s.call('getSelectedSpotType')
    return {photo_ref=s.photo_ref,spot_index=index,spot=rows[index].spot,
        parameters=U.clone(s.call('getSelectedSpotParams') or {}),spot_type=kind or J.null,generative=generative or false}
end
local function precondition(s,a)
    local result=state(s,a.spot_index)
    U.check(U.equal(result.spot,a.expected_spot),'STALE_SPOT','Cleanup spot changed; refresh get_cleanup_spot before editing')
    return result
end
function R.open(a,ctx)
    local eye=a.tool=='red_eye' or a.tool=='pet_eye'
    local method=eye and 'goToEyeCorrection' or 'goToRemove'
    local s=Context.open(a,{method},ctx);s.enter(method,a.tool)
    return {photo_ref=s.photo_ref,tool=a.tool,requires_user_interaction=true,correction_applied=false,
        message=eye and 'Click or drag over the eye in Lightroom to apply the correction.' or 'Draw over the area in Lightroom to create a cleanup correction.'}
end
function R.list(a,ctx)
    local s=Context.open(a,required,ctx);return {photo_ref=s.photo_ref,spots=spots(s)}
end
function R.get(a,ctx)
    local s=Context.open(a,required,ctx);select(s,a.spot_index);return state(s,a.spot_index)
end
function R.edit(a,ctx)
    local s=Context.open(a,required,ctx);select(s,a.spot_index);local before=precondition(s,a)
    local x,y=a.horizontal or 0,a.vertical or 0
    local xKey,yKey=a.move_source and 'sourceX' or 'centerX',a.move_source and 'sourceY' or 'centerY'
    if x~=0 or y~=0 then
        U.check(type(before.spot[xKey])=='number' and type(before.spot[yKey])=='number','UNSUPPORTED_CLEANUP_DATA','Lightroom did not expose coordinates for this spot')
        U.check(not a.move_source or (a.spot_type or before.spot_type)=='heal' or (a.spot_type or before.spot_type)=='clone','INVALID_ARGUMENT','Only heal and clone spots have movable source areas')
    end
    s.snapshot();precondition(s,a)
    if a.spot_type then
        s.call('setSelectedSpotType',a.spot_type,false)
    end
    if x~=0 or y~=0 then
        U.check(s.call('getSelectedSpotIndex')==a.spot_index,'SPOT_SELECTION_CHANGED','Cleanup selection changed')
        s.call('moveSelectedSpot',x<0 and 'left' or (x>0 and 'right' or ''),y<0 and 'up' or (y>0 and 'down' or ''),math.abs(x),math.abs(y),a.move_source or false)
    end
    -- Movement commits asynchronously; never return the pre-move coordinates as success.
    local function moved(spot,key,delta)
        return delta==0 or (type(spot[key])=='number' and (spot[key]-before.spot[key])*delta>0)
    end
    for _=1,100 do
        local result=state(s,a.spot_index)
        if (not a.spot_type or result.spot_type==a.spot_type) and moved(result.spot,xKey,x) and moved(result.spot,yKey,y) then
            result.snapshot_name=s.snapshot_name or J.null;return result
        end
        Tasks.sleep(.02)
    end
    U.fail('CLEANUP_EDIT_UNCONFIRMED','Cleanup edit did not match readback in time; it may still finish. Inspect the spot before retrying')
end
function R.delete(a,ctx)
    local s=Context.open(a,required,ctx);select(s,a.spot_index);precondition(s,a)
    local before=#spots(s);s.snapshot();precondition(s,a);s.call('deleteSelectedSpot')
    U.check(#spots(s)==before-1,'CLEANUP_DELETE_UNCONFIRMED','Spot count did not decrease; inspect before retrying')
    return {photo_ref=s.photo_ref,spot_index=a.spot_index,deleted=true,snapshot_name=s.snapshot_name or J.null}
end
return R
