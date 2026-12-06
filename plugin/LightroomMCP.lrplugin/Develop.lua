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
local function snapshots(photo)
    local out=J.array()
    for _,item in ipairs(photo:getDevelopSnapshots() or {}) do
        out[#out+1]={snapshot_id=tostring(item.snapshotID),name=item.name or item.snapshotName or J.null,sdk_id=item.snapshotID}
    end
    return out
end
local function public(rows)
    local out=J.array();for _,row in ipairs(rows) do out[#out+1]={snapshot_id=row.snapshot_id,name=row.name} end;return out
end
local function findSnapshot(photo,id)
    for _,row in ipairs(snapshots(photo)) do if row.snapshot_id==id then return row end end
    U.fail('SNAPSHOT_NOT_FOUND','No snapshot '..id..' on this photo; list_snapshots shows current IDs')
end
function D.snapshot(a)
    local c=C.active(a);local p=C.resolve(c,a.photo_id);local name
    C.write(c,'Create Develop snapshot',function()name=snapshot(p,a.name)end)
    local result={photo_ref=C.ref(c,p),name=name}
    local ok,rows=import('LrTasks').pcall(snapshots,p)
    if ok then for _,row in ipairs(rows) do if row.name==name then result.snapshot_id=row.snapshot_id end end end
    return result
end
function D.snapshots(a)
    local c=C.active(a);local p=C.resolve(c,a.photo_id)
    return {photo_ref=C.ref(c,p),snapshots=public(snapshots(p))}
end
-- Lightroom shows these names in the History panel so photographers can see what was done.
local HISTORY_GROUPS={
    {'lens and geometry',function(k)return k:match('^Crop') or k:match('^Perspective') or k:match('^Lens') or k:match('^Defringe') or k=='AutoLateralCA' or k=='VignetteAmount' or k=='VignetteMidpoint' end},
    {'color grading',function(k)return k:match('^ColorGrade') or k:match('^SplitToning') end},
    {'B&W mix',function(k)return k:match('^GrayMixer') or k=='ConvertToGrayscale' end},
    {'calibration',function(k)return k=='ShadowTint' or k:match('^RedHue') or k:match('^RedSat') or k:match('^GreenHue') or k:match('^GreenSat') or k:match('^BlueHue') or k:match('^BlueSat') end},
    {'detail',function(k)return k:match('^Sharpen') or k=='Sharpness' or k:match('Noise') or k=='LuminanceSmoothing' end},
    {'effects',function(k)return k:match('^PostCropVignette') or k:match('^Grain') end},
    {'color',function(k)return k=='WhiteBalance' or k=='Temperature' or k=='Tint' or k=='Vibrance' or k=='Saturation' or k:match('Adjustment') or k:match('^ToneCurvePV2012%u') end},
    {'tone',function()return true end},
}
function D.historyName(settings)
    local found,labels={},{}
    for key in pairs(settings) do
        for i,group in ipairs(HISTORY_GROUPS) do if group[2](key) then found[i]=true;break end end
    end
    for i,group in ipairs(HISTORY_GROUPS) do if found[i] then labels[#labels+1]=group[1] end end
    -- Readers expect basic tone first.
    if found[#HISTORY_GROUPS] then table.remove(labels);table.insert(labels,1,'tone') end
    if #labels>3 then labels={labels[1],labels[2],'more'} end
    local text=#labels>1 and table.concat(labels,', ',1,#labels-1)..' and '..labels[#labels] or (labels[1] or 'settings')
    return 'Lightroom MCP: '..text
end
-- The one settings write. In Lightroom Classic 16, writing ConvertToGrayscale
-- alone flips the flag but keeps the colour profile and rendering, and the
-- Quick Develop treatment switch acts late and unpredictably. What switches the
-- treatment is the profile table itself, so for raw files the matching Adobe
-- profile goes into the same write (one History step). A caller's own Look
-- (copy, preset) is kept; a photo already in the wanted treatment keeps its
-- profile; non-raw files get the flag only and the readback decides. Must run
-- inside catalog write access; current is the state read before the write.
local function adobeLook(gray)
    local p={AILook={},CameraProfile='Adobe Standard',ConvertToGrayscale=gray,FilterList={},PointColors={},ProcessVersion='15.4',ToneCurveName2012='',
        ToneCurvePV2012Blue={0,0,255,255},ToneCurvePV2012Green={0,0,255,255},ToneCurvePV2012Red={0,0,255,255},Version='19.0.1'}
    if gray then p.Clarity2012=8;p.LookTable='73ED6C18DDE909DD7EA2D771F5AC282D';p.ToneCurvePV2012={0,0,64,56,128,128,192,197,255,255}
    else p.LookTable='E1095149FDB39D7A057BAB208837E2E1';p.ToneCurvePV2012={0,0,22,16,40,35,127,127,224,230,240,246,255,255} end
    return {Amount=1,Copyright='\194\169 2018 Adobe Systems, Inc.',Group={['x-default']='Profiles'},Name=gray and 'Adobe Monochrome' or 'Adobe Color',
        Parameters=p,SupportsAmount=false,SupportsMonochrome=false,SupportsOutputReferred=false,
        UUID=gray and '0CFE8F8AB5F63B2A73CE0B0077D20817' or 'B952C231111CD8E0ECCF14B86BAA7077'}
end
D.adobeLook=adobeLook
local RAW={RAW=true,DNG=true}
function D.write(photo,settings,history,current,flatten)
    local gray=settings.ConvertToGrayscale
    if type(gray)=='boolean' and settings.Look==nil and not(current and D.treatmentHolds(current,gray)) and RAW[photo:getRawMetadata('fileFormat')] then
        local out={};for k,v in pairs(settings) do out[k]=v end
        out.Look=adobeLook(gray);settings=out
    end
    photo:applyDevelopSettings(settings,history,flatten)
end
-- Whether the profile/look agrees with the treatment: true/false, or nil when
-- Lightroom reports no look to judge by.
local function lookIsGray(s)
    local look=s.Look
    if type(look)~='table' then return nil end
    if type(look.Parameters)=='table' and type(look.Parameters.ConvertToGrayscale)=='boolean' then return look.Parameters.ConvertToGrayscale end
    if type(look.Name)=='string' then local n=look.Name:lower();return n:find('monochrome',1,true)~=nil or n:find('b&w',1,true)~=nil end
    return nil
end
function D.treatmentHolds(s,gray)
    local lookGray=lookIsGray(s)
    if s.ConvertToGrayscale==gray and (lookGray==nil or lookGray==gray) then return true end
    local look=type(s.Look)=='table' and s.Look or {}
    return false,'ConvertToGrayscale='..tostring(s.ConvertToGrayscale)..' Look='..tostring(look.Name)..' Look.ConvertToGrayscale='..tostring(type(look.Parameters)=='table' and look.Parameters.ConvertToGrayscale)
end
-- Lightroom restamps a profile's Parameters.Version with its own version when
-- the profile is written, so that stamp is not part of what was requested.
local function held(key,got,wanted)
    if key~='Look' or type(got)~='table' or type(wanted)~='table' or type(got.Parameters)~='table' or type(wanted.Parameters)~='table' then return U.equal(got,wanted) end
    local g,w=got.Parameters.Version,wanted.Parameters.Version
    got.Parameters.Version=nil;wanted.Parameters.Version=nil
    local same=U.equal(got,wanted)
    got.Parameters.Version=g;wanted.Parameters.Version=w
    return same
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
    local size=a.chunk_size or 50;local results=J.array();local updated=0
    report('read_settings')
    -- Whole-request preflight precedes every snapshot or mutation.
    local allPhotos=photos;photos={};local rejected={}
    local automatic=Preferences.prefs().automaticConflictChecks==true
    local snapshots=Preferences.snapshot(a)
    local initial={}
    local function expected(p)return expectedFor and expectedFor(p) or a.expected_settings end
    -- The preflight read and prepared values are reused by the chunk below, so each
    -- photo is read once before writing (relative values resolve from this read).
    local preflight={}
    for _,p in ipairs(allPhotos) do
        local ok,err=Tasks.pcall(function()
            local current=(prepare or automatic or expected(p)) and read(p)
            U.expect(current,expected(p))
            if automatic then initial[p]=current end
            if prepare then preflight[p]={measure('validate_prepare',prepare,current,p),current} end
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
        -- before[i] is the baseline for the reported changed keys.
        local rows,prepared,before=J.array(),{},{}
        local ok,err=Tasks.pcall(function()
            for i=first,last do
                local hit=preflight[photos[i]]
                if hit then prepared[i]=hit[1] or {};before[i]=hit[2];preflight[photos[i]]=nil
                else
                    local current=(prepare or expected(photos[i])) and read(photos[i])
                    before[i]=current or nil
                    U.expect(current,expected(photos[i]))
                    prepared[i]=prepare and measure('validate_prepare',prepare,current,photos[i]) or {}
                end
                rows[#rows+1]={photo_ref=C.ref(c,photos[i]),status='unattempted'}
            end
        end)
        if not ok then
            if #results==0 then error(err,0) end
            stopped='partial';stopError=tostring(err)
            rows=J.array();for i=first,last do rows[#rows+1]={photo_ref=C.ref(c,photos[i]),status='unattempted',message=stopError} end
            checkpoint(chunk,'completed',rows);for _,row in ipairs(rows) do results[#results+1]=row end;break
        end
        -- Without snapshots nothing happens between 'prepared' and 'applying', so a
        -- one-photo request writes only the 'applying' marker; the running claim
        -- already blocks writes after a crash before that marker.
        if snapshots or #allPhotos>1 then checkpoint(chunk,'prepared',rows) end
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
                local current=before[i]
                if automatic or expected(photos[i]) or not current then current=read(photos[i]);before[i]=current end
                if automatic then
                    U.check(U.equal(initial[photos[i]],current),'STALE_EDIT','Photo changed while this edit was being prepared')
                end
                if expected(photos[i]) then U.expect(current,expected(photos[i])) end
            end
            C.write(c,'Lightroom MCP Develop chunk',function()
                for i=first,last do
                    local row=rows[i-first+1];row.status='uncertain'
                    local applied,message=Tasks.pcall(measure,'sdk_apply',apply,photos[i],prepared[i],before[i])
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
                        local differs={};for key,wanted in pairs(prepared[i]) do if not held(key,value[key],wanted) then differs[#differs+1]=key end end
                        table.sort(differs)
                        if #differs>0 then row.status='uncertain';row.error='Develop readback differs from requested values ('..table.concat(differs,', ',1,math.min(#differs,8))..(#differs>8 and ', ...' or '')..'); inspect before retrying' end
                        local gray=prepared[i].ConvertToGrayscale
                        if type(gray)=='boolean' then
                            local holds,seen=D.treatmentHolds(value,gray)
                            if not holds then row.status='uncertain';row.error='TREATMENT_NOT_APPLIED: Lightroom did not switch the photo to '..(gray and 'black and white' or 'colour')..'; inspect before retrying';row.treatment_readback=seen end
                        end
                    end
                else row.status='uncertain';row.error=tostring(value) end
            end
            if row.status=='applied' then updated=updated+1 else stopped='partial' end
            compact[#compact+1]=U.clone(row)
        end
        timing.readback=(timing.readback or 0)+math.max(0,(Date.currentTime()-readbackStarted)*1000)
        checkpoint(chunk,'completed',compact)
        -- Readback is reported as the keys that changed, never complete state.
        for i=first,last do
            local row=rows[i-first+1]
            if settings[i] and before[i] then row.changed=measure('readback_diff',U.changed,before[i],settings[i])
                if prepared and prepared[i] and prepared[i].Look==nil and row.changed.ConvertToGrayscale~=nil then row.changed.Look=nil end
            end
            results[#results+1]=row
        end
        if stopped then break end
    end
    for i=#results+1,#photos do results[#results+1]={photo_ref=C.ref(c,photos[i]),status='unattempted'} end
    local byRef={};for _,row in ipairs(results) do byRef[row.photo_ref]=row end
    local ordered=J.array()
    for _,p in ipairs(allPhotos) do local ref=C.ref(c,p);ordered[#ordered+1]=byRef[ref] or rejected[ref] end
    timing.total=math.max(0,(Date.currentTime()-started)*1000)
    return {updated=updated,photos=ordered,error=stopError,state=stopped or (next(rejected) and 'partial' or 'completed'),operation_id=ctx and ctx.operation_id,chunk_size=size,timings_ms=timing,detail=a.detail}
end
-- Public write result: photos sharing status, changed keys and error are one
-- entry. Operation ID, per-input mapping and diagnostics appear only when an
-- input was not cleanly applied, or with detail=true.
local DETAIL_ONLY={'chunk_size','timings_ms','look','preset','snapshot','history_name'}
local function mapped(result,batch)
    local clean=result.state=='completed';local inputs
    if batch then
        local byRef={};for _,row in ipairs(result.photos) do byRef[row.photo_ref]=row end
        inputs=J.array()
        for _,item in ipairs(batch.items) do
            local row=U.clone(item);local outcome=byRef[item.photo_ref]
            if outcome then row.status=item.duplicate and 'skipped' or outcome.status;row.outcome=outcome.status end
            if not outcome then result.state='partial' end
            if not outcome or item.duplicate or outcome.status~='applied' then clean=false end
            inputs[#inputs+1]=row
        end
    end
    local out={state=result.state,updated=result.updated,error=result.error}
    local rows,snapshots=J.array(),{}
    for _,row in ipairs(result.photos) do
        if row.snapshot_name then snapshots[row.photo_ref]=row.snapshot_name end
        if row.status~='applied' then clean=false end
        rows[#rows+1]={photo_ref=row.photo_ref,status=row.status,changed=row.changed,error=row.error,message=row.message,treatment_readback=row.treatment_readback}
    end
    out.results=U.group(rows)
    if next(snapshots) then out.snapshots=snapshots end
    if result.detail or not clean then out.operation_id=result.operation_id;out.input_results=inputs end
    if result.detail then for _,k in ipairs(DETAIL_ONLY) do out[k]=result[k] end end
    return out
end
local typed
-- Compact Develop state: what an editor needs to judge a photo, not the full
-- SDK table. Typed keys are reported only where they differ from Lightroom's
-- default (develop.json neutral); keys without a neutral are always reported.
local CROP={'CropLeft','CropTop','CropRight','CropBottom','CropAngle'}
local CURVES={'ToneCurveName2012','ToneCurvePV2012','ToneCurvePV2012Red','ToneCurvePV2012Green','ToneCurvePV2012Blue'}
local MASK_LISTS={'MaskGroupBasedCorrections','PaintBasedCorrections','GradientBasedCorrections','CircularGradientBasedCorrections'}
-- Present on unedited photos (as-shot white balance, import lens defaults).
local NOT_EDITS={Temperature=true,Tint=true,LensProfileEnable=true,AutoLateralCA=true}
function D.compact(s)
    typed=typed or V.typed()
    local values,edited={},false;local mono=s.ConvertToGrayscale==true
    for key,def in pairs(typed) do
        local v=s[key]
        -- B&W mix values have no effect on colour photos.
        if v~=nil and v~=J.null and not(def.neutral~=nil and U.equal(v,def.neutral)) and (mono or not key:match('^GrayMixer')) then
            values[key]=U.clone(v);edited=edited or not NOT_EDITS[key]
        end
    end
    local out={settings=values,mono=mono or nil}
    if type(s.CameraProfile)=='string' then out.profile=s.CameraProfile end
    if type(s.Look)=='table' and type(s.Look.Name)=='string' and s.Look.Name~=out.profile then out.look=s.Look.Name end
    for _,k in ipairs(CROP) do if values[k]~=nil then out.crop=true end end
    for _,k in ipairs(CURVES) do if values[k]~=nil then out.curve=true end end
    local masks=0;for _,k in ipairs(MASK_LISTS) do if type(s[k])=='table' then masks=masks+#s[k] end end
    if masks>0 then out.masks=masks;edited=true end
    out.edited=edited or nil
    return out
end
local function view(a,settings)
    if a.detail then return {settings=settings} end
    if a.keys then local out={};for _,k in ipairs(a.keys) do out[k]=settings[k] end;return {settings=out} end
    return D.compact(settings)
end
function D.get(a)
    local c=C.active(a)
    if a.photo_id then local p=C.resolve(c,a.photo_id);local out=view(a,state(p));out.photo_ref=C.ref(c,p);return out end
    local batch=C.resolveMany(c,a.photo_ids,{allow_partial=a.allow_partial})
    local result={photos=J.array(),state='completed'};local bytes=0;local clean=true
    local Tasks=import 'LrTasks'
    for _,p in ipairs(batch.photos) do
        local row={photo_ref=C.ref(c,p)}
        local ok,value,size=Tasks.pcall(function()local out=view(a,state(p));return out,#J.encode(out)end)
        if ok then
            if bytes+size<=4*1024*1024 then for k,v in pairs(value) do row[k]=v end;row.status=a.detail and 'read' or nil;bytes=bytes+size
            else row.status='omitted';row.settings_omitted=true;row.message='Settings budget reached; retry this photo in a smaller batch' end
        else row.status='failed';row.message=tostring(value) end
        if row.status and row.status~='read' then result.state='partial' end
        result.photos[#result.photos+1]=row
    end
    -- The per-input mapping is only news when an input was not read exactly once.
    for _,item in ipairs(batch.items) do if item.status~='resolved' or item.duplicate then clean=false end end
    local rows=result.photos
    -- Photos in identical state are reported once (detail keeps one row per photo).
    if not a.detail then
        local read=J.array();for _,row in ipairs(rows) do if not row.status then read[#read+1]=row end end
        result.common=U.hoist(read,'settings');result.photos=nil;result.results=U.group(rows)
    end
    if not(a.detail or not clean or result.state~='completed') then return result end
    local byRef={};for _,row in ipairs(rows) do byRef[row.photo_ref]=row end
    result.input_results=J.array()
    for _,item in ipairs(batch.items) do
        local row=U.clone(item);local outcome=byRef[item.photo_ref]
        if outcome then local status=outcome.status or 'read';row.status=item.duplicate and 'skipped' or status;row.outcome=status
        else result.state='partial' end
        result.input_results[#result.input_results+1]=row
    end
    return result
end
-- edits items name one photo (photo_ref) or a group (photo_ids) with the same
-- settings. Returns one entry per photo in input order; checks the item shape,
-- exposure_offsets keys (written as in the item's photo list) and the 1000 limit.
function D.expand(edits)
    local flat=J.array()
    for i,edit in ipairs(edits) do
        U.check((edit.photo_ref==nil)~=(edit.photo_ids==nil),'INVALID_ARGUMENT','edits['..i..'] needs photo_ref or photo_ids, not both')
        local list=edit.photo_ids or {edit.photo_ref};local listed={}
        for j,selector in ipairs(list) do
            listed[selector]=true
            flat[#flat+1]={edit=edit,index=edit.photo_ids and j or nil,selector=selector,offset=edit.exposure_offsets and edit.exposure_offsets[selector] or nil}
        end
        for key,stops in pairs(edit.exposure_offsets or {}) do
            U.check(listed[key],'INVALID_ARGUMENT','edits['..i..'].exposure_offsets: '..tostring(key)..' is not in this item\'s photo list')
            U.check(type(stops)=='number' and stops>=-5 and stops<=5,'INVALID_ARGUMENT','edits['..i..'].exposure_offsets.'..tostring(key)..' must be a number -5..5')
        end
    end
    U.check(#flat<=1000,'INVALID_ARGUMENT','edits name '..#flat..' photos; the limit is 1000')
    return flat
end
function D.unique(item)
    U.check(not item.duplicate,'DUPLICATE_TARGET','Photo '..tostring(item.input)..' appears more than once in edits')
end
-- Replace an entry's selector with its resolved reference.
function D.rename(e,ref)
    if e.index then e.edit.photo_ids[e.index]=ref else e.edit.photo_ref=ref end
    e.selector=ref
end
-- Rebuild exposure_offsets with the (possibly renamed) selectors.
function D.rekey(flat)
    local offsets={}
    for _,e in ipairs(flat) do if e.edit.exposure_offsets then
        offsets[e.edit]=offsets[e.edit] or {}
        if e.offset~=nil then offsets[e.edit][e.selector]=e.offset end
    end end
    for edit,map in pairs(offsets) do edit.exposure_offsets=map end
end
local function round(v,integer)
    if integer then return math.floor(v+.5) end
    return math.floor(v*100+.5)/100
end
-- Absolute values for one photo: relative deltas added to the current values and
-- clamped; an exposure offset is added to the final Exposure2012 (or the current one).
function D.resolve(current,settings,relative,offset)
    if not relative and offset==nil then V.edit(current,settings);return U.sdk(settings) end
    local typed=V.typed();local out=U.clone(settings);local raw={}
    local function base(k)
        local v=current[k];if type(v)~='number' then v=type(typed[k].neutral)=='number' and typed[k].neutral or 0 end;return v
    end
    if relative then for k,v in pairs(settings) do raw[k]=base(k)+v end end
    if offset~=nil then raw.Exposure2012=(raw.Exposure2012 or out.Exposure2012 or base('Exposure2012'))+offset end
    for k,v in pairs(raw) do
        local lo,hi,integer=V.range(k,current[k])
        out[k]=round(math.max(lo,math.min(hi,v)),integer)
    end
    V.edit(current,out)
    return U.sdk(out)
end
function D.set(a,ctx)
    local c=C.active(a)
    local function apply(photo,settings,current)D.write(photo,settings,D.historyName(settings),current)end
    if a.photo_id then
        V.settings(a.settings,a.relative)
        return mapped(mutate(c,{C.resolve(c,a.photo_id)},a,function(current)return D.resolve(current,a.settings,a.relative)end,apply,ctx))
    end
    local flat=D.expand(a.edits)
    for i,edit in ipairs(a.edits) do V.settings(edit.settings,edit.relative,'edits['..i..'].settings') end
    local selectors=J.array();for _,e in ipairs(flat) do selectors[#selectors+1]=e.selector end
    local batch=C.resolveMany(c,selectors,{allow_partial=a.allow_partial});local entries={}
    for i,item in ipairs(batch.items) do
        D.unique(item)
        if item.photo_ref then entries[item.photo_ref]=flat[i] end
    end
    return mapped(mutate(c,batch.photos,a,function(current,p)
        local e=entries[C.ref(c,p)];return D.resolve(current,e.edit.settings,e.edit.relative,e.offset)
    end,apply,ctx,function(p)return entries[C.ref(c,p)].edit.expected_settings end),batch)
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
    return mapped(mutate(c,photos,a,function(current)V.edit(current,settings);return U.sdk(settings)end,function(photo,value,current)D.write(photo,value,'Lightroom MCP: copy '..(a.settings and D.historyName(value):sub(16) or 'all settings'),current)end,ctx),batch)
end
-- Reading a preset's name and UUID is a yielding SDK call each, so a full
-- index of several hundred presets costs seconds. It is kept briefly for
-- repeated lookups and dropped when this plug-in creates a preset.
local index,indexed
local INDEX_SECONDS=15
function D.forgetPresets()index=nil end
local function pluginEntries()
    local out={}
    for _,preset in ipairs(App.getDevelopPresetsForPlugin(_PLUGIN) or {}) do
        out[#out+1]={object=preset,name=preset:getName(),uuid=preset:getUuid(),folder='Plugin Develop Presets',scope='plugin'}
    end
    return out
end
local function entries(scope)
    if scope=='plugin' then return pluginEntries() end
    local now=import('LrDate').currentTime()
    if not index or now-indexed>INDEX_SECONDS or now<indexed then
        local out={}
        for _,folder in ipairs(App.developPresetFolders() or {}) do
            local folderName=folder:getName()
            for _,preset in ipairs(folder:getDevelopPresets()) do out[#out+1]={object=preset,name=preset:getName(),uuid=preset:getUuid(),folder=folderName,scope='lightroom'} end
        end
        for _,e in ipairs(pluginEntries()) do out[#out+1]=e end
        index,indexed=out,now
    end
    if scope==nil then return index end
    local out={};for _,e in ipairs(index) do if e.scope==scope then out[#out+1]=e end end;return out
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
-- No folder or query: folders with counts. Otherwise matching presets, paged;
-- the default lightroom scope is left out; scope=plugin means not visible in Develop.
function D.list(a)
    C.active(a)
    if a.folder==nil and a.query==nil then
        -- Folder names and counts only: no per-preset SDK call.
        local byKey,folders,total={},J.array(),0
        local function add(name,scope,count)
            if count==0 then return end
            local key=scope..'\0'..name;local f=byKey[key]
            if not f then f={name=name,count=0,scope=scope~='lightroom' and scope or nil};byKey[key]=f;folders[#folders+1]=f end
            f.count=f.count+count;total=total+count
        end
        for _,folder in ipairs(App.developPresetFolders() or {}) do add(folder:getName(),'lightroom',#(folder:getDevelopPresets() or {})) end
        add('Plugin Develop Presets','plugin',#(App.getDevelopPresetsForPlugin(_PLUGIN) or {}))
        table.sort(folders,function(x,y)if x.name==y.name then return tostring(x.scope)<tostring(y.scope) end;return x.name<y.name end)
        return {folders=folders,total=total}
    end
    local all=entries()
    local q=a.query and a.query:lower();local rows={}
    for _,e in ipairs(all) do
        if (a.folder==nil or e.folder==a.folder) and (q==nil or e.name:lower():find(q,1,true)) then rows[#rows+1]=e end
    end
    -- Never invoke yielding SDK methods inside table.sort's C comparator.
    table.sort(rows,function(x,y)if x.folder==y.folder then if x.name==y.name then return tostring(x.uuid)<tostring(y.uuid) end;return x.name<y.name end;return x.folder<y.folder end)
    local page,meta=U.page(rows,a);local out=J.array()
    for _,e in ipairs(page) do
        local r={name=e.name,uuid=e.uuid}
        if a.folder==nil then r.folder=e.folder end
        if e.scope~='lightroom' then r.scope=e.scope end
        out[#out+1]=r
    end
    local result={folder=a.folder,presets=out,total=meta.total}
    if meta.has_more then result.has_more=true end
    return result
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
    local preset=App.addDevelopPresetForPlugin(_PLUGIN,a.preset_name,U.sdk(captured));D.forgetPresets()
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
local AUTO_KEYS={tone={'AutoTone','Exposure2012','Contrast2012','Highlights2012','Shadows2012','Whites2012','Blacks2012','Vibrance','Saturation'},
    white_balance={'WhiteBalance','Temperature','Tint'}}
function D.auto(a,ctx)
    U.check(a.tone==true or a.white_balance==true,'INVALID_ARGUMENT','Set tone and/or white_balance to true')
    local c=C.active(a);local batch=C.resolveMany(c,a.photo_ids or {a.photo_id},{allow_partial=a.allow_partial})
    local settings,keys,names={},{},{}
    if a.tone then settings.AutoTone=true;names[#names+1]='tone';for _,k in ipairs(AUTO_KEYS.tone) do keys[#keys+1]=k end end
    if a.white_balance then settings.WhiteBalance='Auto';names[#names+1]='white balance';for _,k in ipairs(AUTO_KEYS.white_balance) do keys[#keys+1]=k end end
    local history='Lightroom MCP: auto '..table.concat(names,' and ')
    local result=mutate(c,batch.photos,a,function()return {} end,function(photo)
        -- Third argument flattens Auto into concrete slider values immediately (no UI).
        photo:applyDevelopSettings(U.sdk(settings),history,true)
    end,ctx)
    for _,row in ipairs(result.photos) do
        local any=false;for _,k in ipairs(keys) do if row.changed and row.changed[k]~=nil then any=true end end
        if row.status=='applied' and not any then row.message='No Auto-related value changed: Lightroom kept the current values or did not compute Auto for this file. Inspect before retrying.' end
    end
    result.history_name=history
    return mapped(result,batch)
end
function D.applySnapshot(a,ctx)
    local c=C.active(a);local p=C.resolve(c,a.photo_id);local chosen
    local result=mutate(c,{p},a,function()chosen=findSnapshot(p,a.snapshot_id);return {} end,function(photo)
        photo:applyDevelopSnapshot(chosen.sdk_id)
    end,ctx)
    result.snapshot={snapshot_id=chosen and chosen.snapshot_id or a.snapshot_id,name=chosen and chosen.name or J.null}
    return mapped(result)
end
function D.deleteSnapshot(a)
    U.check(a.confirm==true,'CONFIRMATION_REQUIRED','Deleting a snapshot requires confirm=true')
    local c=C.active(a);local p=C.resolve(c,a.photo_id);local chosen=findSnapshot(p,a.snapshot_id)
    C.write(c,'Lightroom MCP: delete snapshot',function()p:deleteDevelopSnapshot(chosen.sdk_id)end)
    local remaining=snapshots(p)
    for _,row in ipairs(remaining) do
        U.check(row.snapshot_id~=chosen.snapshot_id,'DELETE_UNVERIFIED','Lightroom still lists this snapshot after deletion; inspect before retrying')
    end
    return {photo_ref=C.ref(c,p),deleted={snapshot_id=chosen.snapshot_id,name=chosen.name},snapshots=public(remaining)}
end
-- The one guarded write path, shared with Looks.lua (apply_look).
D.guarded=mutate;D.mapped=mapped
return D
