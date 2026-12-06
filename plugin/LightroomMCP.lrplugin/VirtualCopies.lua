-- catalog:createVirtualCopies acts only on the selection. Select the exact
-- photos briefly, create all copies in one SDK call, then restore the
-- previous source, selection and active photo.
local Tasks=import 'LrTasks'
local Path=import 'LrPathUtils'
local C=require 'Catalog'
local U=require 'Util'
local J=require 'JSON'
local V={}
local function same(list,wanted)
    list=list or {};if #list~=#wanted then return false end
    local keep={};for _,p in ipairs(wanted) do keep[p]=true end
    for _,p in ipairs(list) do if not keep[p] then return false end end
    return true
end
-- Lightroom ignores a selection request while a newly shown source is still
-- loading, so the request is repeated every quarter second until it holds.
local function select(c,target,photos,seconds)
    local function holds()
        if not target then return c:getTargetPhoto()==nil end
        return c:getTargetPhoto()==target and same(c:getTargetPhotos(),photos)
    end
    for attempt=0,seconds*20 do
        if holds() then return true end
        if attempt%5==0 then
            if target then c:setSelectedPhotos(target,photos) else import('LrSelection').selectNone() end
        end
        Tasks.sleep(.05)
    end
    return holds()
end
-- The folders that hold the photos: the source Lightroom is known to accept a
-- selection in. All Photographs is the fallback when a folder is not in the catalog.
local function folders(c,photos)
    local raw=require('BulkMetadata').read(c,photos,{'path'});local seen,list={},{}
    for _,p in ipairs(photos) do
        local parent=Path.parent((raw[p] or {}).path or '')
        if parent and not seen[parent] then
            local folder=c:getFolderByPath(parent);if not folder then return nil end
            seen[parent]=true;list[#list+1]=folder
        end
    end
    return #list>0 and list or nil
end
function V.create(a)
    local c=C.active(a);local photos=C.many(c,a.photo_ids)
    local target=c:getTargetPhoto();local selection=target and c:getTargetPhotos() or {}
    local sources=c:getActiveSources();local switched=false
    local ok,created=Tasks.pcall(function()
        if not select(c,photos[1],photos,1) then
            -- Photos outside the current source cannot be selected.
            switched=true;c:setActiveSources(folders(c,photos) or {c.kAllPhotos})
            U.check(select(c,photos[1],photos,6),'SELECTION_FAILED','Lightroom did not select the requested photos (a Library filter or a collapsed stack may hide them); no copies were created')
        end
        return c:createVirtualCopies(a.copy_name)
    end)
    local restored,restoreError=Tasks.pcall(function()
        if switched then c:setActiveSources(sources) end
        U.check(select(c,target,selection,switched and 6 or 2),'SELECTION_NOT_RESTORED','Could not restore the previous selection')
    end)
    local copies=J.array()
    if ok and type(created)=='table' and #created>0 then
        local raw=require('BulkMetadata').read(c,created,{'masterPhoto','isVirtualCopy'})
        local formatted=require('BulkMetadata').read(c,created,{'copyName'},true)
        for _,p in ipairs(created) do
            local master=(raw[p] or {}).masterPhoto
            copies[#copies+1]={photo_ref=C.ref(c,p),master_ref=master and C.ref(c,master) or J.null,copy_name=(formatted[p] or {}).copyName or J.null}
        end
    end
    if not ok then error(tostring(created)..(restored and '' or '; '..tostring(restoreError)),0) end
    local result={created=#copies,copies=copies,selection_restored=restored}
    if not restored then result.message=tostring(restoreError)..'; copies were created' end
    if #copies<#photos then result.state='uncertain';result.message=(result.message and result.message..'; ' or '')..'Lightroom returned fewer copies than requested; search with virtual_copy=true before retrying' end
    return result
end
return V
