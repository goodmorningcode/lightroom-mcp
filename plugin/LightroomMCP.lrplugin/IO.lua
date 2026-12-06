local C=require 'Catalog'
local U=require 'Util'
local J=require 'JSON'
local M=require 'Metadata'
local L=require 'Collections'
local File=import 'LrFileUtils'
local Path=import 'LrPathUtils'
local Tasks=import 'LrTasks'
local ExportSession=import 'LrExportSession'
local String=import 'LrStringUtils'
local UUID=import 'LrUUID'
local Date=import 'LrDate'
local IO={}
local function jpegSize(bytes)
    if bytes:sub(1,2)~='\255\216' then return nil end
    local p=3
    while p+8<=#bytes do
        if bytes:byte(p)~=255 then return nil end
        while bytes:byte(p)==255 do p=p+1 end
        local marker=bytes:byte(p);p=p+1
        if marker==217 or marker==218 then break end
        if marker~=1 and not(marker>=208 and marker<=215) then
            local a,b=bytes:byte(p,p+1);if not b then return nil end
            local len=a*256+b;if len<2 or p+len-1>#bytes then return nil end
            if marker>=192 and marker<=207 and marker~=196 and marker~=200 and marker~=204 then
                local h1,h2,w1,w2=bytes:byte(p+3,p+6);return w1*256+w2,h1*256+h2
            end
            p=p+len
        end
    end
end
IO.jpegSize=jpegSize
local function unchanged(before,after,message)
    if U.equal(before,after) then return end
    local differences=J.array();local limit=24
    local function describe(left,right,path,depth)
        if #differences>=limit or U.equal(left,right) then return end
        if type(left)=='table' and type(right)=='table' and left~=J.null and right~=J.null and depth<4 then
            local keys,seen={},{}
            for key in pairs(left) do keys[#keys+1]=key;seen[key]=true end
            for key in pairs(right) do if not seen[key] then keys[#keys+1]=key end end
            table.sort(keys,function(a,b)return tostring(a)<tostring(b)end)
            for _,key in ipairs(keys) do describe(left[key],right[key],path=='' and tostring(key) or path..'.'..tostring(key),depth+1) end
        else
            local row={path=path:sub(1,256),change=left==nil and 'added' or (right==nil and 'removed' or 'changed'),before_type=type(left),after_type=type(right)}
            local function scalar(value)
                if type(value)=='number' or type(value)=='boolean' then return value end
                if type(value)=='string' then return value:sub(1,80) end
            end
            row.before=scalar(left);row.after=scalar(right);differences[#differences+1]=row
        end
    end
    describe(before,after,'',0)
    U.fail('PREVIEW_CHANGED',message..'; state_delta='..J.encode({changes=differences,limit=limit,limit_reached=#differences==limit}))
end
local PREVIEW_WAIT_SECONDS=10
local THUMBNAIL_RETRY_EDGE=256
local MAX_PENDING_THUMBNAILS=5
local pendingThumbnails=0
local function editTime(p)
    local ok,value=Tasks.pcall(p.getRawMetadata,p,'lastEditTime')
    return ok and value or nil
end
-- Rust publishes only normalized Lightroom cache pixels in this private,
-- request-owned directory. Never read a caller-provided image path.
local function cacheCandidate(c,p,ctx,index)
    local id=ctx and ctx.operation_id
    if type(id)~='string' or not id:match('^%x%x%x%x%x%x%x%x%-%x%x%x%x%-%x%x%x%x%-%x%x%x%x%-%x%x%x%x%x%x%x%x%x%x%x%x$') then return nil end
    local folder=Path.child(Path.child(Path.child(require('Bridge').root,'artifacts'),'preview-races'),id)
    if File.exists(folder)~='directory' then return nil end
    return function()
        local manifest=Path.child(folder,tostring(index or 1)..'.json')
        if File.exists(manifest)~='file' then return nil end
        local ok,jpeg,w,h,cache=Tasks.pcall(function()
            local row=J.decode(U.read(manifest,65536))
            U.check(row.photo_ref==C.ref(c,p) and type(row.last_edit_time)=='number' and row.last_edit_time==editTime(p),'PREVIEW_CHANGED','Cache candidate identity/state changed')
            local bytes=U.read(Path.child(folder,tostring(index or 1)..'.jpg'),3500000)
            local width,height=IO.jpegSize(bytes)
            U.check(width==row.width and height==row.height and width<=2000 and height<=2000,'INVALID_ARTIFACT','Invalid cache candidate')
            return bytes,width,height,row.cache
        end)
        if ok then return jpeg,w,h,cache end
        return nil -- A corrupt/stale/incomplete candidate never defeats the SDK.
    end
end
local function waitForThumbnail(p,size,ctx,timeout,attempts,cached)
    local edge=math.min(size or 512,2000)
    local deadline=Date.currentTime()+(timeout or PREVIEW_WAIT_SECONDS)
    attempts=attempts or J.array()
    local function check(ok,code,message)
        if not ok then U.fail(code,message..'; thumbnail_attempts='..J.encode(attempts)) end
    end
    while edge>=64 do
        if ctx then ctx.check_cancel() end
        if cached then local bytes,w,h,cache=cached();if bytes then return bytes,w,h,cache end end
        check(Date.currentTime()<deadline,'PREVIEW_TIMEOUT','Preview not ready within the thumbnail wait budget; retry later')
        local finished,jpeg,problem=false,nil,nil
        local retrySmaller=false
        local started=Date.currentTime()
        local attempt={requested_edge=edge};attempts[#attempts+1]=attempt
        local request
        request=p:requestJpegThumbnail(edge,edge,function(data,err)
            if finished then return end
            attempt.callback_ms=math.floor((Date.currentTime()-started)*1000+.5)
            jpeg=data;problem=err;finished=true;request=nil
            retrySmaller=not data and edge>THUMBNAIL_RETRY_EDGE and err=='error loading thumb'
        end)
        attempt.request_ms=math.floor((Date.currentTime()-started)*1000+.5)
        local waiting=Date.currentTime()
        -- Keep the cache race open while the SDK is pending or has failed
        -- without a smaller request to try. Both SDK attempts share the deadline.
        while not retrySmaller and (not finished or not jpeg) and Date.currentTime()<deadline do
            if ctx then ctx.check_cancel() end
            if cached then
                local bytes,w,h,cache=cached()
                if bytes then
                    finished=true;request=nil
                    attempt.wait_ms=math.floor((Date.currentTime()-waiting)*1000+.5)
                    attempt.cache_won=true
                    return bytes,w,h,cache
                end
            end
            if finished and not cached then break end
            if not request and not finished then break end
            Tasks.sleep(.05)
        end
        attempt.wait_ms=math.floor((Date.currentTime()-waiting)*1000+.5)
        if ctx then ctx.check_cancel() end
        if not finished then
            -- Ignore callbacks after the bounded wait; Lightroom may still
            -- populate its own preview cache for a later request.
            finished=true;request=nil;attempt.rejection='callback_missing'
            check(false,'PREVIEW_TIMEOUT','Preview not ready after 10 seconds; retry later')
        end
        if not jpeg then attempt.rejection='sdk_error' end
        if retrySmaller and Date.currentTime()<deadline then
            edge=THUMBNAIL_RETRY_EDGE
        else
            check(jpeg,'PREVIEW_FAILED',tostring(problem or 'No JPEG data'))
            local width,height=jpegSize(jpeg)
            attempt.bytes=#jpeg;attempt.width=width;attempt.height=height
            if width and height and #jpeg<=41943040 and width<=16384 and height<=16384 and width*height<=100000000 then
                return jpeg,width,height
            end
            attempt.rejection=not width and 'invalid_jpeg' or (#jpeg>41943040 and 'byte_limit' or 'dimension_limit')
            request=nil;edge=math.floor(edge/2)
        end
    end
    check(false,'PREVIEW_TOO_LARGE','Could not obtain a bounded JPEG preview')
end
-- Shared across sheets, single previews and comparisons. Waiting requests count
-- toward the cap; a slow cell cannot block the other four. Cache hits need no slot.
local function thumbnail(p,size,ctx,timeout,attempts,cached)
    while pendingThumbnails>=MAX_PENDING_THUMBNAILS do
        if ctx then ctx.check_cancel() end
        if cached then local bytes,w,h,cache=cached();if bytes then return bytes,w,h,cache end end
        Tasks.sleep(.01)
    end
    if ctx then ctx.check_cancel() end
    pendingThumbnails=pendingThumbnails+1
    local ok,jpeg,width,height,cache=Tasks.pcall(waitForThumbnail,p,size,ctx,timeout,attempts,cached)
    pendingThumbnails=pendingThumbnails-1
    if not ok then error(jpeg) end
    return jpeg,width,height,cache
end
local function previewBytes(c,p,a,ctx,before)
    U.check(a.mode~='fresh','FRESH_PREVIEW_UNAVAILABLE','Previews do not export/render. Use auto for Lightroom cache/SDK pixels; freshness is unverified.')
    local attempts=J.array();local started=Date.currentTime()
    local jpeg,width,height,cache=thumbnail(p,a.size,ctx,PREVIEW_WAIT_SECONDS,attempts,cacheCandidate(c,p,ctx,1))
    C.active(a)
    return jpeg,width,height,cache and 'cache' or 'thumbnail',nil,{thumbnail=math.floor((Date.currentTime()-started)*1000+.5)},attempts,cache
end
local function attachPreview(result,jpeg,width,height)
    local started=Date.currentTime()
    if #jpeg>3500000 or math.max(width,height)>2000 then
        local folder=Path.child(Path.child(require('Bridge').root,'artifacts'),'sdk-previews')
        U.check(File.exists(folder)=='directory','INVALID_ARTIFACT','Companion must create SDK preview directory')
        local file=Path.child(folder,UUID.generateUUID()..'.jpg')
        U.atomic(file,jpeg,false);result.image_file=file
    else result.image={mime_type='image/jpeg',data=String.encodeBase64(jpeg)} end
    result.timings_ms.payload=math.floor((Date.currentTime()-started)*1000+.5)
    return result
end
function IO.preview(a,ctx)
    local c=C.active(a);local p=C.resolve(c,a.photo_id);local edited=editTime(p)
    local jpeg,width,height,source,fallback,timing,attempts,cache=previewBytes(c,p,a,ctx)
    local result={photo_ref=C.ref(c,p),filename=p:getFormattedMetadata('fileName'),last_edit_time=edited==editTime(p) and edited or nil,width=width,height=height,bytes=#jpeg,source=source,
        freshness='unverified',cache=cache,fallback_reason=fallback,timings_ms=timing,thumbnail_attempts=attempts,
        }
    return attachPreview(result,jpeg,width,height)
end
-- Save a stable observed state beside the preview. Cache and SDK pixels
-- are not certified fresh and may have been cached before that state.
-- Runs under the same photo read lock as previews, never changes selection.
function IO.comparisonPreview(a,ctx)
    local c=C.active(a);local p=C.resolve(c,a.photo_id)
    local settings=U.clone(p:getDevelopSettings());local edited=editTime(p)
    local jpeg,width,height,source,fallback,timing,attempts,cache=previewBytes(c,p,a,ctx,settings)
    -- Cache and SDK pixels are never certified fresh; still protect the paired settings.
    unchanged(settings,p:getDevelopSettings(),'Photo changed during preview; request a new comparison')
    local result={photo_ref=C.ref(c,p),last_edit_time=edited==editTime(p) and edited or nil,settings=settings,develop=require('Develop').compact(settings),edit_preferences=require('EditPreferences').status(),width=width,height=height,bytes=#jpeg,
        source=source,freshness='unverified',cache=cache,fallback_reason=fallback,timings_ms=timing,thumbnail_attempts=attempts,
        }
    return attachPreview(result,jpeg,width,height)
end
function IO.sheetMembers(a)
    local c=C.active(a)
    U.check((a.use_selection==true)~=(a.photo_refs~=nil),'INVALID_ARGUMENT','Use photo_refs or use_selection=true, never both')
    if a.use_selection then U.check(c:getTargetPhoto()~=nil,'NO_SELECTION','Select photos explicitly in Lightroom') end
    local photos=a.photo_refs and C.many(c,a.photo_refs) or c:getTargetPhotos()
    U.check(#photos>0 and #photos<=10000,'INVALID_BATCH','Contact sheets require 1..10000 photos')
    local refs=J.array();for _,p in ipairs(photos) do refs[#refs+1]=C.ref(c,p) end
    return {catalog_id=a.catalog_id,photo_refs=refs}
end
-- Resolve identity through the SDK; Rust may then read the private preview
-- cache without asking Lightroom to generate pixels. Empty input validates
-- that the catalog has not changed after the read.
function IO.cacheInfo(a)
    local c=C.active(a);local cells=J.array()
    for i,selector in ipairs(a.photo_refs) do
        local ok,p=Tasks.pcall(C.resolve,c,selector)
        if ok then
            local changed,lastEdit=Tasks.pcall(p.getRawMetadata,p,'lastEditTime')
            cells[i]={photo_ref=C.ref(c,p),last_edit_time=changed and lastEdit or nil}
        else cells[i]={error=tostring(p)} end
    end
    C.active(a)
    return {catalog_id=a.catalog_id,catalog_path=c:getPath(),cells=cells}
end
function IO.sheetThumbnails(a,ctx)
    local c=C.active(a);local Paths=require 'Paths'
    local function uuid(value)return type(value)=='string' and value:match('^%x%x%x%x%x%x%x%x%-%x%x%x%x%-%x%x%x%x%-%x%x%x%x%-%x%x%x%x%x%x%x%x%x%x%x%x$')end
    U.check(uuid(a.sheet_id) and uuid(a.request_id),'INVALID_ARTIFACT','Invalid sheet identity')
    local folder=Path.child(Path.child(Path.child(Path.child(require('Bridge').root,'artifacts'),'contact-sheets'),a.sheet_id),a.request_id)
    U.check(File.exists(folder)=='directory','INVALID_ARTIFACT','Companion must create the artifact directory')
    local resolved=C.resolveMany(c,a.photo_refs,{allow_partial=true});local summaries=C.rows(c,resolved.photos)
    local cells=J.array()
    for i,item in ipairs(resolved.items) do
        local summary=item.photo_index and summaries[item.photo_index] or {}
        cells[i]={number=i,photo_ref=item.photo_ref or a.photo_refs[i],filename=summary.filename or '',copy_name=summary.copy_name or '',rating=summary.rating or 0,flag=summary.flag or 0,status='failed',error=item.message,last_edit_time=item.photo_index and editTime(resolved.photos[item.photo_index]) or nil}
    end
    -- Scene facts for analyze_photos only: one bounded batch read per chunk, no extra round trip.
    if a.facts then
        local raw=require('BulkMetadata').read(c,resolved.photos,{'dateTimeOriginal','isoSpeedRating','shutterSpeed','aperture','cameraModel','editCount'})
        for i,item in ipairs(resolved.items) do
            local r=item.photo_index and raw[resolved.photos[item.photo_index]]
            if r then cells[i].facts={t=tonumber(r.dateTimeOriginal),iso=tonumber(r.isoSpeedRating),ss=tonumber(r.shutterSpeed),f=tonumber(r.aperture),cam=type(r.cameraModel)=='string' and r.cameraModel or nil,ed=(tonumber(r.editCount) or 0)>0} end
        end
    end
    local mode=a.preview_mode or 'auto'
    U.check(mode~='fresh','FRESH_PREVIEW_UNAVAILABLE','Previews do not export/render. Use auto; cache/SDK freshness is unverified.')
    local indices={};for i,item in ipairs(resolved.items) do if item.photo_index then indices[#indices+1]=i end end
    local function publish(index,jpeg,width,height,source,fallback,timing)
        U.check(width<=16384 and height<=16384 and width*height<=100000000 and #jpeg<=41943040,'PREVIEW_TOO_LARGE','Thumbnail exceeds bounds')
        U.atomic(Path.child(folder,index..'.jpg'),jpeg,false)
        local cell=cells[index]
        if cell.last_edit_time~=editTime(resolved.photos[resolved.items[index].photo_index]) then cell.last_edit_time=nil end
        cell.status='ok';cell.error=nil;cell.width=width;cell.height=height
        cell.source=source;cell.freshness='unverified'
        cell.fallback_reason=fallback;cell.timings_ms=timing
    end
    -- Workers take the next cell as soon as they finish: a slow callback must
    -- not hold up every cell behind its original group of four.
    local function run(work,limit,process)
        local nextIndex,pending=1,0
        for _=1,math.min(limit,#work) do
            pending=pending+1
            Tasks.startAsyncTask(function()
                while nextIndex<=#work do
                    local index=work[nextIndex];nextIndex=nextIndex+1
                    local ok,err=Tasks.pcall(function()
                        if ctx then ctx.check_cancel() end
                        C.active(a);process(index,resolved.photos[resolved.items[index].photo_index])
                    end)
                    if not ok then cells[index].error=tostring(err) end
                end
                pending=pending-1
            end)
        end
        while pending>0 do Tasks.sleep(.01) end
        if ctx then ctx.check_cancel() end
        C.active(a)
    end
    -- Five workers keep moving as results arrive. Each admitted request gets
    -- its full wait window, even if earlier cells consumed theirs.
    run(indices,MAX_PENDING_THUMBNAILS,function(index,p)
        local started=Date.currentTime();local attempts=J.array()
        cells[index].thumbnail_attempts=attempts
        local jpeg,width,height,cache=thumbnail(p,512,ctx,PREVIEW_WAIT_SECONDS,attempts,cacheCandidate(c,p,ctx,index))
        publish(index,jpeg,width,height,cache and 'cache' or 'thumbnail',nil,{thumbnail=math.floor((Date.currentTime()-started)*1000+.5)})
        cells[index].cache=cache
    end)
    return {cells=cells}
end
function IO.render(a,ctx)
    local c=C.active(a);local p=C.resolve(c,a.photo_id)
    U.expect(p:getDevelopSettings(),a.expected_settings)
    local format=a.format or 'jpeg'
    U.check(format~='original' or a.strip_gps==false,'UNSANITIZED_ORIGINAL','Original export requires strip_gps=false')
    File.createAllDirectories(a.destination)
    local settings={
        LR_export_destinationType='specificFolder',LR_export_destinationPathPrefix=a.destination,LR_export_useSubfolder=false,
        LR_format=({jpeg='JPEG',png='PNG',tiff='TIFF',original='ORIGINAL'})[format],
        LR_collisionHandling=a.on_existing or 'rename',LR_jpeg_quality=(a.quality or 90)/100,
        LR_export_colorSpace=a.color_space or 'sRGB',LR_export_postProcessing='doNothing',
        LR_metadata_exportOption='all',LR_removeLocationMetadata=a.strip_gps~=false,
        LR_size_doConstrain=(a.width~=nil or a.height~=nil),LR_size_doNotEnlarge=true,
        LR_tiff_compressionMethod='compressionMethod_LZW',LR_tiff_bitDepth=a.tiff_bit_depth or 16,
    }
    if a.width or a.height then
        settings.LR_size_resizeType='wh';settings.LR_size_units='pixels';settings.LR_size_maxWidth=a.width or 65535;settings.LR_size_maxHeight=a.height or 65535
    end
    if ctx then ctx.check_cancel() end
    -- Each SDK rendition yields its actual output, including renamed/skipped collisions.
    local session=ExportSession{photosToExport={p},exportSettings=settings}
    local manifest
    for _,rendition in session:renditions({stopIfCanceled=true}) do
        local success,path=rendition:waitForRender()
        if rendition.wasSkipped then manifest={status='skipped',photo_ref=C.ref(c,p)}
        else
            U.check(success and path,'RENDER_FAILED',tostring(path or 'Lightroom returned no output'))
            U.check(File.exists(path)=='file','RENDER_FAILED','Rendered output does not exist')
            local f=assert(io.open(path,'rb'));local bytes=f:seek('end');f:close();U.check(bytes and bytes>0,'RENDER_FAILED','Rendered output is empty')
            manifest={status='rendered',photo_ref=C.ref(c,p),path=path,bytes=bytes,format=format,strip_gps_requested=a.strip_gps~=false}
        end
    end
    -- Lightroom can remove existing-file collisions from the session entirely.
    -- Such omissions are expected only for explicit skip mode; never claim a render.
    if not manifest and a.on_existing=='skip' and session:countRenditions()==0 then
        manifest={status='skipped',photo_ref=C.ref(c,p)}
    end
    U.check(manifest,'RENDER_FAILED','Lightroom produced no rendition')
    -- Do not upload an artifact when the photo changed during the approved render.
    U.expect(p:getDevelopSettings(),a.expected_settings)
    C.active(a)
    -- A render that completed is reported even if cancellation arrived during rendering.
    -- The Rust worker checks cancellation again before upload, retaining its file identity.
    return manifest
end
function IO.metadata(a,ctx)
    local c=C.active(a);U.check(a.destination:lower():match('%.json$'),'INVALID_DESTINATION','Metadata destination must end in .json')
    local photos=a.photo_ids and C.many(c,a.photo_ids) or c:getTargetPhotos()
    U.check(#photos>0 and #photos<=1000,'INVALID_BATCH','Export metadata for 1..1000 photos at a time')
    File.createAllDirectories(Path.parent(a.destination))
    local target=a.destination
    if a.overwrite and File.exists(target) then target=target..'.'..(import 'LrUUID').generateUUID()..'.staged' end
    local options=U.clone(a);options.full_develop=true
    local bytes=U.atomicStream(target,function(write)
        write('{"version":1,"catalog_id":'..J.encode(a.catalog_id)..',"photos":[')
        for first=1,#photos,100 do
            if ctx then ctx.check_cancel() end
            C.active(a)
            local chunk={};for i=first,math.min(#photos,first+99) do chunk[#chunk+1]=photos[i] end
            local records=M.readMany(c,chunk,options)
            for i,record in ipairs(records) do if first+i>2 then write(',') end;write(J.encode(record)) end
        end
        write(']}')
    end)
    return {path=a.destination,staged_path=target~=a.destination and target or nil,exported=#photos,bytes=bytes}
end
function IO.import(a,ctx)
    local c=C.active(a);local row=a.collection_name and L.resolve(c,a.collection_name) or nil
    U.check(not row or row.kind=='collection','SMART_COLLECTION','Import destination must be a regular collection')
    local Paths=require 'Paths';local seen={}
    -- Validate the complete manifest before the first copy or catalog mutation.
    for _,entry in ipairs(a.files) do
        Paths.validate(entry.source);Paths.validate(entry.target)
        U.check(File.exists(entry.source)=='file','SOURCE_NOT_FOUND','Import source no longer exists')
        local key=Paths.key(entry.target)
        U.check(not seen[key],'DUPLICATE_DESTINATION','Duplicate import target');seen[key]=true
        if entry.source~=entry.target then U.check(not File.exists(entry.target),'FILE_EXISTS','Copy destination already exists; import never overwrites') end
    end
    local results=J.array()
    for _,entry in ipairs(a.files) do
        if ctx then ctx.check_cancel() end
        local photo=c:findPhotoByPath(entry.target);local existed=photo~=nil
        if not photo then
            if entry.source~=entry.target then
                File.createAllDirectories(Path.parent(entry.target))
                U.check(not File.exists(entry.target),'FILE_EXISTS','Copy destination appeared after planning')
                local copied,message=File.copy(entry.source,entry.target);U.check(copied,'COPY_FAILED',message or 'Could not copy photo')
            end
            C.write(c,'Import photo',function()photo=c:addPhoto(entry.target)end)
            U.check(photo,'IMPORT_FAILED','Lightroom did not create a photo record')
        end
        if row then C.write(c,'Add imported photo to collection',function()row.object:addPhotos({photo})end) end
        results[#results+1]={photo_ref=C.ref(c,photo),path=entry.target,source_path=entry.source,already_imported=existed}
    end
    return {photos=results,count=#results,recursive=a.recursive,subfolders_preserved=true}
end
return IO
