local J=require 'JSON'
local U=require 'Util'
local X=require 'Dispatch'
local Path=import 'LrPathUtils'
local File=import 'LrFileUtils'
local Tasks=import 'LrTasks'
local UUID=import 'LrUUID'
local Date=import 'LrDate'
local B={}
local Locks=require 'OperationLocks'
local active,queued={},{}
local MAX_ACTIVE=8
B.root=WIN_ENV and Path.child(Path.getStandardFilePath('appData'),'LightroomMCP') or Path.child(Path.getStandardFilePath('home'),'.config/lightroom-mcp')
-- Installers write the actual initialized location, avoiding SDK/environment path drift.
local hint=Path.child(_PLUGIN.path,'bridge-home.json')
if File.exists(hint)=='file' then
    local value=J.decode(U.read(hint,16384));require('Paths').validate(value.state_directory)
    B.root=value.state_directory
end
function B.dir(kind)return Path.child(Path.child(B.root,'spool'),kind)end
local function names(kind)
    local found={}
    for p in File.files(B.dir(kind)) do
        local name=Path.leafName(p)
        if name:match('^[%x%-]+%.json$') then found[#found+1]=p end
    end
    return found
end
local function validId(id)return type(id)=='string' and id:match('^%x%x%x%x%x%x%x%x%-%x%x%x%x%-%x%x%x%x%-%x%x%x%x%-%x%x%x%x%x%x%x%x%x%x%x%x$')~=nil end
local function receipt(path,id,result,ok)
    local response={version=1,id=id,ok=ok}
    if ok then response.result=result else
        local message=tostring(result);response.error={code=message:match('^([A-Z_]+):') or 'LIGHTROOM_ERROR',message=message}
    end
    local encoded=J.encode(response)
    if #encoded>8*1024*1024-512 then encoded=J.encode({version=1,id=id,ok=false,error={code='RESULT_TOO_LARGE',message='Operation may have completed. Reduce result batch size; do not blindly repeat writes.'}}) end
    U.atomic(path,encoded,false)
end
local function progress(id,action,phase)
    if active[id] then active[id].phase=phase end
    -- Diagnostics contain operation IDs and phases only, never photo contents.
    local log=io.open(Path.child(B.root,'operations.log'),'a')
    if log then log:write(os.date('!%Y-%m-%dT%H:%M:%SZ')..' '..id..' '..tostring(action)..' '..phase..'\n');log:close() end
end
local function finish(id,claim,result,ok)
    U.check(not(active[id] and active[id].failed),'CHECKPOINT_FAILED','Progress could not be saved; retain claim and locks for recovery')
    local resultPath=Path.child(B.dir('responses'),id..'.json')
    local encoded,err=Tasks.pcall(receipt,resultPath,id,result,ok)
    if not encoded then
        -- Keep the claim and locks when a receipt cannot be persisted. A write
        -- may have completed, so new writes must not blindly pass this barrier.
        if active[id] then active[id].failed=true;active[id].phase='receipt_failed' end
        error(err,0)
    end
    File.delete(claim);File.delete(Path.child(B.dir('cancel'),id..'.json'))
    active[id]=nil
end
function B.tick()
    local orphan=false
    for _,claim in ipairs(names('running')) do
        local id=Path.leafName(claim):gsub('%.json$','')
        if not active[id] then
            local resultPath=Path.child(B.dir('responses'),id..'.json')
            if File.exists(resultPath) then
                local ok,done=pcall(function()return J.decode(U.read(resultPath))end)
                if ok and done.version==1 and done.id==id and type(done.ok)=='boolean' then File.delete(claim)
                else orphan=true end
            else orphan=true end
        end
    end
    local pending,nextQueue={},{}
    for _,path in ipairs(names('requests')) do
        local entry=queued[path]
        if not entry then
            local ok,request=pcall(function()
                local value=J.decode(U.read(path))
                U.check(type(value)=='table' and value~=J.null and not J.isArray(value),'INVALID_REQUEST','Expected request object')
                U.check(value.created_at==nil or type(value.created_at)=='number','INVALID_REQUEST','created_at must be a number')
                return value
            end)
            entry={path=path,request=ok and request or nil,error=not ok and request or nil}
        end
        pending[#pending+1]=entry;nextQueue[path]=entry
    end
    -- Requests are atomically published and immutable for their operation ID.
    -- Cache only while the file is queued; removed/claimed entries cannot linger.
    queued=nextQueue
    table.sort(pending,function(a,b)
        local left,right=(a.request or {}).created_at or 0,(b.request or {}).created_at or 0
        return left==right and a.path<b.path or left<right
    end)
    local completed=false
    for _,entry in ipairs(pending) do
        local count=0;for _ in pairs(active) do count=count+1 end
        local request=entry.request
        -- Reserve one slot for status so slow previews/edits cannot hide health.
        if count<MAX_ACTIVE or (count==MAX_ACTIVE and request and request.action=='lightroom_status') then
            local path=entry.path;local id=Path.leafName(path):gsub('%.json$','')
            U.check(validId(id),'INVALID_REQUEST','Invalid request ID')
            local resultPath=Path.child(B.dir('responses'),id..'.json')
            if File.exists(resultPath) then File.delete(path);queued[path]=nil;completed=true
            else
                if not entry.prepared then
                    local started=Date.currentTime()
                    entry.valid,entry.problem=Tasks.pcall(function()
                        U.check(request and request.version==1 and request.id==id,'INVALID_REQUEST',entry.error or 'Protocol version or ID mismatch')
                        U.check(type(request.expires_at)=='number','INVALID_REQUEST','expires_at must be a number')
                        -- Lightroom keeps the loaded plug-in until it restarts; never run a mismatched one.
                        U.check(request.action=='lightroom_status' or request.daemon_version==nil or request.daemon_version==U.VERSION,'PLUGIN_VERSION_MISMATCH','Lightroom MCP was updated. Quit and reopen Lightroom Classic to finish the update.')
                        U.check(request.expires_at>=os.time(),'EXPIRED','Request expired before execution; no action was started')
                        entry.args,entry.resources=X.prepare(request.action,request.params)
                    end)
                    entry.preparedAt=Date.currentTime();entry.prepareMs=math.max(0,(entry.preparedAt-started)*1000)
                    -- Partial batches may still contain unresolved aliases. Re-resolve
                    -- those before scheduling so newly valid targets acquire locks too.
                    entry.prepared=not(request and type(request.params)=='table' and request.params.allow_partial)
                    if entry.prepared and entry.valid then request.params=nil end
                end
                local args,resources=entry.args,entry.resources
                local valid,err=Tasks.pcall(function()
                    if not entry.valid then error(entry.problem,0) end
                    -- A cached plan never bypasses expiry or a newly orphaned write.
                    U.check(request.expires_at>=os.time(),'EXPIRED','Request expired before execution; no action was started')
                    U.check(not(orphan and resources.write),'RECOVERY_REQUIRED','An earlier operation has no receipt. Inspect its outcome before more writes. Read tools remain available.')
                end)
                if not valid or Locks.available(active,resources) then
                    local claim=Path.child(B.dir('running'),id..'.json')
                    local moved,message=File.move(path,claim)
                    queued[path]=nil
                    -- The companion withdraws requests left unclaimed; a vanished file never ran.
                    if not moved then U.check(not File.exists(path),'CLAIM_FAILED',message or 'Could not claim request')
                    elseif not valid then finish(id,claim,err,false);completed=true
                    else
                        active[id]={resources=resources,phase='starting',action=request.action,started_at=os.time()}
                        Tasks.startAsyncTask(function()
                            local workerStarted=Date.currentTime()
                            local success,result=Tasks.pcall(function()
                                local function check_cancel()
                                    U.check(not File.exists(Path.child(B.dir('cancel'),id..'.json')),'CANCELLED','Cancelled before executing this stage')
                                end
                                local function report(phase)progress(id,request.action,phase)end
                                local function checkpoint(chunk,phase,rows)
                                    local saved,problem=Tasks.pcall(function()
                                        local value={version=1,operation_id=id,action=request.action,catalog_id=args.catalog_id,chunk=chunk,phase=phase,photos=rows}
                                        local bytes=J.encode(value);U.check(#bytes<1024*1024,'CHECKPOINT_TOO_LARGE','Progress exceeds limit')
                                        U.atomic(Path.child(B.dir('responses'),id..'.chunk-'..chunk..'-'..phase..'.json'),bytes,false)
                                    end)
                                    if not saved then active[id].failed=true;active[id].phase='checkpoint_failed';error(problem,0) end
                                end
                                U.check(request.expires_at>=os.time(),'EXPIRED','Request expired before execution; no action was started')
                                report('started')
                                return X.run(request.action,args,{operation_id=id,check_cancel=check_cancel,progress=report,checkpoint=checkpoint})
                            end)
                            if success and type(result)=='table' and result.timings_ms then
                                result.timings_ms.dispatch_prepare=entry.prepareMs
                                result.timings_ms.dispatch_start=math.max(0,(workerStarted-entry.preparedAt)*1000)
                                result.timings_ms.handler=math.max(0,(Date.currentTime()-workerStarted)*1000)
                                -- Request timestamps have whole-second precision; this is
                                -- an age observation, not a monotonic queue-duration span.
                                result.request_age_seconds=math.max(0,os.time()-(request.created_at or os.time()))
                            end
                            progress(id,request.action,success and 'completed' or 'failed')
                            local saved,saveError=Tasks.pcall(function()finish(id,claim,result,success)end)
                            if not saved and _G.LightroomMCPWorker then _G.LightroomMCPWorker.error=tostring(saveError) end
                            -- A lock-blocked request may now be runnable; keep the fast poll.
                            B.lastActivity=Date.currentTime()
                        end)
                        completed=true
                    end
                end
            end
        end
    end
    local count=0;local failed=false
    for _,operation in pairs(active) do count=count+1;failed=failed or operation.failed end
    if _G.LightroomMCPWorker then
        local state=_G.LightroomMCPWorker
        state.activeCount=count;state.recoveryRequired=orphan
        state.operations=J.array()
        for id,operation in pairs(active) do
            state.operations[#state.operations+1]={operation_id=id,action=operation.action,phase=operation.phase,elapsed_seconds=os.time()-operation.started_at}
        end
    end
    if completed then B.lastActivity=Date.currentTime() end
    U.check(not failed,'RECEIPT_FAILED','An operation receipt could not be saved. Its locks remain held; inspect disk space and permissions before recovery.')
    if count>0 then return 'working' end
    if orphan then return 'blocked_by_claim' end
    return completed and 'completed' or 'idle'
end
B.BEAT=5
function B.beat()
    local f=io.open(Path.child(B.root,'lightroom.json'),'wb')
    if f then f:write(J.encode({version=U.VERSION,at=os.time()}));f:close() end
end
-- Without a heartbeat the companion reports "not connected" at once instead of waiting.
function B.unbeat()pcall(function()os.remove(Path.child(B.root,'lightroom.json'))end)end
function B.start()
    if _G.LightroomMCPWorker and _G.LightroomMCPWorker.running then return end
    local state={running=true,instance=UUID.generateUUID(),status='starting'};_G.LightroomMCPWorker=state
    Tasks.startAsyncTask(function()
        local ok,err=Tasks.pcall(function()
            U.check(File.exists(Path.child(B.root,'config.json'))=='file','NOT_INITIALIZED','Run lightroom-mcp init before enabling the plugin')
            for _,kind in ipairs({'requests','running','responses','cancel','native','native-results'}) do U.check(File.exists(B.dir(kind))=='directory','NOT_INITIALIZED','Missing private mailbox directory') end
            local config=J.decode(U.read(Path.child(B.root,'config.json')))
            -- Idle interval is config.json poll_ms (50-1000 ms, read at start). After any
            -- request activity, poll every 5 ms for one second so follow-up calls of a
            -- conversation turn are not each charged a full idle interval.
            local idle=math.max(.05,math.min(1,(tonumber(config.poll_ms) or 50)/1000))
            local beat=0
            while state.running do
                -- Sign of life for the companion: it withdraws requests only while this is stale.
                if os.time()-beat>=B.BEAT then beat=os.time();Tasks.pcall(B.beat) end
                local success,result=Tasks.pcall(B.tick)
                state.status=success and result or 'error'
                if success then state.error=nil else state.error=tostring(result) end
                -- Local diagnostics omit incoming payloads, images and credentials.
                local recent=B.lastActivity and Date.currentTime()-B.lastActivity<1
                Tasks.sleep(not success and 1 or recent and .005 or idle)
            end
        end)
        if not ok then state.status='error';state.error=tostring(err) end
        state.running=false
        if _G.LightroomMCPWorker==state then B.unbeat() end
    end)
end
function B.stop()if _G.LightroomMCPWorker then _G.LightroomMCPWorker.running=false end;B.unbeat()end
function B.native(method,params,timeout)
    timeout=timeout or 240
    local id=UUID.generateUUID();local target=Path.child(B.dir('native-results'),id..'.json')
    U.atomic(Path.child(B.dir('native'),id..'.json'),J.encode({version=1,id=id,method=method,params=params,expires_at=os.time()+math.min(timeout,180)}),false)
    local deadline=os.time()+timeout
    while not File.exists(target) and os.time()<deadline do Tasks.sleep(.1) end
    if not File.exists(target) then
        if method=='doctor' then
            File.delete(Path.child(B.dir('native'),id..'.json'))
            U.fail('COMPANION_TIMEOUT','No response from the local MCP server within '..timeout..' seconds.')
        end
        U.fail('COMPANION_TIMEOUT','Companion did not respond. Inspect list_jobs before repeating a plan.')
    end
    local result=J.decode(U.read(target));U.check(result.id==id and result.version==1,'INVALID_RESPONSE','Native response mismatch')
    if method=='doctor' then File.delete(target) end
    U.check(result.response.ok,'COMPANION_ERROR',result.response.error and result.response.error.message or 'Request failed')
    return result.response.result
end
return B
