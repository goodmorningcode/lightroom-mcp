local App=import 'LrApplication'
local UUID=import 'LrUUID'
local File=import 'LrFileUtils'
local Path=import 'LrPathUtils'
local C=require 'Catalog'
local U=require 'Util'
local J=require 'JSON'
local V=require 'Validate'
local Effects=require 'PresetEffects'
local Preferences=require 'EditPreferences'
local D={}
local function state(photo) return U.clone(photo:getDevelopSettings()) end
local function snapshot(photo,label)
    local name=(label or 'Before Lightroom MCP edit')..' '..os.date('!%Y-%m-%dT%H:%M:%SZ')..' '..UUID.generateUUID()
    photo:createDevelopSnapshot(name,false);return name
end
function D.snapshot(a)
    local c=C.active(a);local p=C.resolve(c,a.photo_id);local name
    C.write(c,'Create Develop snapshot',function()name=snapshot(p,a.name)end);return {photo_ref=C.ref(c,p),name=name}
end
local function mutate(c,photos,a,prepare,apply,ctx,expectedFor)
    local Tasks=import 'LrTasks'
    local Date=import 'LrDate'
    local started=Date.currentTime();local timing={}
    local function measure(key,fn,...)
        local began=Date.currentTime();local ok,value=Tasks.pcall(fn,...)
        timing[key]=(timing[key] or 0)+math.max(0,(Date.currentTime()-began)*1000)
        if not ok then error(value,0) end
        return value
    end
    local function read(p)return measure('settings_read',state,p)end
    local report=ctx and ctx.progress or function()end
    local function checkpoint(...)if ctx and ctx.checkpoint then return measure('checkpoint',ctx.checkpoint,...) end end
    local size=a.chunk_size or 50;local results=J.array();local updated=0;local resultBytes=0
    report('read_settings')
    -- Whole-request preflight precedes every snapshot or mutation.
    local allPhotos=photos;photos={};local rejected={}
    local automatic=Preferences.prefs().automaticConflictChecks==true
    local snapshots=Preferences.snapshot(a)
    local initial={}
    local function expected(p)return expectedFor and expectedFor(p) or a.expected_settings end
    local singleFast=#allPhotos==1 and not automatic and not expected(allPhotos[1]) and not snapshots
    local singlePrepared
    for _,p in ipairs(allPhotos) do
        local ok,err=Tasks.pcall(function()
            local current=(prepare or automatic or expected(p)) and read(p)
            U.expect(current,expected(p))
            if automatic then initial[p]=current end
            if prepare then
                local value=measure('validate_prepare',prepare,current,p)
                if singleFast then singlePrepared=value end
            end
        end)
        if ok then photos[#photos+1]=p
        elseif not a.allow_partial then error(err,0)
        else rejected[C.ref(c,p)]={photo_ref=C.ref(c,p),status=tostring(err):find('STALE_EDIT',1,true) and 'conflict' or 'failed',message=tostring(err)} end
    end
    local stopped,stopError
    for first=1,#photos,size do
        local chunk=math.floor((first-1)/size)+1;local last=math.min(#photos,first+size-1)
        if ctx and ctx.check_cancel then
            local ok,err=Tasks.pcall(ctx.check_cancel)
            if not ok then
                if #results==0 then error(err,0) end
                stopped='cancelled';stopError=tostring(err);break
            end
        end
        local rows,prepared=J.array(),{}
        local ok,err=Tasks.pcall(function()
            for i=first,last do
                if singleFast then prepared[i]=singlePrepared or {}
                else
                    local current=(prepare or expected(photos[i])) and read(photos[i])
                    U.expect(current,expected(photos[i]))
                    prepared[i]=prepare and measure('validate_prepare',prepare,current,photos[i]) or {}
                end
                rows[#rows+1]={photo_ref=C.ref(c,photos[i]),status='unattempted',snapshot_name=J.null}
            end
        end)
        if not ok then
            if #results==0 then error(err,0) end
            stopped='partial';stopError=tostring(err)
            rows=J.array();for i=first,last do rows[#rows+1]={photo_ref=C.ref(c,photos[i]),status='unattempted',message=stopError,snapshot_name=J.null} end
            checkpoint(chunk,'completed',rows);for _,row in ipairs(rows) do results[#results+1]=row end;break
        end
        checkpoint(chunk,'prepared',rows)
        if snapshots then
            report('snapshot')
            local good,problem=Tasks.pcall(function()C.write(c,'Lightroom MCP safety snapshots',function()
                for i=first,last do rows[i-first+1].snapshot_name=snapshot(photos[i]) end
            end,timing)end)
            if not good then
                for _,row in ipairs(rows) do row.error=tostring(problem) end
                checkpoint(chunk,'completed',rows)
                for _,row in ipairs(rows) do results[#results+1]=row end
                stopped='partial';break
            end
        end
        -- Snapshots are committed before Camera Raw is invoked. This durable marker
        -- makes a crash distinguishable from a chunk that was never dispatched.
        checkpoint(chunk,'applying',rows)
        report('apply_settings')
        local good,problem=Tasks.pcall(function()
            -- Develop reads must stay outside catalog write access. This is an
            -- optimistic check, not exclusion of a later manual/plugin race.
            for i=first,last do
                local current=(automatic or expected(photos[i])) and read(photos[i])
                if automatic then
                    U.check(U.equal(initial[photos[i]],current),'STALE_EDIT','Photo changed while this edit was being prepared')
                end
                if expected(photos[i]) then U.expect(current,expected(photos[i])) end
            end
            C.write(c,'Lightroom MCP Develop chunk',function()
                for i=first,last do
                    local row=rows[i-first+1];row.status='uncertain'
                    local applied,message=Tasks.pcall(measure,'sdk_apply',apply,photos[i],prepared[i])
                    if not applied then row.error=tostring(message);break end
                    row.status='applied'
                end
            end,timing)
        end)
        if not good then stopError=tostring(problem);for _,row in ipairs(rows) do if row.status=='applied' then row.status='uncertain' end;row.error=stopError end end
        report('readback')
        local readbackStarted=Date.currentTime()
        local settings={};local compact=J.array()
        for i=first,last do
            local row=rows[i-first+1]
            if row.status~='unattempted' then
                local readOk,value=Tasks.pcall(read,photos[i])
                if readOk then
                    settings[i]=value
                    if row.status=='applied' and prepare then
                        local matches=true;for key,wanted in pairs(prepared[i]) do if not U.equal(value[key],wanted) then matches=false end end
                        if not matches then row.status='uncertain';row.error='Develop readback differs from requested values; inspect before retrying' end
                    end
                else row.status='uncertain';row.error=tostring(value) end
            end
            if row.status=='applied' then updated=updated+1 else stopped='partial' end
            compact[#compact+1]=U.clone(row)
        end
        timing.readback=(timing.readback or 0)+math.max(0,(Date.currentTime()-readbackStarted)*1000)
        checkpoint(chunk,'completed',compact)
        for i=first,last do
            local row=rows[i-first+1];local value=settings[i]
            if value then
                local bytes=#measure('readback_encoding',J.encode,value)
                if resultBytes+bytes<4*1024*1024 then row.settings=value;resultBytes=resultBytes+bytes else row.settings_omitted=true end
            end
            results[#results+1]=row
        end
        if stopped then break end
    end
    for i=#results+1,#photos do results[#results+1]={photo_ref=C.ref(c,photos[i]),status='unattempted',snapshot_name=J.null} end
    local byRef={};for _,row in ipairs(results) do byRef[row.photo_ref]=row end
    local ordered=J.array()
    for _,p in ipairs(allPhotos) do local ref=C.ref(c,p);ordered[#ordered+1]=byRef[ref] or rejected[ref] end
    timing.total=math.max(0,(Date.currentTime()-started)*1000)
    return {updated=updated,photos=ordered,error=stopError,state=stopped or (next(rejected) and 'partial' or 'completed'),operation_id=ctx and ctx.operation_id,chunk_size=size,timings_ms=timing}
end
local function mapped(result,batch)
    local byRef={};for _,row in ipairs(result.photos) do byRef[row.photo_ref]=row end
    result.input_results=J.array()
    for _,item in ipairs(batch.items) do
        local row=U.clone(item);local outcome=byRef[item.photo_ref]
        if outcome then row.status=item.duplicate and 'skipped' or outcome.status;row.outcome=outcome.status end
        if not outcome then result.state='partial' end
        result.input_results[#result.input_results+1]=row
    end
    return result
end
function D.get(a)
    local c=C.active(a)
    if a.photo_id then local p=C.resolve(c,a.photo_id);return {photo_ref=C.ref(c,p),settings=state(p)} end
    local batch=C.resolveMany(c,a.photo_ids,{allow_partial=a.allow_partial})
    local result={photos=J.array(),state='completed'};local bytes=0
    local Tasks=import 'LrTasks'
    for _,p in ipairs(batch.photos) do
        local row={photo_ref=C.ref(c,p)}
        local ok,value,size=Tasks.pcall(function()local settings=state(p);return settings,#J.encode(settings)end)
        if ok then
            if bytes+size<=4*1024*1024 then row.status='read';row.settings=value;bytes=bytes+size
            else row.status='omitted';row.settings_omitted=true;row.message='Settings budget reached; retry this photo in a smaller batch' end
        else row.status='failed';row.message=tostring(value) end
        if row.status~='read' then result.state='partial' end
        result.photos[#result.photos+1]=row
    end
    return mapped(result,batch)
end
function D.set(a,ctx)
    local c=C.active(a)
    local function apply(photo,settings)photo:applyDevelopSettings(settings)end
    if a.photo_id then
        return mutate(c,{C.resolve(c,a.photo_id)},a,function(current)V.edit(current,a.settings);return U.sdk(a.settings)end,apply,ctx)
    end
    local selectors=J.array();for _,edit in ipairs(a.edits) do selectors[#selectors+1]=edit.photo_ref end
    local batch=C.resolveMany(c,selectors,{allow_partial=a.allow_partial});local edits={}
    for i,item in ipairs(batch.items) do
        U.check(not item.duplicate,'DUPLICATE_TARGET','Each photo may appear only once in edits')
        if item.photo_ref then edits[item.photo_ref]=a.edits[i] end
    end
    return mapped(mutate(c,batch.photos,a,function(current,p)
        local settings=edits[C.ref(c,p)].settings;V.edit(current,settings);return U.sdk(settings)
    end,apply,ctx,function(p)return edits[C.ref(c,p)].expected_settings end),batch)
end
function D.copy(a,ctx)
    local c=C.active(a);local source=C.resolve(c,a.source_id);local settings=state(source)
    if a.settings then
        local subset={}
        for _,k in ipairs(a.settings) do U.check(settings[k]~=nil,'SETTING_UNAVAILABLE','Source has no setting '..k);subset[k]=settings[k] end
        settings=subset
    end
    local batch=C.resolveMany(c,a.target_ids,{allow_partial=a.allow_partial});local photos=batch.photos
    for _,p in ipairs(photos) do U.check(p~=source,'INVALID_TARGET','Source must not also be a target') end
    return mapped(mutate(c,photos,a,function(current)V.edit(current,settings);return U.sdk(settings)end,function(photo,value)photo:applyDevelopSettings(value)end,ctx),batch)
end
local function entries(scope)
    local out={}
    for _,folder in ipairs(scope~='plugin' and App.developPresetFolders() or {}) do
        local folderName=folder:getName()
        for _,preset in ipairs(folder:getDevelopPresets()) do out[#out+1]={object=preset,name=preset:getName(),uuid=preset:getUuid(),folder=folderName,scope='lightroom'} end
    end
    for _,preset in ipairs(scope~='lightroom' and App.getDevelopPresetsForPlugin(_PLUGIN) or {}) do
        out[#out+1]={object=preset,name=preset:getName(),uuid=preset:getUuid(),folder='Plugin Develop Presets',scope='plugin'}
    end
    return out
end
local function summary(e)
    return {name=e.name,uuid=e.uuid,folder=e.folder,scope=e.scope,visible_in_develop=e.scope=='lightroom'}
end
local function resolve(a)
    local found
    for _,e in ipairs(entries(a.preset_scope)) do
        if (not a.preset_name or a.preset_name==e.name) and (not a.preset_uuid or a.preset_uuid==e.uuid) and (not a.preset_folder or a.preset_folder==e.folder) and (not a.preset_scope or a.preset_scope==e.scope) then
            U.check(not found,'AMBIGUOUS_PRESET','Specify preset_uuid or folder/scope');found=e
        end
    end
    U.check(found,'PRESET_NOT_FOUND','No matching Develop preset');return found
end
function D.list(a)
    C.active(a);local out=J.array();for _,e in ipairs(entries()) do out[#out+1]=summary(e) end
    -- Never invoke yielding SDK methods inside table.sort's C comparator.
    table.sort(out,function(a,b)if a.folder==b.folder then if a.name==b.name then return tostring(a.uuid)<tostring(b.uuid) end;return a.name<b.name end;return a.folder<b.folder end)
    return {presets=out}
end
function D.preset(a)
    C.active(a);local e=resolve(a);local out=summary(e);local settings=e.object:getSetting()
    out.effects=Effects.summarize(settings)
    if a.include_settings~=false then out.settings=U.clone(settings) end
    out.file=e.object:getFile() or J.null;return out
end
function D.compare(a)
    C.active(a);local base,candidate=resolve(a.base),resolve(a.candidate)
    local left,right=U.clone(base.object:getSetting()),U.clone(candidate.object:getSetting());local differences=J.array()
    local function diff(x,y,path)
        if U.equal(x,y) then return end
        if type(x)=='table' and type(y)=='table' and x~=J.null and y~=J.null then
            local keys,seen={},{}
            for k in pairs(x) do if k~='MaskID' and k~='CorrectionID' then seen[k]=true;keys[#keys+1]=k end end
            for k in pairs(y) do if not seen[k] and k~='MaskID' and k~='CorrectionID' then keys[#keys+1]=k end end
            table.sort(keys,function(p,q)return tostring(p)<tostring(q)end)
            for _,k in ipairs(keys) do diff(x[k],y[k],path..'/'..tostring(k):gsub('~','~0'):gsub('/','~1')) end
        else differences[#differences+1]={path=path,before=x==nil and J.null or x,after=y==nil and J.null or y} end
    end
    diff(left,right,'');return {base=summary(base),candidate=summary(candidate),differences=differences,identical=#differences==0}
end
function D.create(a)
    local c=C.active(a);local p=C.resolve(c,a.photo_id);local settings=state(p);local captured={}
    for _,e in ipairs(entries('plugin')) do U.check(e.name~=a.preset_name,'PRESET_EXISTS','Use a new checkpoint name') end
    for _,k in ipairs(a.settings) do U.check(settings[k]~=nil,'SETTING_UNAVAILABLE','Source has no setting '..k);captured[k]=settings[k] end
    V.curves(captured)
    local preset=App.addDevelopPresetForPlugin(_PLUGIN,a.preset_name,U.sdk(captured))
    U.check(preset,'PRESET_CREATE_FAILED','Lightroom did not create the checkpoint')
    local result={name=preset:getName(),uuid=preset:getUuid(),scope='plugin',visible_in_develop=false,source_photo_ref=C.ref(c,p),settings_verified=false}
    local ok,stored=import('LrTasks').pcall(function()return U.clone(preset:getSetting())end)
    if ok then
        result.settings=stored;result.settings_verified=U.equal(stored,captured)
        if not result.settings_verified then result.message='Stored preset differs from requested settings; inspect before reuse' end
    else result.requested_settings=captured;result.message='Preset created but readback failed: '..tostring(stored)..'; inspect this UUID rather than creating it again' end
    return result
end
function D.export(a)
    C.active(a);local e=resolve(a);local source=e.object:getFile()
    U.check(source and File.exists(source)=='file','NO_BACKING_FILE','This preset has no exportable backing file')
    local filename=U.leaf(a.filename or Path.leafName(source))
    U.check(string.lower(Path.extension(filename) or '')==string.lower(Path.extension(source) or ''),'WRONG_EXTENSION','Preserve the original preset format/extension')
    File.createAllDirectories(a.destination_dir);local destination=Path.child(a.destination_dir,filename)
    U.check(not File.exists(destination),'FILE_EXISTS','Preset export refuses overwrite')
    local copied,message=File.copy(source,destination);U.check(copied,'EXPORT_FAILED',message or 'Could not copy preset')
    return {path=destination,preset=summary(e)}
end
function D.apply(a,ctx)
    local c=C.active(a);local batch=C.resolveMany(c,a.photo_ids,{allow_partial=a.allow_partial});local photos=batch.photos;local e=resolve(a)
    local result=mutate(c,photos,a,nil,function(photo)
        if e.scope=='plugin' then photo:applyDevelopPreset(e.object,_PLUGIN) else photo:applyDevelopPreset(e.object) end
    end,ctx)
    result.preset=summary(e);return mapped(result,batch)
end
return D
