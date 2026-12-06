local C=require 'Catalog'
local U=require 'Util'
local J=require 'JSON'
local Bulk=require 'BulkMetadata'
local Tasks=import 'LrTasks'
local D={}
local flags={pick=1,reject=-1,none=0}
-- An item names one photo (photo_ref) or a group (photo_ids) with the same decision.
-- The plan has one row per photo; changes groups photos with the same outcome for review.
function D.plan(a)
    local c=C.active(a);local refs,inputs={},{}
    for i,d in ipairs(a.decisions) do
        U.check((d.photo_ref==nil)~=(d.photo_ids==nil),'INVALID_ARGUMENT','decisions['..i..'] needs photo_ref or photo_ids, not both')
        for _,selector in ipairs(d.photo_ids or {d.photo_ref}) do refs[#refs+1]=selector;inputs[#inputs+1]={index=i,selector=selector,decision=d} end
    end
    U.check(#refs<=1000,'INVALID_ARGUMENT','decisions name '..#refs..' photos; the limit is 1000')
    local resolved=C.resolveMany(c,refs,{allow_partial=a.allow_partial==true})
    local before,readErrors=Bulk.read(c,resolved.photos,{'rating','pickStatus'})
    local items,unique,seen=J.array(),J.array(),{}
    for k,entry in ipairs(inputs) do
        local input=entry.decision
        local item=resolved.items[k];local row={input_index=entry.index,input=entry.selector,status=item.status}
        if item.photo_ref then
            local p=resolved.photos[item.photo_index];local r=before[p]
            U.check(not readErrors[p].rating and not readErrors[p].pickStatus,'METADATA_UNAVAILABLE','Cannot reliably read current ratings/flags for review')
            row.photo_ref=item.photo_ref
            row.before={rating=r.rating or 0,flag=r.pickStatus or 0}
            row.after=U.clone(row.before)
            if input.rating~=nil then row.after.rating=input.rating end
            if input.flag then row.after.flag=flags[input.flag] end
            row.fields={rating=input.rating~=nil,flag=input.flag~=nil}
            local previous=seen[row.photo_ref]
            if previous then
                U.check(U.equal(previous.after,row.after) and U.equal(previous.fields,row.fields),'DECISION_CONFLICT','Contradictory duplicate photo decisions for '..row.photo_ref)
                row.status='skipped';row.duplicate_of=previous.input_index
            else
                row.status=U.equal(row.before,row.after) and 'unchanged' or 'planned'
                seen[row.photo_ref]=row;unique[#unique+1]=row
            end
        else row.error_code=item.error_code;row.message=item.message end
        items[#items+1]=row
    end
    local view=J.array()
    for _,row in ipairs(items) do
        if row.status~='skipped' then view[#view+1]={photo_ref=row.photo_ref or row.input,status=row.status,before=row.before,after=row.after,error_code=row.error_code} end
    end
    return {catalog_id=a.catalog_id,allow_partial=a.allow_partial==true,items=items,unique=unique,changes=U.group(view)}
end
function D.apply(a,ctx)
    local c=C.active(a);local rows=U.clone(a.items);local refs={}
    for _,row in ipairs(rows) do refs[#refs+1]=row.photo_ref end
    local resolved=C.resolveMany(c,refs,{allow_partial=a.allow_partial==true})
    local before,readErrors=Bulk.read(c,resolved.photos,{'rating','pickStatus'})
    local function matches(row,r)
        return (not row.fields.rating or (r.rating or 0)==row.before.rating) and (not row.fields.flag or (r.pickStatus or 0)==row.before.flag)
    end
    -- Reject all known conflicts before any write unless partial execution was reviewed.
    for i,row in ipairs(rows) do
        local item=resolved.items[i];row.status='unattempted'
        if not item.photo_ref then row.status=item.status;row.error_code=item.error_code
        elseif readErrors[resolved.photos[item.photo_index]].rating or readErrors[resolved.photos[item.photo_index]].pickStatus then row.status='failed';row.error_code='METADATA_UNAVAILABLE'
        elseif not matches(row,before[resolved.photos[item.photo_index]]) then row.status='conflict' end
        U.check(a.allow_partial or row.status=='unattempted','DECISION_CONFLICT','Photo missing or changed since review; prepare a new plan')
    end
    local stopped=false
    for first=1,#rows,50 do
        local last=math.min(#rows,first+49);local chunk=J.array();local number=math.floor((first-1)/50)+1
        if ctx and ctx.check_cancel then
            local ok=Tasks.pcall(ctx.check_cancel)
            if not ok then stopped=true;for i=first,#rows do if rows[i].status=='unattempted' then rows[i].status='cancelled' end end;break end
        end
        for i=first,last do chunk[#chunk+1]=rows[i] end
        if ctx and ctx.checkpoint then ctx.checkpoint(number,'applying',chunk) end
        local needsWrite=false
        for i=first,last do local row=rows[i];if row.status=='unattempted' then
            if U.equal(row.before,row.after) then row.status='unchanged' else needsWrite=true end
        end end
        if needsWrite then C.write(c,'Apply reviewed photo decisions',function()
            for i=first,last do
                local row=rows[i]
                if row.status=='unattempted' then
                    local p=resolved.photos[resolved.items[i].photo_index]
                    local current={rating=p:getRawMetadata('rating'),pickStatus=p:getRawMetadata('pickStatus')}
                    if not matches(row,current) then row.status='conflict';if not a.allow_partial then stopped=true;break end
                    elseif (not row.fields.rating or (current.rating or 0)==row.after.rating) and (not row.fields.flag or (current.pickStatus or 0)==row.after.flag) then row.status='unchanged'
                    else
                        row.status='uncertain'
                        local ok,err=Tasks.pcall(function()
                            if row.fields.rating and (current.rating or 0)~=row.after.rating then local value=row.after.rating;if value==0 then value=nil end;p:setRawMetadata('rating',value) end
                            if row.fields.flag and (current.pickStatus or 0)~=row.after.flag then p:setRawMetadata('pickStatus',row.after.flag) end
                        end)
                        if ok then row.status='applied' else row.message=tostring(err);stopped=true;break end
                    end
                end
            end
        end) end
        local check={};for i=first,last do local item=resolved.items[i];if item.photo_ref then check[#check+1]=resolved.photos[item.photo_index] end end
        local actual,errors=Bulk.read(c,check,{'rating','pickStatus'})
        for i=first,last do local row=rows[i];if row.status=='applied' or row.status=='unchanged' then
            local p=resolved.photos[resolved.items[i].photo_index];local r=actual[p];row.actual={rating=r.rating or 0,flag=r.pickStatus or 0}
            if errors[p].rating or errors[p].pickStatus then row.status='uncertain';row.error_code='METADATA_UNAVAILABLE';row.actual=nil;stopped=true end
            if row.actual and ((row.fields.rating and row.actual.rating~=row.after.rating) or (row.fields.flag and row.actual.flag~=row.after.flag)) then row.status='uncertain';stopped=true end
        end end
        if ctx and ctx.checkpoint then ctx.checkpoint(number,'completed',chunk) end
        if stopped then break end
    end
    local counts={};for _,row in ipairs(rows) do counts[row.status]=(counts[row.status] or 0)+1;if row.status~='applied' and row.status~='unchanged' then stopped=true end end
    return {items=rows,counts=counts,state=stopped and 'partial' or 'completed',operation_id=ctx and ctx.operation_id}
end
return D
