local App=import 'LrApplication'
local UUID=import 'LrUUID'
local MD5=import 'LrMD5'
local J=require 'JSON'
local U=require 'Util'
local C={}
local Tasks=import 'LrTasks'
local writing=false
local identityCache=setmetatable({},{__mode='k'})
function C.identity(catalog)
    local path=catalog:getPath()
    local cached=identityCache[catalog]
    if cached and cached.path==path then return cached.id end
    local key='lightroomMCP.catalogIdentity.v1'
    local id=catalog:getPropertyForPlugin(_PLUGIN,key)
    if not id then
        catalog:withWriteAccessDo('Initialize Lightroom MCP catalog identity',function()
            id=catalog:getPropertyForPlugin(_PLUGIN,key)
            if not id then id=UUID.generateUUID();catalog:setPropertyForPlugin(_PLUGIN,key,id) end
        end)
    end
    U.check(type(id)=='string','CATALOG_ID_FAILED','Could not persist catalog identity')
    -- Path scopes cloned catalogs too. Moving a catalog deliberately changes the ID.
    id=string.lower(MD5.digest(id..'@'..path)):sub(1,8)
    identityCache[catalog]={path=path,id=id};return id
end
function C.active(args)
    local catalog=App.activeCatalog();U.check(catalog,'NO_CATALOG','Open a Lightroom Classic catalog')
    local id=C.identity(catalog)
    if args then U.check(args.catalog_id==id,'CATALOG_CHANGED','Refresh lightroom_status; operation belongs to another catalog') end
    return catalog,id
end
-- The catalog is pinned by every call's catalog_id, so a reference is the local ID alone.
function C.ref(_,photo) return tostring(photo.localIdentifier) end
local Paths=require 'Paths'
local String=import 'LrStringUtils'
local function localPhoto(c,id)
    U.check(id:match('^[1-9]%d*$') and #id<=15,'INVALID_PHOTO_REF','Invalid numeric photo identity')
    local p=c:getPhotoByLocalId(tonumber(id))
    U.check(p,'PHOTO_NOT_FOUND','Photo no longer exists: '..id);return p
end
function C.matches(c,selector)
    U.check(type(selector)=='string' and selector~='' and not selector:find('[%z\1-\31]'),'INVALID_PHOTO_REF','Use an ID, exact filename, or absolute path')
    local identity=C.identity(c)
    if selector:sub(1,#identity+1)==identity..':' then return {localPhoto(c,selector:sub(#identity+2))} end
    if selector:match('^%d+$') then return {localPhoto(c,selector)} end
    local found,seen={},{}
    local function add(p)
        if p and not seen[p.localIdentifier] then seen[p.localIdentifier]=true;found[#found+1]=p end
    end
    if Paths.absolute(selector) then
        local key=Paths.key(selector);local p=c:findPhotoByPath(selector)
        if p then
            local master=p:getRawMetadata('masterPhoto') or p
            local candidates={master};for _,v in ipairs(master:getRawMetadata('virtualCopies') or {}) do candidates[#candidates+1]=v end
            for _,candidate in ipairs(candidates) do if Paths.key(candidate:getRawMetadata('path'))==key then add(candidate) end end
        end
    else
        -- A malformed/foreign scoped reference or partial folder path must not become a filename lookup.
        U.check(not selector:find('[/\\:]') and selector~='.' and selector~='..','INVALID_PHOTO_REF','Use the active catalog reference, exact filename, or full absolute path')
        local candidates=c:findPhotos({searchDesc={combine='intersect',{criteria='filename',operation='any',value=selector}}})
        local expected=Paths.windows() and String.lower(selector) or selector
        local raw=c:batchGetRawMetadata(candidates,{'path'})
        for _,p in ipairs(candidates) do
            local path=(raw[p] or {}).path
            if path then local name=Paths.leaf(path);if (Paths.windows() and String.lower(name) or name)==expected then add(p) end end
        end
    end
    table.sort(found,function(a,b)return a.localIdentifier<b.localIdentifier end);return found
end
local function exact(c,selector,found)
    U.check(#found>0,'PHOTO_NOT_FOUND','No catalog photograph matches '..selector)
    if #found>1 then
        local refs={};for i=1,math.min(#found,10) do refs[#refs+1]=C.ref(c,found[i]) end
        U.fail('AMBIGUOUS_PHOTO',tostring(#found)..' catalog photos match. Use resolve_photo then an exact photo_ref: '..table.concat(refs,', '))
    end
    return found[1]
end
-- Lightroom returns an object from getPhotoByLocalId even for IDs that are not
-- photos; only a real photo has a path. resolveMany checks this in bulk.
local function direct(selector)return selector:match('^%d+$') or selector:find(':',1,true) and not Paths.absolute(selector) end
local function real(c,photos)
    local ok,raw=Tasks.pcall(c.batchGetRawMetadata,c,photos,{'path'})
    local out={};for _,p in ipairs(photos) do local path=ok and raw[p] and raw[p].path;if type(path)=='string' and path~='' then out[#out+1]=p end end
    return out
end
function C.resolve(c,selector)
    local found=C.matches(c,selector)
    if #found>0 and direct(selector) then found=real(c,found) end
    return exact(c,selector,found)
end
function C.batchResolver(c)
    local cache={};local identity=C.identity(c)
    return function(selector)
        U.check(type(selector)=='string','INVALID_PHOTO_REF','Expected a photo reference')
        local key=selector
        if type(key)=='string' and key:sub(1,#identity+1)==identity..':' then key=key:sub(#identity+2) end
        if cache[key]==nil then
            local ok,value=Tasks.pcall(C.matches,c,selector)
            cache[key]={ok=ok,value=value}
        end
        local entry=cache[key]
        if not entry.ok then error(entry.value,0) end
        return exact(c,selector,entry.value)
    end
end
function C.lookup(a)
    local c=C.active(a);local found=C.matches(c,a.photo_id);if #found>0 and direct(a.photo_id) then found=real(c,found) end;local page,meta=U.page(found,a)
    meta.photos,meta.folder=C.rows(c,page,a.fields,true);meta.ambiguous=#found>1;return meta
end
function C.resolveMany(c,refs,options)
    options=options or {};local resolve=options.resolve or C.batchResolver(c)
    local photos,seen,items={}, {}, J.array()
    for _,input in ipairs(refs) do
        local ok,p
        if options.allow_partial then ok,p=Tasks.pcall(resolve,input) else p=resolve(input);ok=true end
        if ok then
            local duplicate=seen[p.localIdentifier]~=nil
            if not duplicate then photos[#photos+1]=p;seen[p.localIdentifier]=#photos end
            items[#items+1]={input=input,status='resolved',photo_ref=C.ref(c,p),photo_index=seen[p.localIdentifier],duplicate=duplicate}
        else
            local message=tostring(p);local code=message:match('^([A-Z_]+):') or 'PHOTO_LOOKUP_FAILED'
            items[#items+1]={input=input,status=code=='PHOTO_NOT_FOUND' and 'not_found' or (code=='AMBIGUOUS_PHOTO' and 'ambiguous' or 'failed'),error_code=code,message=message}
        end
    end
    -- A direct lookup can outlive a deletion. Validate the resolved records in
    -- bounded SDK batches before any caller begins a mutation.
    local raw,errors=require('BulkMetadata').read(c,photos,{'path'})
    local valid,indices={},{}
    for _,p in ipairs(photos) do
        if not errors[p].path and type(raw[p].path)=='string' and raw[p].path~='' then valid[#valid+1]=p;indices[p.localIdentifier]=#valid
        else U.check(options.allow_partial,'PHOTO_NOT_FOUND','Photo disappeared or its path is unavailable') end
    end
    for _,item in ipairs(items) do if item.photo_index then
        local index=indices[photos[item.photo_index].localIdentifier]
        if index then item.photo_index=index else item.photo_index=nil;item.status='not_found';item.error_code='PHOTO_NOT_FOUND';item.message='Photo disappeared or its path is unavailable';item.photo_ref=nil end
    end end
    return {photos=valid,items=items,unique_photo_count=#valid}
end
function C.many(c,refs)return C.resolveMany(c,refs).photos end
function C.write(catalog,label,fn,timing)
    local Date=import 'LrDate'
    local started=timing and Date.currentTime();local entered
    local expected=C.identity(catalog)
    U.check(App.activeCatalog()==catalog,'CATALOG_CHANGED','Active catalog changed before write')
    local deadline=os.time()+10
    while writing do
        U.check(os.time()<deadline,'CATALOG_BUSY','Another catalog write is still running; no changes started for this request')
        Tasks.sleep(.01)
    end
    writing=true
    local ok,result=Tasks.pcall(function()
        return catalog:withWriteAccessDo(label,function()
            entered=timing and Date.currentTime()
            U.check(App.activeCatalog()==catalog and C.identity(catalog)==expected,'CATALOG_CHANGED','Catalog changed while waiting for write access')
            fn()
        end,{timeout=5,asynchronous=false})
    end)
    writing=false
    if timing then
        local finished=Date.currentTime()
        timing.catalog_wait=(timing.catalog_wait or 0)+math.max(0,((entered or finished)-started)*1000)
        timing.catalog_write=(timing.catalog_write or 0)+(entered and math.max(0,(finished-entered)*1000) or 0)
    end
    if not ok then error(result,0) end
    U.check(result=='executed','CATALOG_BUSY','Lightroom did not grant catalog write access; no changes started')

end
C.ROW_FIELDS={'path','dimensions','format','title','copy_name'}
-- The one list-row shape: reference, filename and only non-default facts, plus
-- requested fields. With shareFolder, a folder common to every row is returned
-- once instead of a path per row.
function C.rows(catalog,photos,fields,shareFolder)
    local out=J.array()
    if #photos==0 then return out end
    local want={};for _,f in ipairs(fields or {}) do want[f]=true end
    local Bulk=require 'BulkMetadata'
    local raw=Bulk.read(catalog,photos,{'path','rating','pickStatus','isVirtualCopy','colorNameForLabel','fileFormat'})
    local formatted=Bulk.read(catalog,photos,want.dimensions and {'fileName','copyName','title','dimensions'} or {'fileName','copyName','title'},true)
    local folder
    for _,p in ipairs(photos) do
        local r,f=raw[p] or {},formatted[p] or {}
        local row={photo_ref=C.ref(catalog,p),filename=f.fileName}
        if (r.rating or 0)~=0 then row.rating=r.rating end
        if (r.pickStatus or 0)~=0 then row.flag=r.pickStatus end
        local label=r.colorNameForLabel;if type(label)=='string' and label~='' and label~='none' then row.label=label end
        if r.isVirtualCopy then row.vc=true end
        if (r.isVirtualCopy or want.copy_name) and f.copyName and f.copyName~='' then row.copy_name=f.copyName end
        if want.title and f.title and f.title~='' then row.title=f.title end
        if want.dimensions then row.dimensions=f.dimensions end
        if want.format then row.format=r.fileFormat end
        if want.path and type(r.path)=='string' then
            row.path=r.path
            local parent=r.path:sub(1,#r.path-#(Paths.leaf(r.path) or '')-1)
            if folder==nil then folder=parent elseif folder~=parent then folder=false end
        end
        out[#out+1]=row
    end
    if not(shareFolder and folder) then return out end
    for _,row in ipairs(out) do row.path=nil end
    return out,folder
end
function C.status()
    local c,id=C.active()
    local version=App.versionTable and App.versionTable() or {}
    local Enhance=require 'Enhance'
    local worker=_G.LightroomMCPWorker or {}
    return {catalog_id=id,catalog_path=c:getPath(),plugin_version=U.VERSION,lightroom_version=U.clone(version),transport='private-file-mailbox',
        edit_preferences=require('EditPreferences').status(),
        connection={state=worker.status or 'starting',active_requests=worker.activeCount or 0,recovery_required=worker.recoveryRequired or false,operations=U.clone(worker.operations or J.array())},
        capabilities={global_develop=true,point_curves=true,preset_checkpoints=true,snapshots=true,previews=true,individual_mask_editing=require('Masks').supported(),lens_blur=Enhance.lensBlurSupported(),ai_denoise=Enhance.denoiseSupported(),
            cleanup_spot_editing=require('Cleanup').supported(),red_eye_tool=require('DevelopContext').supported({'goToEyeCorrection'}),
            automatic_red_eye=false,virtual_copy_creation=true,cloud_lightroom=false}}
end
return C
