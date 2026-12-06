-- Read-only diagnostic for `lightroom-mcp bench-previews`. Not an MCP tool:
-- Dispatch registers it as an internal `_` action that only the daemon sends.
-- Times requestJpegThumbnail alone (no cache race), one request at a time.
local C=require 'Catalog'
local U=require 'Util'
local J=require 'JSON'
local IO=require 'IO'
local Tasks=import 'LrTasks'
local Date=import 'LrDate'
local B={}
local WAIT_SECONDS=15
local LINGER_SECONDS=1
local MAX_CALLBACKS=16
local function ms(seconds)return math.floor(seconds*1000+.5)end
local function raw(p,key)
    local ok,value=Tasks.pcall(p.getRawMetadata,p,key)
    if ok and value~=nil then return value end
    return J.null
end
local function request(p,edge,ctx)
    local row={requested_edge=edge,callbacks=J.array()}
    local open,first,req=true,nil,nil
    local started=Date.currentTime()
    local ok,problem=Tasks.pcall(function()
        req=p:requestJpegThumbnail(edge,edge,function(data,err)
            if not open then return end
            local now=Date.currentTime();first=first or now
            if #row.callbacks>=MAX_CALLBACKS then return end
            local cb={ms=ms(now-started)}
            if type(data)=='string' then
                local w,h=IO.jpegSize(data);cb.bytes=#data;cb.width=w;cb.height=h
            end
            if err~=nil then cb.error=tostring(err) end
            row.callbacks[#row.callbacks+1]=cb
        end)
    end)
    if not ok then open=false;row.error=tostring(problem);return row end
    -- The request object stays referenced (req) until the window closes.
    while Date.currentTime()<started+WAIT_SECONDS and not(first and Date.currentTime()>=first+LINGER_SECONDS) do
        if ctx then ctx.check_cancel() end
        Tasks.sleep(.02)
    end
    open=false
    row.request_returned=req~=nil;req=nil
    row.first_callback_ms=first and ms(first-started) or J.null
    row.callback_count=#row.callbacks
    if not first then row.error='no callback within '..WAIT_SECONDS..' seconds'
    else
        for _,cb in ipairs(row.callbacks) do
            if cb.width then row.width=cb.width;row.height=cb.height;row.bytes=cb.bytes;break end
        end
        if not row.width then row.error=row.callbacks[1].error or 'no JPEG data' end
    end
    return row
end
function B.previews(a,ctx)
    local c=C.active(a)
    U.check(c:getTargetPhoto()~=nil,'NO_SELECTION','Select photos explicitly in Lightroom')
    local photos=c:getTargetPhotos()
    local limit=math.min(a.limit or 8,50)
    local edges=a.edges or {256,512,1024,2048}
    local rows=J.array()
    for i=1,math.min(#photos,limit) do
        local p=photos[i]
        local row={photo_ref=C.ref(c,p),file_format=raw(p,'fileFormat'),width=raw(p,'width'),height=raw(p,'height'),
            has_adjustments=raw(p,'hasDevelopAdjustmentsEx'),last_edit_time=raw(p,'lastEditTime'),sdk=J.array()}
        for _,edge in ipairs(edges) do
            if ctx then ctx.check_cancel() end
            row.sdk[#row.sdk+1]=request(p,edge,ctx)
        end
        rows[#rows+1]=row
    end
    C.active(a)
    return {catalog_id=a.catalog_id,catalog_path=c:getPath(),selected=#photos,photos=rows}
end
-- `bench-previews --after-edit`: one phase per call on the active photo.
-- Writes Exposure2012+0.01, optionally requests one 512 px thumbnail, waits
-- while Rust polls the preview cache, then always restores the exact value.
local HISTORY='Lightroom MCP: benchmark'
local editing=false
local function exposure(p)return (p:getDevelopSettings() or {}).Exposure2012 end
local function setExposure(c,p,value)
    C.write(c,HISTORY,function()p:applyDevelopSettings({Exposure2012=value},HISTORY)end)
end
local function phase(c,p,a,row,ctx)
    setExposure(c,p,row.original_exposure+0.01)
    local written=Date.currentTime()
    row.write_returned=written;row.last_edit_after=raw(p,'lastEditTime')
    local req,callbacks=nil,J.array()
    if a.phase=='B' then
        row.callbacks=callbacks
        req=p:requestJpegThumbnail(512,512,function(data,err)
            if #callbacks>=MAX_CALLBACKS then return end
            local cb={ms=ms(Date.currentTime()-written)}
            if type(data)=='string' then local w,h=IO.jpegSize(data);cb.bytes=#data;cb.width=w;cb.height=h end
            if err~=nil then cb.error=tostring(err) end
            callbacks[#callbacks+1]=cb
        end)
    end
    -- Rust polls the cache meanwhile; keep the edit (and request) alive until it stops.
    while Date.currentTime()<written+(a.wait_seconds or 10) do
        if ctx then ctx.check_cancel() end
        Tasks.sleep(.05)
    end
    row.request_returned=req~=nil;req=nil
    if a.phase=='B' then row.callbacks=U.clone(callbacks) end
end
function B.afterEdit(a,ctx)
    local c=C.active(a)
    local p=c:getTargetPhoto()
    U.check(p~=nil,'NO_SELECTION','Select one photo in Lightroom; its active photo is measured')
    local row={phase=a.phase,photo_ref=C.ref(c,p),catalog_path=c:getPath(),file_format=raw(p,'fileFormat'),width=raw(p,'width'),height=raw(p,'height'),
        file_size=raw(p,'fileSize'),last_edit_before=raw(p,'lastEditTime')}
    if a.phase=='info' then return row end
    U.check(not editing,'BENCHMARK_BUSY','Another after-edit phase is already running')
    local original=exposure(p)
    U.check(type(original)=='number','UNSUPPORTED_PHOTO','Photo has no Exposure2012 value')
    row.original_exposure=original
    editing=true
    local ok,problem=Tasks.pcall(phase,c,p,a,row,ctx)
    local restored,restoreProblem=Tasks.pcall(setExposure,c,p,original)
    local now=exposure(p)
    editing=false
    row.restored=restored and now==original
    if not row.restored then row.restore_error=restored and ('readback '..tostring(now)) or tostring(restoreProblem) end
    if not ok then
        error(tostring(problem)..'; exposure restored='..tostring(row.restored)..(row.restore_error and (' ('..row.restore_error..')') or ''),0)
    end
    return row
end
return B
