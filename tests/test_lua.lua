-- Executable SDK-model tests. These are not a substitute for Lightroom integration tests.
local root=assert(arg[1],'Pass project root')
local temp=assert(arg[2],'Pass temporary test directory')
local lfs=require 'lfs'
local hostRename=os.rename
os.rename=nil -- Lightroom does not expose Lua file-renaming APIs.
package.path=root..'/plugin/LightroomMCP.lrplugin/?.lua;'..package.path
local function mkdir(path)
    local current=''
    for part in path:gmatch('[^/]+') do current=current..'/'..part;lfs.mkdir(current) end
end
mkdir(temp)
local function write(path,text)mkdir(path:match('^(.*)/') or temp);local f=assert(io.open(path,'wb'));assert(f:write(text));f:close()end
local function read(path)local f=assert(io.open(path,'rb'));local t=f:read('*a');f:close();return t end
local function exists(path)local a=lfs.attributes(path);return a and (a.mode=='directory' and 'directory' or 'file') or nil end
local serial=0
local function uuid()serial=serial+1;return string.format('00000000-0000-4000-8000-%012x',serial)end
local File={move=function(source,target)if exists(target) then return false,'exists' end;return hostRename(source,target)end,exists=exists,createAllDirectories=mkdir,delete=function(p)return os.remove(p)end,
    copy=function(source,target)if exists(target) then return false,'exists' end;write(target,read(source));return true end,
    files=function(path)
        local entries={};for name in lfs.dir(path) do if name~='.' and name~='..' then entries[#entries+1]=path..'/'..name end end
        local i=0;return function()i=i+1;return entries[i]end
    end}
local Path={child=function(p,c)return p..'/'..c end,parent=function(p)return p:match('^(.*)/[^/]+$')end,leafName=function(p)return p:match('[^/]+$')end,
    extension=function(p)return p:match('%.([^./]+)$')end,getStandardFilePath=function()return temp..'/home'end}
local App,active,presets,pluginPresets={}
local moduleName,selectedMask,selectedSpot,controllerHook,createEmpty,eyeTool
local currentWrite
local editPrefs={}
local afterCommit={}
local function ready(obj)assert(obj.ready~=false,'SDK object read before its create transaction committed')end
local function newObject(obj)
    obj.ready=false;afterCommit[#afterCommit+1]=function()obj.ready=true end;return obj
end
local J=require 'JSON'
local U=require 'Util'
local function copy(v)return U.clone(v)end
local function plainSettings(v)
    if type(v)=='table' then
        assert(getmetatable(v)==nil,'JSON tags must never cross the native Lightroom settings boundary')
        for _,child in pairs(v) do plainSettings(child) end
    end
end
local function photo(id,path)
    local p={localIdentifier=id,raw={width=4000,height=3000,path=path,rating=0,pickStatus=0,isVirtualCopy=false,fileFormat='RAW',keywords={}},formatted={fileName='photo-'..id..'.dng',title=''},settings={Exposure2012=0,Temperature=5500,Tint=0,CropTop=0,CropLeft=0,CropBottom=1,CropRight=1,ParametricShadowSplit=25,ParametricMidtoneSplit=50,ParametricHighlightSplit=75,ToneCurvePV2012=J.array({0,0,255,255})},snapshots={}}
    function p:getRawMetadata(k)return self.raw[k]end
    function p:getFormattedMetadata(k)return self.formatted[k]end
    function p:getDevelopSettings()
        assert(not currentWrite,'Develop reads must remain outside catalog write gates');local out=copy(self.settings)
        -- Like Lightroom, a photo flagged black and white reports no colour keys.
        if out.ConvertToGrayscale==true then for k in pairs(self.settings) do if k:match('Adjustment%u') or k=='Saturation' or k=='Vibrance' then out[k]=nil end end end
        return out
    end
    -- Only a Look write changes what renders: the photo is monochrome when its
    -- Look says so; a plain write of ConvertToGrayscale flips the flag alone. The
    -- Quick Develop treatment switch is unreliable in Lightroom and must not be used.
    function p:quickDevelopSetTreatment()error('product must not call quickDevelopSetTreatment')end
    function p:applyDevelopSettings(s,history,flatten)assert(currentWrite,'SDK write without gate');plainSettings(s);if self.failApply then error('simulated SDK write failure')end;for k,v in pairs(s)do self.settings[k]=copy(v)end
        self.history=self.history or {};self.history[#self.history+1]=history or false
        -- Model of flattened Auto: concrete values are computed immediately.
        if flatten and s.WhiteBalance=='Auto' then self.settings.WhiteBalance='Auto';self.settings.Temperature=4850;self.settings.Tint=7 end
        if flatten and s.AutoTone then self.settings.AutoTone=nil;self.settings.Exposure2012=.35;self.settings.Shadows2012=22 end
        if s.MaskGroupBasedCorrections then
            self.masks={};for _,g in ipairs(s.MaskGroupBasedCorrections) do self.masks[g.CorrectionID]={kind=g.CorrectionMasks[1].What,values={local_Exposure=g.LocalExposure2012 or 0}} end
        end
    end
    function p:applyDevelopPreset(preset,plugin)assert(currentWrite);self.lastPresetPlugin=plugin;for k,v in pairs(preset.settings)do self.settings[k]=copy(v)end end
    function p:createDevelopSnapshot(name,replace)assert(currentWrite);assert(replace==false);self.snapshots[#self.snapshots+1]={snapshotID='snap-'..uuid(),name=name,settings=copy(self.settings)}end
    function p:getDevelopSnapshots()assert(not currentWrite);local out={};for _,x in ipairs(self.snapshots)do out[#out+1]={snapshotID=x.snapshotID,name=x.name}end;return out end
    function p:applyDevelopSnapshot(id)assert(currentWrite);for _,x in ipairs(self.snapshots)do if x.snapshotID==id then self.settings=copy(x.settings);return end end;error('unknown snapshot')end
    function p:deleteDevelopSnapshot(id)assert(currentWrite);if self.ignoreDelete then return end;for i,x in ipairs(self.snapshots)do if x.snapshotID==id then table.remove(self.snapshots,i);return end end end
    function p:setRawMetadata(k,v)assert(currentWrite);self.raw[k]=v;self.formatted[k]=v end
    function p:addKeyword(k)ready(k);assert(currentWrite);for _,old in ipairs(self.raw.keywords)do if old==k then return end end;self.raw.keywords[#self.raw.keywords+1]=k end
    function p:removeKeyword(k)assert(currentWrite);for i=#self.raw.keywords,1,-1 do if self.raw.keywords[i]==k then table.remove(self.raw.keywords,i)end end end
    function p:requestJpegThumbnail(w,h,callback)callback('\255\216\255\192\0\11\8\0\100\0\200\1\1\17\0\255\217');return {}end
    return p
end
local function keyword(name,parent)
    local k={name=name,parent=parent,children={},attributes={keywordName=name,synonyms={},includeOnExport=true}}
    function k:getName()ready(self);return self.name end
    function k:getParent()ready(self);return self.parent end
    function k:getChildren()ready(self);return self.children end
    function k:getAttributes()ready(self);return self.attributes end
    function k:setAttributes(a)assert(currentWrite);afterCommit[#afterCommit+1]=function()self.name=a.keywordName or self.name;self.attributes.keywordName=self.name end;return true end
    return k
end
local function collection(name,kind,parent)
    local o={name=name,kind=kind,parent=parent,collections={},sets={},photos={}}
    function o:getName()ready(self);return self.name end
    function o:isSmartCollection()ready(self);return self.kind=='smart' end
    function o:getChildCollections()ready(self);return self.collections end
    function o:getChildCollectionSets()ready(self);return self.sets end
    function o:getPhotos()ready(self);return self.photos end
    function o:addPhotos(photos)assert(currentWrite);ready(self);for _,p in ipairs(photos)do local seen=false;for _,old in ipairs(self.photos)do if old==p then seen=true end end;if not seen then self.photos[#self.photos+1]=p end end end
    function o:removePhotos(photos)assert(currentWrite);for i=#self.photos,1,-1 do for _,p in ipairs(photos)do if self.photos[i]==p then table.remove(self.photos,i);break end end end end
    function o:delete()assert(currentWrite);local owner=self.parent or active;local entries=self.kind=='set' and owner.sets or owner.collections;for i,x in ipairs(entries)do if x==self then table.remove(entries,i);break end end end
    return o
end
local function preset(name,scope,settings,path)
    local p={name=name,uuid=uuid(),scope=scope,settings=settings or {},path=path}
    function p:getName()return self.name end
    function p:getUuid()return self.uuid end
    function p:getSetting()return self.settings end
    function p:getFile()return self.path end
    return p
end
local function reset()
    -- Existing recovery tests opt in; default-off behavior is covered separately.
    editPrefs={automaticSnapshots=true}
    require('Develop').forgetPresets()
    moduleName='library';selectedMask=nil;selectedSpot=nil;controllerHook=nil;createEmpty=false;eyeTool=nil
    afterCommit={};currentWrite=nil;WIN_ENV=false
    local c=collection('catalog','set');c.path=temp..'/catalog-'..uuid()..'.lrcat';c.props={};c.photosById={};c.keywords={};c.queries=0
    function c:getPath()return self.path end
    function c:getPropertyForPlugin(_,k)return self.props[k]end
    function c:setPropertyForPlugin(_,k,v)assert(currentWrite);self.props[k]=v end
    function c:withWriteAccessDo(_,fn)
        assert(not currentWrite,'Nested write gate');currentWrite=self
        local ok,e=pcall(fn);currentWrite=nil
        local commits=afterCommit;afterCommit={};for _,commit in ipairs(commits)do commit()end
        assert(ok,e);return 'executed'
    end
    -- Like Lightroom, an ID that is not a photo still returns an object; it has no path or file name.
    function c:getPhotoByLocalId(id)
        assert(not self.inRead,'Lookup nested in read gate');if self.photosById[id] then return self.photosById[id] end
        self.ghosts=self.ghosts or {};local g=self.ghosts[id]
        if not g then g=photo(id,nil);g.formatted={};g.raw={rating=0,pickStatus=0};self.ghosts[id]=g end
        return g
    end
    function c:getAllPhotos()self.queries=self.queries+1;local out={};for _,p in pairs(self.photosById)do out[#out+1]=p end;return out end
    function c:findPhotos(a)self.lastSearch=a;return self:getAllPhotos()end
    function c:getTargetPhotos()assert(not self.inRead);return self.selected end
    function c:getTargetPhoto()return self.target end
    function c:setSelectedPhotos(p,others)self.target=p;self.selected={p} end
    function c:getFolderByPath(path)return {path=path}end
    function c:setActiveSources(sources)self.sources=sources end
    function c:batchGetRawMetadata(photos,keys)local out={};for _,p in ipairs(photos)do out[p]={};for _,k in ipairs(keys)do out[p][k]=p:getRawMetadata(k)end end;return out end
    function c:batchGetFormattedMetadata(photos,keys)local out={};for _,p in ipairs(photos)do out[p]={};for _,k in ipairs(keys)do out[p][k]=p:getFormattedMetadata(k)end end;return out end
    function c:getKeywords()return self.keywords end
    function c:createKeyword(name,synonyms,export,parent)
        assert(currentWrite);local k=newObject(keyword(name,parent));k.attributes.synonyms=synonyms;k.attributes.includeOnExport=export
        local list=parent and parent.children or self.keywords;list[#list+1]=k;return k
    end
    function c:createCollectionSet(name,parent)
        assert(currentWrite);local o=newObject(collection(name,'set',parent));local list=(parent or self).sets;list[#list+1]=o;return o
    end
    function c:createCollection(name,parent)
        assert(currentWrite);local o=newObject(collection(name,'collection',parent));local list=(parent or self).collections;list[#list+1]=o;return o
    end
    function c:findPhotoByPath(path)for _,p in pairs(self.photosById)do if p.raw.path==path then return p end end end
    function c:addPhoto(path)assert(currentWrite);local id=100+#self.selected;while self.photosById[id]do id=id+1 end;local p=photo(id,path);self.photosById[id]=p;return p end
    for i=1,3 do c.photosById[i]=photo(i,temp..'/raw-'..i..'.dng')end
    c.photosById[2].raw.isVirtualCopy=true;c.photosById[2].raw.path=c.photosById[1].raw.path
    c.photosById[1].raw.virtualCopies={c.photosById[2]};c.photosById[2].raw.masterPhoto=c.photosById[1]
    c.selected={c.photosById[1],c.photosById[2]};c.target=c.photosById[1];active=c
    write(temp..'/preset.xmp','<preset/>')
    presets={preset('Natural','lightroom',{Exposure2012=.5},temp..'/preset.xmp')};pluginPresets={}
    return c
end
App.activeCatalog=function()return active end
App.versionTable=function()return {major=14,minor=0}end
App.developPresetFolders=function()return {{getName=function()return 'User presets'end,getDevelopPresets=function()return presets end}}end
App.getDevelopPresetsForPlugin=function()return pluginPresets end
App.addDevelopPresetForPlugin=function(_,name,settings)plainSettings(settings);local p=preset(name,'plugin',copy(settings));pluginPresets[#pluginPresets+1]=p;return p end
local lastExport,exportBehavior
local function exporter(opts)
    lastExport=opts.exportSettings
    local p=opts.photosToExport[1];local file=lastExport.LR_export_destinationPathPrefix..'/rendered.jpg'
    local rendition={wasSkipped=false}
    function rendition:waitForRender()
        if type(exportBehavior)=='function' then exportBehavior(p) end
        if exportBehavior=='skip' then self.wasSkipped=true;return true,file end
        if exportBehavior=='error' then return false,'render failed' end
        if exportBehavior=='missing' then return true,file..'.missing' end
        write(file,lastExport.LR_embeddedMetadataOption=='copyrightOnly' and '\255\216\255\192\0\11\8\0\100\0\200\1\1\17\0\255\217' or 'test rendered bytes')
        if exportBehavior=='changed' then p.settings.Exposure2012=2 end
        return true,file
    end
    return {countRenditions=function()return exportBehavior=='omitted' and 0 or 1 end,
        renditions=function()local used=exportBehavior=='omitted';return function()if not used then used=true;return 1,rendition end end end}
end
local controller={}
local function localState()
    assert(moduleName=='develop' and not currentWrite,'Controller must run in Develop outside catalog write access')
    local p=active.target;p.masks=p.masks or {};p.spots=p.spots or {};return p
end
function controller.goToMasking()localState()end
function controller.stopTracking(isLocal)
    -- stopTracking(false) commits global controller edits (upstream Lens Blur use).
    local p=localState();if not isLocal and p.blur then p.settings.LensBlur=p.blurSaved and copy(p.blurSaved) or p.settings.LensBlur end
end
function controller.selectTool(tool)assert(tool=='loupe');localState()end
function controller.getAllMasks()
    local result={};for id,m in pairs(localState().masks)do result[#result+1]={ID=id,Name='Test mask',Hidden=false,Tools={{ID='tool-'..id,Type='aiSelection',Subtype=m.kind,Inverted=m.inverted or false}}} end;return result
end
function controller.getSelectedMask()return selectedMask end
function controller.selectMask(id)assert(localState().masks[id]);selectedMask=id end
-- Lens Blur model (upstream HandlerLensBlur.lua): controller parameters map to
-- keys of getDevelopSettings().LensBlur once stopTracking(false) commits them.
local BLUR_STORED={LensBlurActive='Active',LensBlurAmount='BlurAmount',LensBlurCatEye='CatEyeAmount',LensBlurHighlightsBoost='HighlightsBoost',LensBlurFocalRange='FocalRange'}
local function blur()local p=localState();p.blur=p.blur or {LensBlurActive=false,LensBlurAmount=50,LensBlurCatEye=0,LensBlurHighlightsBoost=0,LensBlurFocalRange='-80 0 20 100',bokeh='Circle'};return p.blur,p end
function controller.getProcessVersion()return localState().processVersion or 'Version 6' end
function controller.getSelectedLensBlurBokeh()return blur().bokeh end
function controller.setLensBlurBokeh(b)local s,p=blur();if p.blurIgnores then return end;s.bokeh=b end
function controller.getValue(key)
    if BLUR_STORED[key] then return blur()[key] end
    return localState().masks[selectedMask].values[key] or 0
end
function controller.getRange(key)if key=='local_Exposure' then return -4,4 end;if BLUR_STORED[key] then return 0,100 end;return -100,100 end
function controller.setValue(key,value)
    if BLUR_STORED[key] then
        local s,p=blur();if p.blurIgnores then return end;s[key]=value
        p.blurSaved=p.blurSaved or {};p.blurSaved[BLUR_STORED[key]]=value;return
    end
    localState().masks[selectedMask].values[key]=value
    if controllerHook then controllerHook()end
end
function controller.createNewMask(kind,subtype)
    -- Documented aiSelection subtypes (SDK 11, people since SDK 12).
    local valid={subject=1,sky=1,background=1,people=1}
    assert(kind=='aiSelection' and valid[subtype],'undocumented mask type');if createEmpty then return end
    local p=localState();selectedMask=uuid();p.masks[selectedMask]={kind=subtype,values={}}
end
-- AI Denoise model (upstream HandlerDevelop.lua applyDenoise): the Enhance panel
-- state and an Enhance filter in FilterList whose CompressedSettings change.
function controller.getEnhancePanelState()local p=localState();return copy(p.enhance or {denoiseEnabled=true,denoiseState=false,denoiseAmount=50})end
local function enhance(amount)
    local p=localState();if p.enhanceIgnores then return end
    p.enhance={denoiseEnabled=true,denoiseState=true,denoiseAmount=amount}
    p.settings.FilterList={Filters={{Name='Enhance',CompressedSettings='denoise-'..amount}}}
end
function controller.setEnhance(kind,on,amount)assert(kind=='denoise' and on==true);enhance(amount)end
function controller.changeDenoiseAmount(amount)assert(localState().enhance.denoiseState);enhance(amount)end
function controller.deleteMask(id)localState().masks[id]=nil;selectedMask=nil end
function controller.invertMask(id)local m=localState().masks[id];m.inverted=not m.inverted;return true end
function controller.goToRemove()localState()end
function controller.goToEyeCorrection(kind)localState();eyeTool=kind end
function controller.getAllSpots()return localState().spots end
function controller.setSelectedSpotIndex(i)assert(localState().spots[i]);selectedSpot=i;return true end
function controller.getSelectedSpotIndex()return selectedSpot end
function controller.getSelectedSpotParams()return copy(localState().spots[selectedSpot])end
function controller.getSelectedSpotType()return localState().spots[selectedSpot].kind or 'heal',false end
function controller.setSelectedSpotType(kind)localState().spots[selectedSpot].kind=kind end
function controller.moveSelectedSpot(horizontal,vertical,x,y,source)
    local spot=localState().spots[selectedSpot];local xKey,yKey=source and 'sourceX' or 'centerX',source and 'sourceY' or 'centerY'
    spot[xKey]=spot[xKey]+(horizontal=='left' and -x or x);spot[yKey]=spot[yKey]+(vertical=='up' and -y or y)
end
function controller.deleteSelectedSpot()table.remove(localState().spots,selectedSpot);selectedSpot=nil end
-- Stand-in for LrMD5.digest: deterministic 32 lowercase hex characters.
local function md5(text)
    local a,b=5381,52711
    for i=1,#text do local byte=text:byte(i);a=(a*33+byte)%4294967296;b=(b*31+byte*7)%4294967296 end
    return string.format('%08x%08x%08x%08x',a,b,(a+b)%4294967296,(a*3+b)%4294967296)
end
-- Like LrTasks.pcall, this may be yielded across; plain pcall cannot in Lua 5.1.
local function taskPcall(fn,...)
    local running,isMain=coroutine.running()
    if not running or isMain then return pcall(fn,...) end -- the test's main thread never yields
    local co=coroutine.create(fn)
    local function step(ok,...)
        if not ok then return false,... end
        if coroutine.status(co)=='dead' then return true,... end
        return step(coroutine.resume(co,coroutine.yield(...)))
    end
    return step(coroutine.resume(co,...))
end
local imports={LrPrefs={prefsForPlugin=function()return editPrefs end},LrDate={currentTime=function()return os.time()end},LrApplication=App,LrApplicationView={getCurrentModuleName=function()return moduleName end,switchToModule=function(name)moduleName=name end},LrDevelopController=controller,LrUUID={generateUUID=uuid},LrMD5={digest=md5},LrFileUtils=File,LrPathUtils=Path,LrTasks={pcall=taskPcall,sleep=function()end,startAsyncTask=function(fn)fn()end},LrStringUtils={lower=string.lower,encodeBase64=function(s)return 'test-base64' end},LrExportSession=exporter}
_G.import=function(name)return assert(imports[name],'Unmocked SDK import '..name)end
_G._PLUGIN={path=root..'/plugin/LightroomMCP.lrplugin'}
local C=require 'Catalog'
local X=require 'Dispatch'
local V=require 'Validate'
local B=require 'Bridge'
local function args(extra)local a=extra or {};a.catalog_id=C.identity(active);return a end
local function ref(id)return C.ref(active,active.photosById[id or 1])end
local passed=0
local function test(name,fn)
    reset();exportBehavior=nil
    local ok,e=pcall(fn)
    if not ok then io.stderr:write('FAIL '..name..'\n'..tostring(e)..'\n');os.exit(1)end
    passed=passed+1;print('PASS '..name)
end
local function rejects(fn,code)local ok,e=pcall(fn);assert(not ok,'Expected rejection');if code then assert(tostring(e):find(code,1,true),tostring(e))end end
local function call(name,a)return X.run(name,args(a))end
-- Per-photo row of a grouped result (writes and default reads).
local function outcome(r,photoRef)
    for _,g in ipairs(r.results or {}) do for _,x in ipairs(g.photos) do
        if x==photoRef then local row=U.clone(g);row.photos=nil;row.photo_ref=x;return row end
    end end
end
-- The other accepted spelling of a reference.
local function scoped(id)return C.identity(active)..':'..tostring(id or 1)end

-- Result-size budget: what the assistant must read back after common calls.
-- A realistic Lightroom Classic state has ~180 keys, half of the bytes in one
-- profile look table, lens profile strings, RGB curves and a mask group.
local function realisticSettings(id)
    local schema=J.decode(read(root..'/plugin/LightroomMCP.lrplugin/develop.json')).properties
    local defaults={Sharpness=40,SharpenRadius=1,SharpenDetail=25,ColorNoiseReduction=25,ColorNoiseReductionDetail=50,ColorNoiseReductionSmoothness=50,
        LuminanceNoiseReductionDetail=50,ParametricShadowSplit=25,ParametricMidtoneSplit=50,ParametricHighlightSplit=75,GrainSize=25,GrainFrequency=50,
        PostCropVignetteMidpoint=50,PostCropVignetteFeather=50,PostCropVignetteStyle=1,VignetteMidpoint=50,ColorGradeBlending=50,DefringePurpleHueLo=30,
        DefringePurpleHueHi=70,DefringeGreenHueLo=40,DefringeGreenHueHi=60,PerspectiveScale=100,CropRight=1,CropBottom=1,LensProfileDistortionScale=100,
        LensProfileVignettingScale=100,Temperature=5450,Tint=6,WhiteBalance='As Shot',ToneCurveName2012='Linear',ConvertToGrayscale=false,LensProfileEnable=1}
    local s={}
    for k,sch in pairs(schema) do
        if defaults[k]~=nil then s[k]=defaults[k]
        elseif k:match('^ToneCurvePV2012') then s[k]=J.array({0,0,255,255})
        elseif sch.type=='boolean' then s[k]=false elseif sch.type=='string' then s[k]='' else s[k]=0 end
    end
    s.ToneCurvePV2012Red=J.array({0,0,60,52,128,128,200,206,255,255});s.ToneCurvePV2012Green=J.array({0,0,64,60,128,128,255,255});s.ToneCurvePV2012Blue=J.array({0,8,128,130,255,250})
    for _,k in ipairs({'Calibration','ColorAdjustments','Detail','Effects','GrayscaleMix','LensCorrections','Retouch','SplitToning','ToneCurve','Transform','RedEye',
        'MaskGroupBasedCorrections','CircularGradientBasedCorrections','GradientBasedCorrections','PaintBasedCorrections','LensBlur','PointColors','ColorGrading'}) do s['Enable'..k]=true end
    local hex=string.rep('0123456789ABCDEF',120)
    s.Look={Name='Adobe Color',Amount=1,UUID='B952C231111CD8E0ECCF14B86BAA7077',Group='Profiles',SupportsAmount=false,SupportsMonochrome=false,SupportsOutputReferred=false,
        Copyright='Copyright 2018 Adobe Systems, Inc.',Parameters={Version='15.4',ProcessVersion='11.0',ConvertToGrayscale=false,CameraProfile='Adobe Standard',
        LookTable='E1095149FDB39D7A057BAB208837E2E1',ToneCurvePV2012=J.array({0,0,22,16,40,35,127,127,224,230,240,246,255,255}),
        RGBTable={Version=1,Dimensions=32,Gamma=2.2,Encoding='sRGB',Data=hex,Amount=1}}}
    s.ProcessVersion='15.4';s.Version='16.0';s.CameraProfile='Adobe Color';s.CameraProfileDigest='D6AF5AEA62557FCE88BC099788BBD3CC';s.HasSettings=true;s.AlreadyApplied=false
    s.LensProfileName='Adobe (Sony FE 24-70mm F2.8 GM II)';s.LensProfileFilename='SONY (Sony FE 24-70mm F2.8 GM II) - RAW.lcp';s.LensProfileDigest='A4CBBB4C3B0F6E4FA3B4C1E3B3E3B6C9'
    s.LensProfileSetup='LensDefaults';s.LensProfileIsEmbedded=false;s.AutoGrayscaleMix=true;s.CurveRefineSaturation=100;s.GrainSeed=1234567;s.OverrideLookVignette=false
    s.CropConstrainToWarp=0;s.ToneMapStrength=0;s.UprightVersion=151388160;s.UprightCenterMode=0;s.UprightFocalMode=0;s.UprightTransformCount=6;s.UprightPreview=false
    s.UprightCenterNormX=.5;s.UprightCenterNormY=.5;s.UprightFocalLength35mm=35;s.UprightDependentDigest='00000000000000000000000000000000';s.UprightFourSegmentsCount=0
    s.LensProfileChromaticAberrationScale=100;s.LensManualDistortionAmount=0;s.DefringeAmount=0;s.ColorGradeShadowHue=0;s.ColorGradeShadowSat=0;s.ColorGradeHighlightHue=0
    s.ColorGradeHighlightSat=0;s.SaturationAdjustmentRedCompat=0;s.GrainAmountCompat=0;s.RedEyeInfo=J.array();s.RetouchInfo=J.array();s.RetouchAreas=J.array()
    s.MaskGroupBasedCorrections=J.array({{What='Correction',CorrectionAmount=1,CorrectionActive=true,CorrectionName='Sky',CorrectionID='A1B2C3D4E5F60718293A4B5C6D7E8F90',
        LocalExposure2012=-.35,LocalContrast2012=0,LocalHighlights2012=-20,LocalShadows2012=0,LocalClarity2012=0,LocalDehaze=.1,LocalSaturation=0,LocalTemperature=-4,LocalTint=0,
        CorrectionMasks=J.array({{What='Mask/Image',MaskActive=true,MaskName='Sky 1',MaskBlendMode=0,MaskInverted=false,MaskValue=1,MaskSubType=2,MaskVersion=1,
            MaskSyncID='0F1E2D3C4B5A69788796A5B4C3D2E1F0',MaskDigest='FEDCBA9876543210FEDCBA9876543210',ReferencePoint='0.500000 0.300000'}})}})
    -- As-shot white balance and the light edit differ per photo.
    s.Temperature=5200+(id*37)%600;s.Tint=(id*7)%13-6;s.Exposure2012=.25+(id%9)*.05;s.Shadows2012=10+id%15;s.Vibrance=8
    local n=0;for _ in pairs(s) do n=n+1 end
    return s,n
end
local function realisticCatalog(count)
    active.path='/Users/photographer/Pictures/Lightroom/Lightroom Catalog-v13-3.lrcat'
    for i=1,count do
        local p=photo(i,'/Users/photographer/Pictures/2024/2024-06-12 Garden wedding/_DSC'..(4000+i)..'.ARW')
        p.formatted.fileName='_DSC'..(4000+i)..'.ARW';p.formatted.dimensions='7008 x 4672';p.raw.fileFormat='RAW'
        p.settings=realisticSettings(i);active.photosById[i]=p
    end
    active.selected={active.photosById[1]};active.target=active.photosById[1]
end
test('common results stay within their size budgets',function()
    realisticCatalog(80);editPrefs={}
    local settings,keys=realisticSettings(1)
    local look=#J.encode(settings.Look);assert(keys>=175 and keys<=190 and look>=2400 and look<=2700,keys..' keys, look '..look)
    local refs=J.array();for i=1,80 do refs[i]=ref(i) end
    local edits=J.array();for i=1,37 do edits[i]={photo_ref=refs[i],settings={Exposure2012=.62,Contrast2012=12,Highlights2012=-30}} end
    local sizes={}
    local written=call('set_develop_settings',{edits=edits})
    assert(#written.results==1 and #written.results[1].photos==37 and written.results[1].changed.Highlights2012==-30 and written.input_results==nil)
    sizes.set37=#J.encode(written)
    local one=call('get_develop_settings',{photo_id=refs[60]})
    assert(one.edited and one.masks==1 and one.curve and one.profile=='Adobe Color' and one.settings.Exposure2012 and one.settings.Sharpness==nil and one.settings.Look==nil)
    sizes.read1=#J.encode(one)
    local all=call('get_develop_settings',{photo_ids=refs})
    assert(all.common.settings.ToneCurvePV2012Red and #all.results==80 and math.abs(outcome(all,refs[42]).settings.Exposure2012-.55)<1e-9)
    sizes.read80=#J.encode(all)
    sizes.search50=#J.encode(call('search_photos',{scope='catalog',limit=50}))
    -- One group item: the representative's settings for 37 photos, a third of them with an exposure offset.
    local group,offsets=J.array(),{};for i=1,37 do group[i]=refs[40+i];if i%3==0 then offsets[refs[40+i]]=(i%5-2)/10 end end
    local transfer=call('set_develop_settings',{edits=J.array({{photo_ids=group,settings={Exposure2012=.62,Contrast2012=12,Highlights2012=-30},exposure_offsets=offsets}})})
    assert(transfer.updated==37 and transfer.state=='completed' and transfer.input_results==nil)
    sizes.group37=#J.encode(transfer)
    print(string.format('result bytes: set_develop_settings x37 %d, group x37 with offsets %d; get_develop_settings x1 %d, x80 %d; search_photos x50 %d',sizes.set37,sizes.group37,sizes.read1,sizes.read80,sizes.search50))
    assert(sizes.set37<1536 and sizes.group37<2048 and sizes.read1<600 and sizes.read80<25*1024 and sizes.search50<2560)
end)

test('mask creation inspection edits inversion and deletion preserve other photos',function()
    local created=call('create_mask',{photo_id=ref(3),mask_type='subject'})
    assert(created.mask_id and created.snapshot_name and active.target==active.photosById[3] and #active.selected==1)
    local rows=call('list_masks',{photo_id=ref(3)}).masks;assert(#rows==1 and rows[1].id==created.mask_id)
    local input={photo_id=ref(3),mask_id=created.mask_id}
    local current=call('get_mask_settings',input);assert(current.ranges.local_Exposure.maximum==4)
    local edited=call('set_mask_settings',{photo_id=ref(3),mask_id=created.mask_id,settings={local_Exposure=.5,local_Contrast=12},expected_settings={local_Exposure=0}})
    assert(edited.settings.local_Exposure==.5 and edited.settings.local_Contrast==12 and edited.snapshot_name)
    assert(call('invert_mask',input).inverted)
    assert(call('delete_mask',input).deleted and #(call('list_masks',{photo_id=ref(3)}).masks or {})==0)
    assert(#active.photosById[1].snapshots==0 and active.photosById[1].masks==nil and active.photosById[3].settings.Exposure2012==0)
end)
local function radialGeometry()
    return {type='radial',center_x=.4,center_y=.6,width=.3,height=.5,angle=35,feather=60}
end
local function geometryNear(a,b)
    assert(a.type==b.type);for k,v in pairs(b) do if type(v)=='number' then assert(math.abs(a[k]-v)<1e-5,k) end end
end
test('radial geometry creates and moves masks preserving existing groups and adjustments',function()
    local a=radialGeometry();local first=call('create_mask',{photo_id=ref(),mask_type='radial',geometry=a})
    assert(first.snapshot_name);geometryNear(first.geometry,a)
    local p=active.photosById[1];local old=copy(p.settings.MaskGroupBasedCorrections[1])
    local b=radialGeometry();b.center_x=.8;b.feather=0;b.angle=-70
    local second=call('create_mask',{photo_id=ref(),mask_type='radial',geometry=b})
    assert(second.mask_id~=first.mask_id and U.equal(old,p.settings.MaskGroupBasedCorrections[1]))
    p.settings.MaskGroupBasedCorrections[2].LocalExposure2012=1.25
    local oldSync=p.settings.MaskGroupBasedCorrections[2].CorrectionMasks[1].MaskSyncID
    b.center_x=.2;b.width=.7;b.angle=80;b.feather=100
    local moved=call('set_mask_geometry',{photo_id=ref(),mask_id=second.mask_id,geometry=b,expected_geometry=second.geometry})
    geometryNear(moved.geometry,b)
    assert(oldSync~=p.settings.MaskGroupBasedCorrections[2].CorrectionMasks[1].MaskSyncID)
    assert(U.equal(old,p.settings.MaskGroupBasedCorrections[1]) and p.settings.MaskGroupBasedCorrections[2].LocalExposure2012==1.25)
    assert(p.settings.Exposure2012==0 and #active.photosById[3].snapshots==0)
end)
test('linear feather and angles account for nonsquare pixels in normalized coordinates',function()
    for _,angle in ipairs({-180,-90,0,35,90,180}) do
        local g={type='linear',center_x=.5,center_y=.4,angle=angle,feather=.3}
        local r=call('create_mask',{photo_id=ref(),mask_type='linear',geometry=g,space='native'})
        assert(math.abs((r.geometry.angle-angle+180)%360-180)<1e-5)
        assert(math.abs(r.geometry.feather-.3)<1e-5)
        local stored=active.photosById[1].settings.MaskGroupBasedCorrections[#active.photosById[1].settings.MaskGroupBasedCorrections].CorrectionMasks[1]
        if angle==0 then assert(math.abs(stored.ZeroX-stored.FullX-.225)<1e-5 and stored.ZeroY==stored.FullY) end
    end
end)
test('geometry rejects stale state type mismatches and composite masks before snapshot',function()
    local g=radialGeometry();local r=call('create_mask',{photo_id=ref(),mask_type='radial',geometry=g})
    local p=active.photosById[1];local n=#p.snapshots
    local stale=copy(g);stale.center_x=.7
    rejects(function()call('set_mask_geometry',{photo_id=ref(),mask_id=r.mask_id,geometry=g,expected_geometry=stale})end,'STALE_EDIT')
    rejects(function()call('create_mask',{photo_id=ref(),mask_type='linear',geometry=g})end,'INVALID_ARGUMENT')
    p.settings.MaskGroupBasedCorrections[1].CorrectionMasks[2]=copy(p.settings.MaskGroupBasedCorrections[1].CorrectionMasks[1])
    rejects(function()call('set_mask_geometry',{photo_id=ref(),mask_id=r.mask_id,geometry=g,expected_geometry=g})end,'UNSUPPORTED_MASK_GEOMETRY')
    assert(#p.snapshots==n)
end)
test('geometric mask failures and changed IDs are not reported successful',function()
    local p=active.photosById[1];p.failApply=true
    rejects(function()call('create_mask',{photo_id=ref(),mask_type='radial',geometry=radialGeometry()})end,'simulated SDK write failure')
    assert(p.settings.MaskGroupBasedCorrections==nil)
    p.failApply=false
    local r=call('create_mask',{photo_id=ref(),mask_type='radial',geometry=radialGeometry()})
    local original=p.createDevelopSnapshot
    function p:createDevelopSnapshot(name,replace)original(self,name,replace);self.settings.MaskGroupBasedCorrections[1].CorrectionID='changed' end
    rejects(function()call('create_mask',{photo_id=ref(),mask_type='radial',geometry=radialGeometry()})end,'STALE_EDIT')
    assert(#p.settings.MaskGroupBasedCorrections==1)
end)
test('geometry commits active local tracking before reading and replacing mask state',function()
    local first=call('create_mask',{photo_id=ref(),mask_type='radial',geometry=radialGeometry()})
    local p=active.photosById[1];local stop=controller.stopTracking;local close=controller.selectTool;local read=p.getDevelopSettings;local pending=true;local editorOpen=true
    controller.stopTracking=function(isLocal)
        stop(isLocal);p.settings.MaskGroupBasedCorrections[1].LocalExposure2012=.1625;pending=false
    end
    controller.selectTool=function(tool)close(tool);editorOpen=false end
    p.getDevelopSettings=function(self)assert(not pending and not editorOpen,'Uncommitted local slider/editor state');return read(self)end
    local second=call('create_mask',{photo_id=ref(),mask_type='linear',geometry={type='linear',center_x=.5,center_y=.2,angle=90,feather=.3}})
    controller.stopTracking=stop;controller.selectTool=close;p.getDevelopSettings=read
    assert(second.mask_id~=first.mask_id and p.settings.MaskGroupBasedCorrections[1].LocalExposure2012==.1625)
end)
test('local mask settings commit before the next catalog read or export',function()
    local r=call('create_mask',{photo_id=ref(),mask_type='radial',geometry=radialGeometry()})
    local p=active.photosById[1];local close=controller.selectTool
    controller.selectTool=function(tool)
        close(tool);p.settings.MaskGroupBasedCorrections[1].LocalExposure2012=p.masks[r.mask_id].values.local_Exposure/4
    end
    call('set_mask_settings',{photo_id=ref(),mask_id=r.mask_id,settings={local_Exposure=.65},expected_settings={local_Exposure=0}})
    controller.selectTool=close
    assert(p:getDevelopSettings().MaskGroupBasedCorrections[1].LocalExposure2012==.1625)
end)
test('geometry waits for a delayed local adjustment before preserving the mask list',function()
    local first=call('create_mask',{photo_id=ref(),mask_type='radial',geometry=radialGeometry()})
    local p=active.photosById[1];local base=p.getDevelopSettings;local apply=p.applyDevelopSettings;local count=0
    p.getDevelopSettings=function(self)
        count=count+1
        if count==2 then p.settings.MaskGroupBasedCorrections[1].LocalExposure2012=.1625 end
        return base(self)
    end
    p.applyDevelopSettings=function(self,settings)
        -- Changed sample, two quiet samples, then the final pre-write read.
        assert(count>=5,'Geometry write preceded stable mask state')
        return apply(self,settings)
    end
    local second=call('create_mask',{photo_id=ref(),mask_type='linear',geometry={type='linear',center_x=.5,center_y=.2,angle=90,feather=.3}})
    p.getDevelopSettings=base;p.applyDevelopSettings=apply
    assert(second.mask_id~=first.mask_id and p.settings.MaskGroupBasedCorrections[1].LocalExposure2012==.1625)
end)
test('geometric creation waits for controller publication and reports missing publication',function()
    local base=controller.getAllMasks;local count=0
    controller.getAllMasks=function()
        local rows=base()
        if #rows>0 then count=count+1;if count<3 then return {} end end
        return rows
    end
    local r=call('create_mask',{photo_id=ref(),mask_type='radial',geometry=radialGeometry()})
    controller.getAllMasks=base;assert(r.mask_id and count>=3)
    controller.getAllMasks=function()return {} end
    rejects(function()call('create_mask',{photo_id=ref(3),mask_type='radial',geometry=radialGeometry()})end,'MASK_GEOMETRY_UNCONFIRMED')
    controller.getAllMasks=base
end)
test('geometry writes serialize with other Develop UI operations',function()
    local _,a=X.prepare('create_mask',args({photo_id=ref(),mask_type='radial',geometry=radialGeometry()}))
    local _,b=X.prepare('set_mask_geometry',args({photo_id=ref(3),mask_id='m',geometry=radialGeometry(),expected_geometry=radialGeometry()}))
    assert(a.ui and b.ui and require('OperationLocks').conflict(a,b))
end)
test('mask edits reject stale values invalid ranges and foreign IDs before snapshots',function()
    local id=call('create_mask',{photo_id=ref(),mask_type='sky',snapshot=false}).mask_id
    rejects(function()call('set_mask_settings',{photo_id=ref(),mask_id=id,settings={local_Exposure=5}})end,'INVALID_ARGUMENT')
    rejects(function()call('set_mask_settings',{photo_id=ref(),mask_id=id,settings={local_Exposure=1},expected_settings={local_Exposure=2}})end,'STALE_EDIT')
    rejects(function()call('delete_mask',{photo_id=ref(3),mask_id=id})end,'MASK_NOT_FOUND')
    assert(#active.photosById[1].snapshots==0 and #active.photosById[3].snapshots==0)
end)
test('mask edits stop when the user changes photo or mask during a yielding call',function()
    local id=call('create_mask',{photo_id=ref(),mask_type='background'}).mask_id
    controllerHook=function()active.target=active.photosById[3];active.selected={active.target}end
    rejects(function()call('set_mask_settings',{photo_id=ref(),mask_id=id,settings={local_Contrast=10,local_Exposure=1}})end,'DEVELOP_CONTEXT_CHANGED')
    assert(active.photosById[3].masks==nil)
    controllerHook=function()selectedMask='user-selected-another-mask'end
    rejects(function()call('set_mask_settings',{photo_id=ref(),mask_id=id,settings={local_Contrast=11,local_Exposure=1}})end,'MASK_SELECTION_CHANGED')
    assert(active.photosById[1].masks[id].values.local_Exposure==nil)
end)
test('AI creation with no result is bounded and never reports a completed mask',function()
    createEmpty=true
    rejects(function()call('create_mask',{photo_id=ref(),mask_type='subject'})end,'MASK_CREATION_UNCONFIRMED')
    assert(#(call('list_masks',{photo_id=ref()}).masks or {})==0 and #active.photosById[1].snapshots==1)
end)
test('unsupported controller APIs fail before changing selection',function()
    local old=controller.createNewMask;controller.createNewMask=nil
    local ok,e=pcall(call,'create_mask',{photo_id=ref(3),mask_type='sky'});controller.createNewMask=old
    assert(not ok and tostring(e):find('UNSUPPORTED_FEATURE',1,true) and active.target==active.photosById[1])
end)
test('red eye and cleanup opening honestly requires manual interaction',function()
    for _,kind in ipairs({'red_eye','pet_eye','heal','clone','heal_patchmatch'}) do
        local result=call('open_cleanup_tool',{photo_id=ref(3),tool=kind})
        assert(result.requires_user_interaction and not result.correction_applied)
        if kind=='red_eye' or kind=='pet_eye' then assert(eyeTool==kind)end
    end
    assert(#active.photosById[3].snapshots==0)
end)
test('cleanup inspect move type and deletion use snapshots and stale-index protection',function()
    local p=active.photosById[3];p.spots={{centerX=10,centerY=20,kind='heal'},{centerX=50,centerY=60,kind='clone'}}
    assert(#call('list_cleanup_spots',{photo_id=ref(3)}).spots==2)
    local before=call('get_cleanup_spot',{photo_id=ref(3),spot_index=1})
    local edited=call('edit_cleanup_spot',{photo_id=ref(3),spot_index=1,expected_spot=before.spot,horizontal=2,vertical=-3,spot_type='clone'})
    assert(edited.spot.centerX==12 and edited.spot.centerY==17 and edited.spot_type=='clone' and edited.snapshot_name)
    rejects(function()call('delete_cleanup_spot',{photo_id=ref(3),spot_index=1,expected_spot=before.spot})end,'STALE_SPOT')
    assert(#p.spots==2 and #p.snapshots==1)
    assert(call('delete_cleanup_spot',{photo_id=ref(3),spot_index=1,expected_spot=edited.spot}).deleted)
    assert(#p.spots==1 and p.spots[1].centerX==50 and #p.snapshots==2)
end)
test('Develop UI locks serialize clients while unrelated background reads continue',function()
    local locks=require 'OperationLocks'
    local _,mask=X.prepare('list_masks',args({photo_id=ref()}))
    local _,otherMask=X.prepare('list_masks',args({photo_id=ref(3)}))
    local _,cleanup=X.prepare('list_cleanup_spots',args({photo_id=ref(3)}))
    local _,otherRead=X.prepare('get_develop_settings',args({photo_id=ref(3)}))
    local _,sameRead=X.prepare('get_develop_settings',args({photo_id=ref()}))
    local _,health=X.prepare('lightroom_status',{})
    assert(locks.conflict(mask,otherMask) and locks.conflict(mask,cleanup) and locks.conflict(mask,sameRead))
    assert(not locks.conflict(mask,otherRead) and not locks.conflict(mask,health))
end)
test('cleanup waits for committed movement without replaying the edit',function()
    active.photosById[1].spots={{centerX=.2,centerY=.3,kind='clone'}}
    local before=call('get_cleanup_spot',{photo_id=ref(),spot_index=1})
    local oldMove,oldSleep=controller.moveSelectedSpot,imports.LrTasks.sleep
    local pending,calls=nil,0
    controller.moveSelectedSpot=function(...)local values={...};calls=calls+1;pending=function()oldMove((unpack or table.unpack)(values))end end
    imports.LrTasks.sleep=function()if pending then local fn=pending;pending=nil;fn()end end
    local ok,result=pcall(call,'edit_cleanup_spot',{photo_id=ref(),spot_index=1,expected_spot=before.spot,horizontal=1})
    controller.moveSelectedSpot=oldMove;imports.LrTasks.sleep=oldSleep
    assert(ok,tostring(result));assert(calls==1 and result.spot.centerX==1.2)
end)

test('JSON preserves false/null/empty arrays',function()
    local v=J.decode('{"x":false,"n":null,"a":[],"o":{}}');assert(v.x==false and v.n==J.null and J.isArray(v.a));assert(J.encode(v)=='{"a":[],"n":null,"o":{},"x":false}')
end)
test('JSON Unicode surrogate pairs',function()assert(J.decode('"\\ud83d\\udcf7"')=='📷');assert(J.decode('"Grüße"')=='Grüße')end)
test('nested settings equality stays linear and preserves comparison semantics',function()
    local left,right={},{}
    for _=1,18 do left={child=left,value=1};right={child=right,value=1} end
    local original,calls=U.equal,0
    U.equal=function(a,b)calls=calls+1;return original(a,b)end
    local ok,equal=pcall(U.equal,left,right);U.equal=original
    assert(ok and equal and calls<100,'Nested settings must not be compared repeatedly')
    right.extra=false;assert(not U.equal(left,right) and not U.equal(right,left));right.extra=nil
    left.MaskID='old';right.CorrectionID='new';assert(U.equal(left,right))
    right.value=1+1e-8;assert(U.equal(left,right));right.value=2;assert(not U.equal(left,right))
    assert(U.equal(J.null,J.null) and not U.equal(J.null,{}) and not U.equal({},J.null))
end)
test('native settings strip JSON tags recursively without mutating wire values',function()
    local wire=J.decode('{"ToneCurvePV2012":[0,18,255,248],"Look":{"Parameters":{"Curve":[1,2]}}}')
    local native=U.sdk(wire);plainSettings(native)
    assert(J.isArray(wire.ToneCurvePV2012) and J.isArray(wire.Look.Parameters.Curve))
    assert(native.ToneCurvePV2012[2]==18 and native.Look.Parameters.Curve[2]==2)
    native.ToneCurvePV2012[2]=19;assert(wire.ToneCurvePV2012[2]==18)
    rejects(function()U.sdk({invalid=J.null})end,'UNSUPPORTED_VALUE')
end)
test('plugin starts automatically from all Lightroom modules',function()
    local info=assert(loadfile(root..'/plugin/LightroomMCP.lrplugin/Info.lua'))()
    assert(info.LrForceInitPlugin and info.LrInitPlugin=='Init.lua')
    assert(#info.LrExportMenuItems>0 and #info.LrLibraryMenuItems>0)
end)
for _,bad in ipairs({'{"x":1,"x":2}','[1,]','{"x":true,}','01','-.1','1e','1e999','"\\ud800"','"\\udc00"','"a\nb"','true false'})do
    test('reject malformed JSON '..J.encode(bad),function()rejects(function()J.decode(bad)end)end)
end
test('reject cyclic and nonfinite output',function()local t={};t.x=t;rejects(function()J.encode(t)end);rejects(function()J.encode(math.huge)end)end)
test('all Lightroom tool contracts have real handlers',function()
    local contracts=J.decode(read(root..'/plugin/LightroomMCP.lrplugin/tools.json'));local seen={};for _,name in ipairs(X.names())do seen[name]=true end
    for _,t in ipairs(contracts)do if t.backend=='lightroom'then assert(seen[t.name],t.name)end end
end)
test('unknown/test-only tools rejected',function()rejects(function()call('set_selection',{})end,'UNKNOWN_TOOL');rejects(function()call('approve',{})end,'UNKNOWN_TOOL')end)
test('catalog identity stable and scoped',function()local one=C.identity(active);assert(one==C.identity(active));active.path=active.path..'.moved';assert(one~=C.identity(active))end)
test('batch resolver caches numeric aliases and missing lookups per request',function()
    local lookups=0;local original=active.getPhotoByLocalId
    function active:getPhotoByLocalId(id)lookups=lookups+1;return original(self,id)end
    local result=C.resolveMany(active,{'1',scoped(1),'999','999'},{allow_partial=true})
    assert(lookups==2 and #result.photos==1 and #result.items==4)
    assert(result.items[2].duplicate and result.items[3].status=='not_found')
    C.many(active,{'1'});assert(lookups==3,'Cache must end with request')
end)
test('scheduler canonicalizes aliases without violating unique input schema',function()
    local prepared=X.prepare('set_rating',args({photo_ids=J.array({'1',scoped(1)}),rating=3}))
    assert(#prepared.photo_ids==1)
    local result=X.run('set_rating',prepared);assert(result.updated==1)
end)
test('bulk metadata isolates unsupported keys and photos and preserves false and zero',function()
    local first,second=active.photosById[1],active.photosById[2]
    local original=first.getFormattedMetadata
    function first:getFormattedMetadata(key)if key=='subjectDistance' then error('Unsupported')end;return original(self,key)end
    second.formatted.subjectDistance='2 m'
    first.raw.flash=false;first.raw.rating=0
    local rows=require('Metadata').readMany(active,{first,second},{include_develop=false})
    assert(rows[1].exif.subjectDistance==J.null and rows[2].exif.subjectDistance=='2 m')
    assert(rows[1].exif_raw.flash==false and rows[1].metadata.rating==0)
    assert(table.concat(rows[1].unsupported_fields,','):find('exif.subjectDistance',1,true))
    assert(not table.concat(rows[2].unsupported_fields,','):find('exif.subjectDistance',1,true))
end)
test('lightweight metadata never reads Develop and bounds SDK batch size',function()
    local photos={};for id=10,210 do local p=photo(id);active.photosById[id]=p;photos[#photos+1]=p
        function p:getDevelopSettings()error('Unexpected Develop read')end
    end
    local raw,formatted=active.batchGetRawMetadata,active.batchGetFormattedMetadata
    local reads=0
    function active:batchGetRawMetadata(p,k)assert(#p<=100);reads=reads+1;return raw(self,p,k)end
    function active:batchGetFormattedMetadata(p,k)assert(#p<=100);reads=reads+1;return formatted(self,p,k)end
    local M=require 'Metadata'
    assert(#M.readMany(active,photos,{profile='summary'})==201 and reads==6)
    assert(#M.readMany(active,photos,{profile='labels'})==201 and reads==12)
    assert(#M.readMany(active,photos,{include_develop=false})==201 and reads==18)
end)
test('unchanged ratings and flags skip writes including cleared ratings',function()
    local p=active.photosById[1]
    function p:setRawMetadata()error('Unchanged value must not be written')end
    assert(call('set_rating',{photo_ids=J.array({ref()}),rating=0}).unchanged==1)
    assert(call('set_flag',{photo_ids=J.array({ref()}),flag='none'}).changed==0)
end)
test('keyword batches share one index and commit one gate per missing depth',function()
    C.identity(active);local roots,gates=0,0;local get=active.getKeywords;local gate=active.withWriteAccessDo
    function active:getKeywords()roots=roots+1;return get(self)end
    function active:withWriteAccessDo(...)gates=gates+1;return gate(self,...)end
    call('set_keywords',{photo_ids=J.array({ref()}),add_keywords=J.array({'Root|One|Leaf','root|Two|Leaf'})})
    assert(roots==1 and gates==4,'One index, three hierarchy gates and assignment')
    assert(#active.keywords==1 and #active.keywords[1].children==2)
end)
test('case-only keyword rename survives SDK ignoring folded duplicates',function()
    local k=keyword('Original');active.keywords={k};local original=k.setAttributes;local writes=0
    function k:setAttributes(a)
        writes=writes+1
        if self.name:lower()==a.keywordName:lower() then return true end
        return original(self,a)
    end
    local result=call('rename_keyword',{keyword='Original',new_name='ORIGINAL'})
    assert(result.path=='ORIGINAL' and writes==2)
end)
test('101 Develop targets use six gates with committed snapshots',function()
    C.identity(active);local ids=J.array();local gates=0;local original=active.withWriteAccessDo
    function active:withWriteAccessDo(...)gates=gates+1;return original(self,...)end
    for id=4,104 do
        local p=photo(id,temp..'/chunk-'..id..'.dng');active.photosById[id]=p;ids[#ids+1]=ref(id)
        local apply=p.applyDevelopSettings
        function p:applyDevelopSettings(settings)assert(#self.snapshots==1 and gates%2==0);return apply(self,settings)end
    end
    local chunks=0
    local result=X.run('copy_develop_settings',args({source_id=ref(1),target_ids=ids,settings=J.array({'Exposure2012'})}),{
        check_cancel=function()end,checkpoint=function(_,phase)if phase=='completed' then chunks=chunks+1 end end})
    assert(result.updated==101 and gates==6 and chunks==3)
end)
test('Develop copy freezes source and cancellation retains completed chunk',function()
    local source=active.photosById[1];source.settings.Exposure2012=1
    local checks=0
    local result=X.run('copy_develop_settings',args({source_id=ref(1),target_ids=J.array({ref(2),ref(3)}),settings=J.array({'Exposure2012'}),chunk_size=1}),{
        check_cancel=function()checks=checks+1;if checks>2 then error('CANCELLED: test')end end,
        checkpoint=function(_,phase)if phase=='completed' then source.settings.Exposure2012=3 end end})
    assert(result.state=='cancelled' and result.updated==1 and outcome(result,ref(3)).status=='unattempted' and result.operation_id==nil and result.input_results)
    assert(active.photosById[2].settings.Exposure2012==1 and active.photosById[3].settings.Exposure2012==0)
    source.settings.Exposure2012=1
    local frozen=X.run('copy_develop_settings',args({source_id=ref(1),target_ids=J.array({ref(2),ref(3)}),settings=J.array({'Exposure2012'}),chunk_size=1}),{
        check_cancel=function()end,checkpoint=function(_,phase)if phase=='completed' then source.settings.Exposure2012=4 end end})
    assert(frozen.updated==2 and active.photosById[3].settings.Exposure2012==1)
end)
test('Develop SDK side-effect failure is uncertain and stops later photos',function()
    local p=active.photosById[2];local apply=p.applyDevelopSettings
    function p:applyDevelopSettings(settings)apply(self,settings);error('after side effect')end
    local result=call('copy_develop_settings',{source_id=ref(1),target_ids=J.array({ref(2),ref(3)}),settings=J.array({'Exposure2012'})})
    assert(result.state=='partial' and outcome(result,ref(2)).status=='uncertain' and outcome(result,ref(3)).status=='unattempted')
end)
test('Develop checkpoint failure prevents later chunks',function()
    rejects(function()X.run('copy_develop_settings',args({source_id=ref(1),target_ids=J.array({ref(2),ref(3)}),settings=J.array({'Exposure2012'}),chunk_size=1}),{
        check_cancel=function()end,checkpoint=function(_,phase)if phase=='completed' then error('disk full')end end})end,'disk full')
    assert(#active.photosById[2].snapshots==1 and #active.photosById[3].snapshots==0)
end)
test('broad search requires scope and targeted search avoids full catalog scan',function()
    rejects(function()call('search_photos',{})end,'SCOPE_REQUIRED')
    function active:getAllPhotos()error('Forbidden full scan')end
    function active:findPhotos()return {self.photosById[1]}end
    assert(call('search_photos',{filename='photo'}).total==1)
    assert(call('search_photos',{scope='selection'}).total==2)
end)
test('selection search never falls back to an unselected filmstrip',function()
    function active:getTargetPhoto()return nil end
    function active:getTargetPhotos()error('Must not read unselected filmstrip')end
    rejects(function()call('search_photos',{scope='selection'})end,'NO_SELECTION')
    function active:findPhotos()return {self.photosById[1]}end
    assert(call('search_photos',{filename='photo'}).total==1)
end)
test('decision dry run freezes exact mixed changes and applies with readback',function()
    local plan=X.run('_plan_decisions',args({decisions=J.array({{photo_ref='1',rating=4,flag='pick'},{photo_ref=ref(3),rating=2},{photo_ref=ref(1),rating=4,flag='pick'}})}))
    assert(#plan.unique==2 and plan.items[3].status=='skipped' and active.photosById[1].raw.rating==0)
    local result=X.run('_apply_decisions',args({items=plan.unique,allow_partial=false}))
    assert(result.counts.applied==2 and active.photosById[1].raw.rating==4 and active.photosById[1].raw.pickStatus==1)
end)
test('decision conflicts and contradictory aliases fail before writes',function()
    rejects(function()X.run('_plan_decisions',args({decisions=J.array({{photo_ref='1',rating=4},{photo_ref=ref(1),rating=2}})}))end,'DECISION_CONFLICT')
    local plan=X.run('_plan_decisions',args({decisions=J.array({{photo_ref=ref(1),rating=4},{photo_ref=ref(3),rating=2}})}))
    active.photosById[3].raw.rating=1
    rejects(function()X.run('_apply_decisions',args({items=plan.unique,allow_partial=false}))end,'DECISION_CONFLICT')
    assert(active.photosById[1].raw.rating==0)
    local result=X.run('_apply_decisions',args({items=plan.unique,allow_partial=true}))
    assert(result.counts.applied==1 and result.counts.conflict==1)
end)
test('partial decision planning reports missing photos and retains input mapping',function()
    local plan=X.run('_plan_decisions',args({allow_partial=true,decisions=J.array({{photo_ref='999',rating=4},{photo_ref='1',rating=0}})}))
    assert(plan.items[1].status=='not_found' and plan.items[2].status=='unchanged' and #plan.unique==1)
end)
test('grouped decisions expand to one row per photo and review as groups',function()
    active.photosById[3].raw.rating=4
    local plan=X.run('_plan_decisions',args({decisions=J.array({{photo_ids=J.array({ref(1),ref(3)}),rating=4,flag='pick'},{photo_ref=ref(2),flag='reject'}})}))
    assert(#plan.items==3 and #plan.unique==3 and plan.items[2].input_index==1 and plan.items[2].input==ref(3))
    assert(#plan.changes==3 and plan.changes[1].photos[1]==ref(1) and plan.changes[1].after.rating==4)
    local same=X.run('_plan_decisions',args({decisions=J.array({{photo_ids=J.array({ref(1),scoped(1)}),flag='pick'}})}))
    assert(#same.unique==1 and same.items[2].status=='skipped' and #same.changes==1)
    local result=X.run('_apply_decisions',args({items=plan.unique,allow_partial=false}))
    assert(result.counts.applied==3 and active.photosById[1].raw.rating==4 and active.photosById[3].raw.pickStatus==1 and active.photosById[2].raw.pickStatus==-1)
    -- Twelve photos with the same change are one group in the review.
    for i=4,15 do active.photosById[i]=photo(i,temp..'/raw-'..i..'.dng') end
    local ids=J.array();for i=4,15 do ids[#ids+1]=ref(i) end
    local big=X.run('_plan_decisions',args({decisions=J.array({{photo_ids=ids,rating=3}})}))
    assert(#big.unique==12 and #big.changes==1 and #big.changes[1].photos==12)
    rejects(function()X.run('_plan_decisions',args({decisions=J.array({{photo_ids=J.array({ref(1)}),rating=2},{photo_ref='1',rating=5}})}))end,'DECISION_CONFLICT')
    rejects(function()X.run('_plan_decisions',args({decisions=J.array({{photo_ids=J.array({ref(1)}),photo_ref=ref(3),rating=2}})}))end,'INVALID_ARGUMENT')
end)
test('metadata read errors never confirm a rating clear',function()
    local p=active.photosById[1];p.raw.rating=5;local original=p.getRawMetadata
    function p:getRawMetadata(key)if key=='rating' then error('Unavailable')end;return original(self,key)end
    rejects(function()call('set_rating',{photo_ids=J.array({ref()}),rating=0})end,'METADATA_UNAVAILABLE')
    rejects(function()X.run('_plan_decisions',args({decisions=J.array({{photo_ref=ref(),rating=0}})}))end,'METADATA_UNAVAILABLE')
    assert(p.raw.rating==5)
end)
test('decision readback failure is uncertain rather than a verified zero',function()
    local p=active.photosById[1];p.raw.rating=5
    local plan=X.run('_plan_decisions',args({decisions=J.array({{photo_ref=ref(),rating=0}})}))
    local original=p.setRawMetadata
    function p:setRawMetadata(key,value)
        original(self,key,value);local getter=self.getRawMetadata
        self.getRawMetadata=function(self,k)if k=='rating' then error('Unreadable after commit')end;return getter(self,k)end
    end
    local result=X.run('_apply_decisions',args({items=plan.unique,allow_partial=false}))
    assert(result.state=='partial' and result.items[1].status=='uncertain' and result.items[1].actual==nil)
end)
test('unchanged decisions acquire no write gate',function()
    local plan=X.run('_plan_decisions',args({decisions=J.array({{photo_ref=ref(),rating=0}})}))
    function active:withWriteAccessDo()error('Unexpected write gate')end
    local result=X.run('_apply_decisions',args({items=plan.unique,allow_partial=false}))
    assert(result.counts.unchanged==1)
end)
test('partial Develop batches preserve rejected input outcomes',function()
    local prepared=X.prepare('apply_develop_preset',args({photo_ids=J.array({ref(1),'999',ref(3)}),preset_name='Natural',allow_partial=true}))
    local result=X.run('apply_develop_preset',prepared)
    assert(result.updated==2 and result.state=='partial' and result.input_results[2].status=='not_found')
end)
test('contact sheet read locks permit unrelated photo writes',function()
    local _,sheet=X.prepare('_sheet_thumbnails',args({photo_refs=J.array({ref(1)}),sheet_id=uuid(),request_id=uuid()}))
    local _,other=X.prepare('set_rating',args({photo_ids=J.array({ref(3)}),rating=1}))
    assert(require('OperationLocks').available({one={resources=sheet}},other))
end)
test('keyword assignment no-ops skip writes and failed keyword reads are explicit',function()
    call('set_keywords',{photo_ids=J.array({ref()}),add_keywords=J.array({'One'})})
    local gate=active.withWriteAccessDo;function active:withWriteAccessDo()error('Unexpected write gate')end
    assert(call('set_keywords',{photo_ids=J.array({ref()}),add_keywords=J.array({'One'})}).unchanged==1)
    active.withWriteAccessDo=gate
    local p=active.photosById[1];local get=p.getRawMetadata
    function p:getRawMetadata(key)if key=='keywords' then error('Keyword unavailable')end;return get(self,key)end
    local result=call('get_photo_metadata',{photo_id=ref()})
    assert(table.concat(result.unsupported_fields,','):find('raw.keywords',1,true))
end)
test('virtual copies retain exact identity',function()assert(ref(1)~=ref(2));assert(C.resolve(active,ref(1))==active.photosById[1]);assert(C.resolve(active,ref(2))==active.photosById[2])end)
test('foreign and malformed references remain rejected',function()
    for _,r in ipairs({'0','01','other:1','relative/photo.jpg'})do rejects(function()C.resolve(active,r)end,'INVALID_PHOTO_REF')end
    rejects(function()X.run('set_rating',{catalog_id='other',photo_ids=J.array({ref()}),rating=1})end,'CATALOG_CHANGED')
end)
test('missing photo fails before any batch write',function()rejects(function()call('set_rating',{photo_ids=J.array({ref(),C.identity(active)..':999'}),rating=5})end,'PHOTO_NOT_FOUND');assert(active.photosById[1].raw.rating==0)end)
test('strict scalar type rejects boolean exposure',function()rejects(function()call('set_develop_settings',{photo_id=ref(),settings={Exposure2012=true}})end,'INVALID_ARGUMENT')end)
test('unknown Develop keys and extra args rejected',function()rejects(function()call('set_develop_settings',{photo_id=ref(),settings={Magic=1}})end,'Unknown field');rejects(function()call('get_develop_settings',{photo_id=ref(),debug=true})end,'Unknown field')end)
test('Develop write snapshots previous state and reads back',function()
    local r=call('set_develop_settings',{photo_id=ref(),settings={Exposure2012=1.25,Contrast2012=12,HueAdjustmentBlue=-20}})
    assert(outcome(r,ref()).changed.Exposure2012==1.25 and r.snapshots[ref()]);assert(#active.photosById[1].snapshots==1);assert(active.photosById[1].snapshots[1].settings.Exposure2012==0)
end)
test('editing preferences default off and snapshot overrides respect both directions',function()
    editPrefs={}
    local preferences=require 'EditPreferences'
    local policy=C.status().edit_preferences
    assert(policy.automatic_snapshots==false and policy.automatic_conflict_checks==false and policy.final_visual_review==false)
    local r=call('set_develop_settings',{photo_id=ref(),settings={Exposure2012=.1}})
    assert(outcome(r,ref()).status=='applied' and #active.target.snapshots==0)
    call('set_develop_settings',{photo_id=ref(),settings={Exposure2012=.2},snapshot=true})
    assert(#active.target.snapshots==1)
    preferences.prefs().automaticSnapshots=true
    call('set_develop_settings',{photo_id=ref(),settings={Exposure2012=.3}})
    call('set_develop_settings',{photo_id=ref(),settings={Exposure2012=.4},snapshot=false})
    assert(#active.target.snapshots==2)
    preferences.prefs().finalVisualReview=true
    assert(C.status().edit_preferences.final_visual_review==true)
end)
test('ordinary singleton validates current state once and still verifies full readback',function()
    editPrefs={}
    local p=active.target;local read=p.getDevelopSettings;local reads=0
    function p:getDevelopSettings()reads=reads+1;return read(self)end
    local r=call('set_develop_settings',{photo_id=ref(),settings={Exposure2012=.3}})
    assert(reads==2 and outcome(r,ref()).changed.Exposure2012==.3 and outcome(r,ref()).status=='applied')
    rejects(function()call('set_develop_settings',{photo_id=ref(),settings={Temperature=-10}})end,'INVALID_WHITE_BALANCE')
    assert(p.settings.Exposure2012==.3)
end)
test('automatic conflict checking catches changes during preparation without reading inside a write gate',function()
    editPrefs={automaticConflictChecks=true}
    local p=active.target
    local ctx={check_cancel=function()end,progress=function(phase)if phase=='apply_settings' then p.settings.Exposure2012=3 end end}
    local function edit(settings,expected)return X.run('set_develop_settings',args({photo_id=ref(),settings=settings,expected_settings=expected}),ctx)end
    local result=edit({Exposure2012=1})
    assert(result.updated==0 and p.settings.Exposure2012==3 and #p.snapshots==0)
    assert(outcome(result,ref()).error:find('STALE_EDIT',1,true))
    editPrefs.automaticConflictChecks=false
    result=edit({Exposure2012=1})
    assert(result.updated==1 and p.settings.Exposure2012==1)
    result=edit({Exposure2012=2},{Exposure2012=1})
    assert(result.updated==0 and p.settings.Exposure2012==3)
end)
test('local edits follow snapshot preference while explicit checks remain active',function()
    editPrefs={}
    local r=call('create_mask',{photo_id=ref(),mask_type='sky'})
    assert(#active.target.snapshots==0)
    rejects(function()call('set_mask_settings',{photo_id=ref(),mask_id=r.mask_id,settings={local_Exposure=.5},expected_settings={local_Exposure=2}})end,'STALE_EDIT')
    editPrefs.automaticSnapshots=true
    call('set_mask_settings',{photo_id=ref(),mask_id=r.mask_id,settings={local_Exposure=.5}})
    assert(#active.target.snapshots==1)
end)
test('Develop timings separate catalog wait SDK application and verified readback',function()
    local a=args({photo_id=ref(),settings={Exposure2012=.2},snapshot=false,detail=true})
    local oldTime=imports.LrDate.currentTime;local now=0
    imports.LrDate.currentTime=function()return now end
    local writeGate=active.withWriteAccessDo
    function active:withWriteAccessDo(label,fn,options)
        now=now+.4;local result=writeGate(self,label,fn,options);now=now+.1;return result
    end
    local p=active.target;local apply,read=p.applyDevelopSettings,p.getDevelopSettings
    function p:applyDevelopSettings(settings)now=now+.2;return apply(self,settings)end
    function p:getDevelopSettings()now=now+.03;return read(self)end
    local r=X.run('set_develop_settings',a)
    imports.LrDate.currentTime=oldTime
    local function near(a,b)assert(math.abs(a-b)<.001,tostring(a)..' differs from '..b)end
    near(r.timings_ms.catalog_wait,400);near(r.timings_ms.catalog_write,300)
    near(r.timings_ms.sdk_apply,200);near(r.timings_ms.settings_read,60)
    near(r.timings_ms.readback,30);near(r.timings_ms.total,760)
    assert(outcome(r,ref()).changed.Exposure2012==.2 and #p.snapshots==0)
end)
test('heterogeneous edits share a gate and return exact independent readback',function()
    editPrefs={};C.identity(active);local gates=0;local gate=active.withWriteAccessDo
    function active:withWriteAccessDo(...)gates=gates+1;return gate(self,...)end
    local r=call('set_develop_settings',{edits=J.array({
        {photo_ref=ref(1),settings={Exposure2012=.25},expected_settings={Exposure2012=0}},
        {photo_ref=ref(3),settings={Exposure2012=-.5,GrainAmount=15},expected_settings={Exposure2012=0}}})})
    assert(gates==1 and r.updated==2 and r.state=='completed')
    assert(outcome(r,ref(1)).changed.Exposure2012==.25 and outcome(r,ref(3)).changed.Exposure2012==-.5)
    assert(outcome(r,ref(3)).changed.GrainAmount==15 and r.input_results==nil and r.operation_id==nil)
    assert(active.photosById[2].settings.Exposure2012==0)
end)
test('group edits give one item the same settings for every listed photo',function()
    editPrefs={};C.identity(active);local gates=0;local gate=active.withWriteAccessDo
    function active:withWriteAccessDo(...)gates=gates+1;return gate(self,...)end
    local r=call('set_develop_settings',{edits=J.array({{photo_ids=J.array({ref(1),ref(3)}),settings={Contrast2012=12,Exposure2012=.4}}})})
    assert(r.updated==2 and #r.results==1 and #r.results[1].photos==2 and r.results[1].changed.Contrast2012==12,J.encode(r))
    assert(gates==1,'gates '..gates)
    assert(active.photosById[1].settings.Exposure2012==.4 and active.photosById[3].settings.Exposure2012==.4 and active.photosById[2].settings.Exposure2012==0)
    assert(active.photosById[3].history[#active.photosById[3].history]=='Lightroom MCP: tone')
end)
test('a photo may appear only once across group edits, named in the error',function()
    local a=args({edits=J.array({{photo_ids=J.array({ref(1),ref(3)}),settings={Exposure2012=.5}},{photo_ref='3',settings={Exposure2012=1}}})})
    rejects(function()X.prepare('set_develop_settings',a)end,'Photo 3 appears more than once')
    rejects(function()X.run('set_develop_settings',a)end,'DUPLICATE_TARGET')
    rejects(function()call('set_develop_settings',{edits=J.array({{photo_ids=J.array({ref(1)}),photo_ref=ref(3),settings={Exposure2012=.5}}})})end,'INVALID_ARGUMENT')
    local first,second=J.array(),J.array();for i=1,600 do first[i]=tostring(i) end;for i=601,1001 do second[#second+1]=tostring(i) end
    rejects(function()X.run('set_develop_settings',args({edits=J.array({{photo_ids=first,settings={Exposure2012=.1}},{photo_ids=second,settings={Exposure2012=.1}}})}))end,'the limit is 1000')
    assert(active.photosById[1].settings.Exposure2012==0 and active.photosById[3].settings.Exposure2012==0)
end)
test('relative writes add to current values, clamp to the range and report absolute results',function()
    editPrefs={};local p=active.photosById[1];p.settings.Exposure2012=4.6;p.settings.Contrast2012=95;active.photosById[3].settings.Contrast2012=-10
    local reads=0;local get=p.getDevelopSettings;function p:getDevelopSettings()reads=reads+1;return get(self)end
    local r=call('set_develop_settings',{photo_id=ref(1),relative=true,settings={Exposure2012=.7,Contrast2012=10,Temperature=-300}})
    local row=outcome(r,ref(1))
    assert(row.status=='applied' and row.changed.Exposure2012==5 and row.changed.Contrast2012==100 and row.changed.Temperature==5200,J.encode(row))
    assert(reads==2,'one preflight read and one readback, got '..reads)
    reads=0
    r=call('set_develop_settings',{edits=J.array({{photo_ids=J.array({ref(1),ref(3)}),relative=true,settings={Contrast2012=-15}}})})
    assert(outcome(r,ref(1)).changed.Contrast2012==85 and outcome(r,ref(3)).changed.Contrast2012==-25 and #r.results==2)
    assert(reads==2,'batch: one preflight read and one readback per photo, got '..reads)
    p.settings.Exposure2012=.1
    r=call('set_develop_settings',{photo_id=ref(1),relative=true,settings={Exposure2012=.2}})
    assert(p.settings.Exposure2012==.3 and outcome(r,ref(1)).status=='applied','float noise must not leave an uncertain readback')
end)
test('relative writes reject non-numeric keys by name',function()
    rejects(function()call('set_develop_settings',{photo_id=ref(),relative=true,settings={WhiteBalance='Auto'}})end,'WhiteBalance is text')
    rejects(function()call('set_develop_settings',{photo_id=ref(),relative=true,settings={ToneCurvePV2012=J.array({0,0,255,255})}})end,'relative writes take numeric keys only')
    rejects(function()call('set_develop_settings',{edits=J.array({{photo_ref=ref(),relative=true,settings={ConvertToGrayscale=true}}})})end,'edits[1].settings.ConvertToGrayscale')
    rejects(function()call('set_develop_settings',{photo_id=ref(),settings={Exposur2012=1}})end,'did you mean Exposure2012')
    assert(active.photosById[1].history==nil)
end)
test('exposure offsets add to the item exposure, or to the current one',function()
    editPrefs={};active.photosById[3].settings.Exposure2012=.5
    local r=call('set_develop_settings',{edits=J.array({{photo_ids=J.array({ref(1),ref(3)}),settings={Exposure2012=.4,Contrast2012=5},exposure_offsets={[ref(3)]=.3}}})})
    assert(active.photosById[1].settings.Exposure2012==.4 and math.abs(active.photosById[3].settings.Exposure2012-.7)<1e-9 and #r.results==2)
    r=call('set_develop_settings',{edits=J.array({{photo_ids=J.array({ref(1),ref(3)}),settings={Contrast2012=8},exposure_offsets={[ref(1)]=-.2,[ref(3)]=4.9}}})})
    assert(math.abs(active.photosById[1].settings.Exposure2012-.2)<1e-9 and active.photosById[3].settings.Exposure2012==5)
    assert(outcome(r,ref(1)).changed.Contrast2012==8 and outcome(r,ref(3)).changed.Exposure2012==5)
    -- Offsets follow their photo when an alias resolves to a reference.
    local prepared=X.prepare('set_develop_settings',args({edits=J.array({{photo_ids=J.array({'raw-3.dng'}),settings={Exposure2012=0},exposure_offsets={['raw-3.dng']=.1}}})}))
    assert(prepared.edits[1].photo_ids[1]==ref(3) and prepared.edits[1].exposure_offsets[ref(3)]==.1)
    X.run('set_develop_settings',prepared);assert(math.abs(active.photosById[3].settings.Exposure2012-.1)<1e-9)
    rejects(function()call('set_develop_settings',{edits=J.array({{photo_ids=J.array({ref(1)}),settings={Contrast2012=1},exposure_offsets={[ref(3)]=.1}}})})end,'not in this item')
end)
test('heterogeneous preflight rejects invalid late photo before any mutation',function()
    local a={edits=J.array({{photo_ref=ref(1),settings={Exposure2012=.5}},{photo_ref=ref(3),settings={Temperature=-10}}})}
    rejects(function()call('set_develop_settings',a)end,'INVALID_WHITE_BALANCE')
    assert(active.photosById[1].settings.Exposure2012==0 and #active.photosById[1].snapshots==0)
    a.edits[2].settings={Exposure2012=1};a.edits[2].expected_settings={Exposure2012=4}
    rejects(function()call('set_develop_settings',a)end,'STALE_EDIT')
    assert(active.photosById[1].settings.Exposure2012==0)
end)
test('heterogeneous aliases cannot edit a photo twice even with partial mode',function()
    local a=args({edits=J.array({{photo_ref=ref(1),settings={Exposure2012=.5}},{photo_ref='1',settings={Exposure2012=1}}}),allow_partial=true})
    rejects(function()X.prepare('set_develop_settings',a)end,'DUPLICATE_TARGET')
    rejects(function()X.run('set_develop_settings',a)end,'DUPLICATE_TARGET')
    assert(active.target.settings.Exposure2012==0)
end)
test('heterogeneous partial inputs keep identity mapping and lock every resolved photo',function()
    local a=args({edits=J.array({{photo_ref='1',settings={Exposure2012=.5}},{photo_ref='999',settings={Exposure2012=1}},{photo_ref=ref(3),settings={Exposure2012=-.2}}}),allow_partial=true,snapshot=false})
    local prepared,locks=X.prepare('set_develop_settings',a)
    assert(locks.keys[ref(1)] and locks.keys[ref(3)] and not locks.global and locks.write)
    local r=X.run('set_develop_settings',prepared)
    assert(r.updated==2 and r.state=='partial' and #r.input_results==3)
    assert(r.input_results[2].status=='not_found' and outcome(r,ref(3)).changed.Exposure2012==-.2)
end)
test('heterogeneous late preconditions and SDK failures retain truthful outcomes',function()
    editPrefs={}
    local a=args({edits=J.array({{photo_ref=ref(1),settings={Exposure2012=.5}},{photo_ref=ref(3),settings={Exposure2012=1},expected_settings={Exposure2012=0}}})})
    local r=X.run('set_develop_settings',a,{check_cancel=function()end,progress=function(phase)if phase=='apply_settings' then active.photosById[3].settings.Exposure2012=2 end end})
    assert(r.updated==0 and r.state=='partial' and active.target.settings.Exposure2012==0)
    a.edits[2].expected_settings=nil
    local p=active.target;local apply=p.applyDevelopSettings
    function p:applyDevelopSettings(settings)apply(self,settings);error('after side effect')end
    r=X.run('set_develop_settings',a)
    assert(outcome(r,ref(1)).status=='uncertain' and outcome(r,ref(3)).status=='unattempted' and r.updated==0)
end)
test('heterogeneous chunks stop on cancellation with receipts and untouched remainder',function()
    local checks=0;local phases={}
    local r=X.run('set_develop_settings',args({edits=J.array({{photo_ref=ref(1),settings={Exposure2012=.5}},{photo_ref=ref(3),settings={Exposure2012=1}}}),chunk_size=1,snapshot=false}),{
        check_cancel=function()checks=checks+1;if checks>2 then error('CANCELLED: test')end end,
        checkpoint=function(_,phase)phases[#phases+1]=phase end})
    assert(r.updated==1 and r.state=='cancelled' and outcome(r,ref(3)).status=='unattempted')
    assert(table.concat(phases,',')=='prepared,applying,completed' and active.photosById[3].settings.Exposure2012==0)
end)
test('bulk Develop reads preserve complete states and isolate failures and missing inputs',function()
    local p=active.photosById[3];function p:getDevelopSettings()error('read failure')end
    local compact=call('get_develop_settings',{photo_ids=J.array({scoped(1),ref(1),ref(3),'999'}),allow_partial=true})
    assert(compact.state=='partial' and outcome(compact,ref(1)).settings.Temperature==5500 and outcome(compact,ref(3)).status=='failed' and #compact.input_results==4)
    local r=call('get_develop_settings',{photo_ids=J.array({scoped(1),ref(1),ref(3),'999'}),allow_partial=true,detail=true})
    assert(r.state=='partial' and #r.photos==2 and #r.input_results==4)
    assert(U.equal(r.photos[1].settings,active.target.settings) and r.photos[1].status=='read')
    assert(r.photos[2].status=='failed' and r.input_results[2].status=='skipped' and r.input_results[4].status=='not_found')
    local _,locks=X.prepare('get_develop_settings',args({photo_ids=J.array({ref(1),ref(3)})}))
    assert(locks.keys[ref(1)] and locks.keys[ref(3)] and not locks.write and not locks.global)
end)
test('bulk Develop reads isolate nonserializable SDK settings',function()
    active.target.settings.Bad=0/0
    local r=call('get_develop_settings',{photo_ids=J.array({ref(1),ref(3)}),detail=true})
    assert(r.state=='partial' and r.photos[1].status=='failed' and r.photos[2].status=='read')
end)
test('bulk Develop response budget reports omitted rows without claiming complete state',function()
    active.target.settings.LargeFixture=string.rep('x',4*1024*1024)
    local r=call('get_develop_settings',{photo_ids=J.array({ref(1),ref(3)}),detail=true})
    assert(r.state=='partial' and r.photos[1].status=='omitted' and r.photos[1].settings==nil)
    assert(r.photos[2].status=='read' and r.photos[2].settings.Exposure2012==0)
end)
test('bulk and single Develop argument forms are exclusive and typed',function()
    rejects(function()call('get_develop_settings',{})end,'INVALID_ARGUMENT')
    rejects(function()call('get_develop_settings',{photo_id=ref(1),photo_ids=J.array({ref(3)})})end,'INVALID_ARGUMENT')
    local edits=J.array({{photo_ref=ref(1),settings={Exposure2012=.5}}})
    rejects(function()call('set_develop_settings',{photo_id=ref(1),settings={Exposure2012=.2},edits=edits})end,'INVALID_ARGUMENT')
    rejects(function()call('set_develop_settings',{edits=edits,expected_settings={Exposure2012=0}})end,'INVALID_ARGUMENT')
    edits[1].settings.Exposure2012=true
    rejects(function()call('set_develop_settings',{edits=edits})end,'INVALID_ARGUMENT')
end)
test('snapshot can explicitly be disabled',function()call('set_develop_settings',{photo_id=ref(),settings={Exposure2012=.2},snapshot=false});assert(#active.photosById[1].snapshots==0)end)
test('stale edit precondition prevents snapshot/write',function()
    rejects(function()call('set_develop_settings',{photo_id=ref(),settings={Exposure2012=2},expected_settings={Exposure2012=3}})end,'STALE_EDIT')
    assert(active.photosById[1].settings.Exposure2012==0 and #active.photosById[1].snapshots==0)
end)
test('narrow revision and guarded restoration preserve unrelated edits',function()
    local p=active.photosById[1];p.settings.GrainAmount=40;p.settings.Contrast2012=25
    call('set_develop_settings',{photo_id=ref(),settings={GrainAmount=15},expected_settings={GrainAmount=40}})
    assert(p.settings.GrainAmount==15 and p.settings.Contrast2012==25)
    -- A later independent contrast change must survive narrow grain recovery.
    p.settings.Contrast2012=30
    call('set_develop_settings',{photo_id=ref(),settings={GrainAmount=40},expected_settings={GrainAmount=15}})
    assert(p.settings.GrainAmount==40 and p.settings.Contrast2012==30)
    p.settings.GrainAmount=20
    rejects(function()call('set_develop_settings',{photo_id=ref(),settings={GrainAmount=15},expected_settings={GrainAmount=40}})end,'STALE_EDIT')
    assert(p.settings.GrainAmount==20 and #p.snapshots==2)
end)
test('point curves require increasing X and valid endpoints',function()
    call('set_develop_settings',{photo_id=ref(),settings={ToneCurvePV2012=J.array({0,5,120,130,255,250})}})
    for _,curve in ipairs({{0,0,80,90,80,100,255,255},{1,0,255,255},{0,0,200,200},{0,0,255}})do
        rejects(function()call('set_develop_settings',{photo_id=ref(),settings={ToneCurvePV2012=J.array(curve)}})end)
    end
end)
test('cross-field crop and tone split checks',function()
    rejects(function()call('set_develop_settings',{photo_id=ref(),settings={CropLeft=.8,CropRight=.2}})end,'INVALID_CROP')
    rejects(function()call('set_develop_settings',{photo_id=ref(),settings={ParametricMidtoneSplit=10}})end,'INVALID_TONE_SPLITS')
end)
test('relative and Kelvin Temperature use photo representation',function()
    rejects(function()call('set_develop_settings',{photo_id=ref(),settings={Temperature=20}})end,'INVALID_WHITE_BALANCE')
    active.photosById[1].settings.Temperature=0;call('set_develop_settings',{photo_id=ref(),settings={Temperature=-20}})
    rejects(function()call('set_develop_settings',{photo_id=ref(),settings={Temperature=5500}})end,'INVALID_WHITE_BALANCE')
end)
test('copy full Develop state preserves nested settings',function()
    active.photosById[1].settings.Masks={one={Exposure=2,MaskID='abc'}}
    local r=call('copy_develop_settings',{source_id=ref(1),target_ids=J.array({ref(2)})});assert(active.photosById[2].settings.Masks.one.Exposure==2 and outcome(r,ref(2)).changed.Masks=='(nested)')
end)
test('copy subset leaves other settings unchanged',function()
    active.photosById[1].settings.Exposure2012=1;active.photosById[2].settings.Temperature=6000
    call('copy_develop_settings',{source_id=ref(1),target_ids=J.array({ref(2)}),settings=J.array({'Exposure2012'})})
    assert(active.photosById[2].settings.Exposure2012==1 and active.photosById[2].settings.Temperature==6000)
end)
test('explicit snapshots get unique names',function()local a=call('create_snapshot',{photo_id=ref(),name='Checkpoint'});local b=call('create_snapshot',{photo_id=ref(),name='Checkpoint'});assert(a.name~=b.name)end)
test('preset list/read/apply',function()
    local r=call('list_develop_presets',{});assert(r.presets==nil and r.total==1 and #r.folders==1)
    assert(r.folders[1].name=='User presets' and r.folders[1].count==1 and r.folders[1].scope==nil)
    r=call('list_develop_presets',{folder='User presets'})
    assert(#r.presets==1 and r.presets[1].folder==nil and r.presets[1].scope==nil and r.presets[1].visible_in_develop==nil and r.has_more==nil)
    r=call('list_develop_presets',{query='natu'});assert(#r.presets==1 and r.presets[1].folder=='User presets')
    r=call('list_develop_presets',{query='none'});assert(r.total==0 and (r.presets==nil or #r.presets==0))
    assert(call('get_develop_preset',{preset_uuid=presets[1].uuid}).settings.Exposure2012==.5)
    call('apply_develop_preset',{preset_name='Natural',photo_ids=J.array({ref(2)})});assert(active.photosById[2].settings.Exposure2012==.5)
end)
test('preset effects distinguish explicit zero, omissions and unchecked dependencies',function()
    presets[1].settings={Exposure2012=0,Texture=0,Look={Name='Example profile',Amount=1},ToneCurvePV2012=J.array({0,0,255,255}),RedPrimaryHue=4,ProcessVersion='15.0',MaskGroupBasedCorrections=J.array(),CropAngle=0,LensProfileName='Example lens'}
    local r=call('get_develop_preset',{preset_uuid=presets[1].uuid,include_settings=false})
    assert(r.settings==nil and r.effects.setting_count==9)
    assert(r.effects.families.exposure[1]=='Exposure2012' and r.effects.families.white_balance==nil)
    assert(r.effects.families.local_corrections[1]=='MaskGroupBasedCorrections')
    assert(r.effects.families.calibration[1]=='RedPrimaryHue' and r.effects.families.process_version[1]=='ProcessVersion')
    assert(r.effects.families.curves[1]=='ToneCurvePV2012')
    assert(U.equal(r.effects.explicit_zero_fields,J.array({'CropAngle','Exposure2012','Texture'})))
    assert(U.equal(r.effects.dependencies.fields,J.array({'LensProfileName','Look'})))
    assert(r.effects.dependencies.availability=='not_checked')
    local full=call('get_develop_preset',{preset_uuid=presets[1].uuid})
    assert(full.settings.Look.Name=='Example profile' and U.equal(r.effects,full.effects))
    presets[1].settings={Temperature=0,WhiteBalance='Custom',Tint=0}
    r=call('get_develop_preset',{preset_uuid=presets[1].uuid,include_settings=false})
    assert(r.effects.families.exposure==nil and #r.effects.families.white_balance==3)
    assert(#r.effects.explicit_zero_fields==2)
end)
test('ambiguous preset rejects before write',function()
    presets[2]=preset('Natural','lightroom',{Exposure2012=2})
    rejects(function()call('apply_develop_preset',{preset_name='Natural',photo_ids=J.array({ref()})})end,'AMBIGUOUS_PRESET');assert(#active.photosById[1].snapshots==0)
end)
test('preset lists keep deterministic order after SDK enumeration',function()
    presets[2]=preset('Zebra','lightroom',{})
    presets[3]=preset('Alpha','lightroom',{})
    presets[4]=preset('Alpha','lightroom',{})
    pluginPresets[1]=preset('Checkpoint','plugin',{})
    local f=call('list_develop_presets',{}).folders
    assert(#f==2 and f[1].name=='Plugin Develop Presets' and f[1].scope=='plugin' and f[2].count==4)
    local r=call('list_develop_presets',{query='P',limit=2})
    local rows=r.presets
    assert(r.total==3 and r.has_more==true and rows[1].scope=='plugin' and rows[1].visible_in_develop==nil and rows[2].name=='Alpha')
    rows=call('list_develop_presets',{folder='User presets'}).presets
    assert(#rows==4 and rows[1].name=='Alpha' and rows[2].name=='Alpha' and rows[1].uuid<rows[2].uuid and rows[3].name=='Natural' and rows[4].name=='Zebra')
end)
test('preset list results stay within their size budgets',function()
    local saved=App.developPresetFolders;local folders={}
    for i=1,100 do
        local list={};for j=1,7 do list[j]=preset('Preset '..i..'-'..j,'lightroom',{}) end
        local name='Style folder '..i
        folders[i]={getName=function()return name end,getDevelopPresets=function()return list end}
    end
    local thirty={};for j=1,30 do thirty[j]=preset('Example preset name '..j,'lightroom',{}) end
    folders[101]={getName=function()return 'Thirty presets'end,getDevelopPresets=function()return thirty end}
    App.developPresetFolders=function()local out={};for i=1,100 do out[i]=folders[i] end;return out end
    local all=#J.encode(call('list_develop_presets',{}))
    App.developPresetFolders=function()return folders end
    local one=#J.encode(call('list_develop_presets',{folder='Thirty presets'}))
    App.developPresetFolders=saved
    print(('preset list bytes: folders100=%d folder30=%d'):format(all,one))
    assert(all<4096 and one<2560,all..' '..one)
end)
test('plugin checkpoint creation and scope-aware application',function()
    local p=call('create_develop_preset',{photo_id=ref(),preset_name='Checkpoint',settings=J.array({'Exposure2012','ToneCurvePV2012'})})
    assert(not p.visible_in_develop and #pluginPresets==1)
    call('apply_develop_preset',{preset_uuid=p.uuid,photo_ids=J.array({ref(2)})});assert(active.photosById[2].lastPresetPlugin==_PLUGIN)
    rejects(function()call('create_develop_preset',{photo_id=ref(),preset_name='Checkpoint',settings=J.array({'Exposure2012'})})end,'PRESET_EXISTS')
end)
test('checkpoint creation returns persisted settings and reports failed verification without replay',function()
    local a={photo_id=ref(),preset_name='Readback',settings=J.array({'Exposure2012'})}
    local r=call('create_develop_preset',a);assert(r.settings_verified and r.settings.Exposure2012==0)
    local add=App.addDevelopPresetForPlugin
    App.addDevelopPresetForPlugin=function(...)local p=add(...);p.settings.Exposure2012=2;return p end
    a.preset_name='Different';r=call('create_develop_preset',a)
    assert(not r.settings_verified and r.settings.Exposure2012==2 and r.uuid)
    App.addDevelopPresetForPlugin=function(...)local p=add(...);function p:getSetting()error('read unavailable')end;return p end
    a.preset_name='Unreadable';r=call('create_develop_preset',a)
    App.addDevelopPresetForPlugin=add
    assert(not r.settings_verified and r.settings==nil and r.requested_settings.Exposure2012==0 and #pluginPresets==3)
end)
test('preset comparison ignores volatile IDs but not edits',function()
    presets[1].settings={Masks={MaskID='a',Exposure=2}}
    presets[2]=preset('Other','lightroom',{Masks={MaskID='b',Exposure=2}})
    local a={base={preset_name='Natural'},candidate={preset_name='Other'}}
    assert(call('compare_develop_presets',a).identical)
    presets[2].settings.Masks.Exposure=3;assert(#call('compare_develop_presets',a).differences==1)
end)
test('preset export preserves extension and refuses overwrite',function()
    local destination=temp..'/preset-export-'..uuid();local a={preset_name='Natural',destination_dir=destination}
    local r=call('export_develop_preset',a);assert(read(r.path)=='<preset/>');rejects(function()call('export_develop_preset',a)end,'FILE_EXISTS')
    rejects(function()call('export_develop_preset',{preset_name='Natural',destination_dir=destination,filename='../evil.xmp'})end,'INVALID_FILENAME')
end)
test('color labels use current set, clear custom text, and preserve other photos',function()
    local p=active.photosById[1];local other=active.photosById[2]
    p.formatted.label='Custom review';p.raw.colorNameForLabel='white'
    other.formatted.label='Keep me';other.raw.colorNameForLabel='blue'
    function p:setRawMetadata(k,v)
        assert(currentWrite)
        if k=='label' then assert(v=='');self.formatted.label='';self.raw.colorNameForLabel='gray'
        else assert(k=='colorNameForLabel');self.raw.colorNameForLabel=v;self.formatted.label='Custom set '..v end
    end
    for _,color in ipairs({'red','yellow','green','blue','purple','none'}) do
        local r=call('set_color_label',{photo_ids=J.array({ref(),scoped(1)}),color=color})
        assert(r.updated==1 and r.photos[1].color==color)
        assert(r.photos[1].label==(color=='none' and '' or 'Custom set '..color))
        assert(call('get_photo_metadata',{photo_id=ref()}).metadata.label==r.photos[1].label)
    end
    assert(other.formatted.label=='Keep me' and other.raw.colorNameForLabel=='blue')
    assert(active.target==p and #active.selected==2)
end)
test('color labels batch distinct photo readback after commit',function()
    local formattedCalls,rawCalls=0,0
    for _,p in pairs(active.photosById) do
        function p:setRawMetadata(k,v)
            assert(currentWrite and k=='colorNameForLabel')
            afterCommit[#afterCommit+1]=function()self.raw[k]=v;self.formatted.label='Review '..self.localIdentifier end
        end
        function p:getFormattedMetadata()error('Readback must use the batch API')end
        function p:getRawMetadata()error('Readback must use the batch API')end
    end
    function active:batchGetFormattedMetadata(photos,keys)
        assert(not currentWrite and #photos==2 and #keys==1 and keys[1]=='label');formattedCalls=formattedCalls+1
        local out={};for _,p in ipairs(photos) do out[p]={label=p.formatted.label} end;return out
    end
    function active:batchGetRawMetadata(photos,keys)
        if keys[1]=='path' then local out={};for _,p in ipairs(photos) do out[p]={path=p.raw.path} end;return out end
        assert(not currentWrite and #photos==2 and #keys==1 and keys[1]=='colorNameForLabel');rawCalls=rawCalls+1
        local out={};for _,p in ipairs(photos) do out[p]={colorNameForLabel=p.raw.colorNameForLabel} end;return out
    end
    local r=call('set_color_label',{photo_ids=J.array({ref(3),ref(1),scoped(3)}),color='green'})
    assert(r.updated==2 and formattedCalls==1 and rawCalls==1)
    assert(r.photos[1].photo_ref==ref(3) and r.photos[1].label=='Review 3' and r.photos[1].color=='green')
    assert(r.photos[2].photo_ref==ref(1) and r.photos[2].label=='Review 1' and r.photos[2].color=='green')
    assert(active.photosById[2].raw.colorNameForLabel==nil)
end)
test('color label validation and missing photos reject before writes',function()
    local p=active.photosById[1];p.formatted.label='Keep me'
    rejects(function()call('set_color_label',{photo_ids=J.array({ref()}),color='white'})end,'INVALID_ARGUMENT')
    rejects(function()call('set_color_label',{photo_ids=J.array({ref(),'999'}),color='red'})end,'PHOTO_NOT_FOUND')
    assert(p.formatted.label=='Keep me')
    local _,a=X.prepare('set_color_label',args({photo_ids=J.array({ref()}),color='red'}))
    local _,b=X.prepare('set_rating',args({photo_ids=J.array({ref(3)}),rating=1}))
    assert(a.write and not a.global and not require('OperationLocks').conflict(a,b))
end)
test('color label readback mismatch is reported',function()
    local p=active.photosById[1];p.formatted.label='Blue';p.raw.colorNameForLabel='blue'
    function p:setRawMetadata()assert(currentWrite)end
    rejects(function()call('set_color_label',{photo_ids=J.array({ref()}),color='red'})end,'COLOR_LABEL_READBACK_MISMATCH')
end)
test('ratings/flags readback',function()local r=call('set_rating',{photo_ids=J.array({ref(1),ref(2)}),rating=4});assert(r.updated==2);local f=call('set_flag',{photo_ids=J.array({ref(2)}),flag='reject'});assert(f.photos[1].flag==-1)end)
test('GPS preserves altitude until explicit clear',function()
    active.photosById[1].raw.gpsAltitude=300
    local a={photo_ids=J.array({ref()}),latitude=52.5,longitude=13.4};call('set_gps',a);assert(active.photosById[1].raw.gpsAltitude==300)
    a.clear_altitude=true;assert(call('set_gps',a).photos[1].altitude==nil)
    a.altitude=10;rejects(function()call('set_gps',a)end,'INVALID_ARGUMENT')
end)
test('IPTC Unicode and clearing; locations do not alter GPS',function()
    call('set_metadata',{photo_ids=J.array({ref()}),title='Grüße 📷',caption=''});assert(active.photosById[1].raw.title=='Grüße 📷')
    call('set_location',{photo_ids=J.array({ref()}),city='Berlin',sublocation='Studio'});assert(active.photosById[1].raw.location=='Studio' and active.photosById[1].raw.gps==nil)
    local r=call('get_photo_metadata',{photo_id=ref()});assert(r.metadata.title=='Grüße 📷' and r.location.city=='Berlin')
end)
test('keyword hierarchy creation respects SDK commit visibility',function()
    call('set_keywords',{photo_ids=J.array({ref()}),add_keywords=J.array({'Places|Europe|Berlin','Places|Europe|Paris'}),create_missing=true})
    local r=call('list_keywords',{paths_only=true});assert(#r.keywords==4 and #active.photosById[1].raw.keywords==2)
    call('set_keywords',{photo_ids=J.array({ref()}),remove_keywords=J.array({'Places|Europe|Paris'})});assert(#active.photosById[1].raw.keywords==1)
end)
test('keyword query includes synonyms and case-aware rename',function()
    local k=keyword('berlin');k.attributes.synonyms={'Capital'};active.keywords={k}
    assert(#call('list_keywords',{query='capital'}).keywords==1)
    assert(call('rename_keyword',{keyword='berlin',new_name='Berlin'}).path=='Berlin')
end)
test('keyword ambiguity and sibling collision rejected',function()
    local a,b=keyword('A'),keyword('B');local one,two=keyword('Same',a),keyword('Same',b);a.children={one};b.children={two};active.keywords={a,b}
    rejects(function()call('rename_keyword',{keyword='Same',new_name='New'})end,'AMBIGUOUS_KEYWORD')
    rejects(function()call('rename_keyword',{keyword='A',new_name='B'})end,'KEYWORD_COLLISION')
end)
test('nested collections commit parents before children',function()
    local r=call('create_collection',{name='Story',parent='Personal/2026'});assert(r.path=='Personal/2026/Story')
    call('add_to_collection',{collection_name=r.path,photo_ids=J.array({ref(1),ref(2)})})
    assert(#call('get_collection_photos',{collection_name=r.path}).photos==2)
    call('remove_from_collection',{collection_name=r.path,photo_ids=J.array({ref(1)})})
    assert(#call('get_collection_photos',{collection_name=r.path}).photos==1)
    call('delete_collection',{collection_name=r.path});assert(active.photosById[1] and active.photosById[2])
end)
test('collection deletion permits only empty sets and preserves photographs',function()
    call('create_collection',{name='Photos',parent='Test/Child'})
    rejects(function()call('delete_collection',{collection_name='Test'})end,'COLLECTION_SET_NOT_EMPTY')
    rejects(function()call('delete_collection',{collection_name='Test/Child'})end,'COLLECTION_SET_NOT_EMPTY')
    call('delete_collection',{collection_name='Test/Child/Photos'})
    assert(call('delete_collection',{collection_name='Test/Child'}).deleted=='Test/Child')
    assert(not call('delete_collection',{collection_name='Test'}).photos_deleted)
    assert(#active.sets==0 and active.photosById[1] and active.photosById[2])
end)
test('smart collection writes rejected',function()local s=collection('Smart','smart');active.collections={s};rejects(function()call('add_to_collection',{collection_name='Smart',photo_ids=J.array({ref()})})end,'SMART_COLLECTION')end)
test('stable search membership avoids re-query per page',function()
    local first=call('search_photos',{scope='catalog',limit=1});local queries=active.queries
    active.photosById[4]=photo(4,'/new.dng');local second=call('search_photos',{query_id=first.query_id,offset=1,limit=1})
    assert(active.queries==queries and first.total==3 and second.total==3 and #second.photos==1)
    rejects(function()call('search_photos',{query_id=first.query_id,rating=5})end,'INVALID_ARGUMENT')
end)
test('date validation and zero-star search',function()
    rejects(function()call('search_photos',{start_date='2026-02-30'})end,'INVALID_DATE')
    call('search_photos',{rating=0});assert(active.lastSearch.searchDesc[1].value==0)
end)
test('selection suppresses filmstrip fallback at the adapter',function()
    active.target=nil
    function active:getTargetPhotos()error('Must not read fallback filmstrip')end
    local r=call('get_selected_photos',{})
    assert(r.target_photo_ref==nil and r.total==0 and r.photos==nil and not r.has_more and r.note=='No explicit selection')
end)
test('selection paging freezes order and active target across selection changes',function()
    local first=call('get_selected_photos',{limit=1})
    assert(first.total==2 and first.photos[1].photo_ref==ref(1) and first.target_photo_ref==ref(1))
    active.selected[2]=active.photosById[3];active.target=nil
    local nextPage=call('get_selected_photos',{query_id=first.query_id,limit=1,offset=1})
    assert(nextPage.total==2 and nextPage.photos[1].photo_ref==ref(2) and nextPage.target_photo_ref==ref(1))
    local refs=J.array({first.photos[1].photo_ref,nextPage.photos[1].photo_ref})
    local members=X.run('_sheet_members',args({photo_refs=refs}))
    assert(U.equal(members.photo_refs,refs))
    rejects(function()call('search_photos',{query_id=first.query_id})end,'QUERY_EXPIRED')
    local search=call('search_photos',{scope='catalog'})
    rejects(function()call('get_selected_photos',{query_id=search.query_id})end,'QUERY_EXPIRED')
end)
test('selection membership expires instead of silently adopting a new selection',function()
    local first=call('get_selected_photos',{})
    local originalTime=os.time;os.time=function()return first.expires_at+1 end
    local ok,err=pcall(function()call('get_selected_photos',{query_id=first.query_id})end)
    os.time=originalTime
    assert(not ok and tostring(err):find('QUERY_EXPIRED',1,true))
end)
test('bounded preview reads actual JPEG dimensions',function()local r=call('get_photo_preview',{photo_id=ref()});assert(r.width==200 and r.height==100 and r.image.mime_type=='image/jpeg')end)
test('fresh preview requests fail explicitly without exporting or moving selection',function()
    moduleName='develop';local p=active.target;local selected=active.selected;lastExport=nil
    rejects(function()call('get_photo_preview',{photo_id=ref(),mode='fresh'})end,'FRESH_PREVIEW_UNAVAILABLE')
    assert(lastExport==nil and active.target==p and active.selected==selected and moduleName=='develop')
end)

test('auto preview keeps active Develop browsing on the thumbnail path',function()
    moduleName='develop';lastExport=nil
    local r=call('get_photo_preview',{photo_id=ref()})
    assert(r.source=='thumbnail' and r.freshness=='unverified' and lastExport==nil)
end)
test('comparison evidence binds full settings to unverified SDK pixels',function()
    local p=active.target;local selected=active.selected;lastExport=nil
    local r=X.run('_comparison_preview',args({photo_id=ref(),size=1024}))
    assert(r.source=='thumbnail' and r.freshness=='unverified' and U.equal(r.settings,p:getDevelopSettings()))
    r.settings.Exposure2012=99;assert(p:getDevelopSettings().Exposure2012~=99)
    assert(active.target==p and active.selected==selected and lastExport==nil)
end)

test('comparison uses thumbnails without claiming cached pixels are fresh',function()
    lastExport=nil
    local r=X.run('_comparison_preview',args({photo_id=ref(),size=1024}))
    assert(r.source=='thumbnail' and r.freshness=='unverified' and lastExport==nil)
    assert(U.equal(r.settings,active.target:getDevelopSettings()))
    local thumbnail=active.target.requestJpegThumbnail
    function active.target:requestJpegThumbnail(_,_,callback)callback(nil,'error loading thumb')end
    rejects(function()X.run('_comparison_preview',args({photo_id=ref(),size=1024}))end,'PREVIEW_FAILED')
    lastExport=nil
    rejects(function()X.run('_comparison_preview',args({photo_id=ref(),size=1024,mode='fast'}))end,'PREVIEW_FAILED')
    assert(lastExport==nil)
    function active.target:requestJpegThumbnail(w,h,callback)
        return thumbnail(self,w,h,function(data,err)self.settings.Exposure2012=2;callback(data,err)end)
    end
    rejects(function()X.run('_comparison_preview',args({photo_id=ref(),size=1024,mode='fast'}))end,'PREVIEW_CHANGED')
end)
test('comparison evidence is a photo read lock and cannot overlap its edits',function()
    local _,a=X.prepare('_comparison_preview',args({photo_id=ref(),size=1024}))
    local _,b=X.prepare('set_develop_settings',args({photo_id=ref(),settings={Exposure2012=1}}))
    local _,c=X.prepare('get_photo_preview',args({photo_id=ref(3)}))
    assert(not a.write and require('OperationLocks').conflict(a,b) and not require('OperationLocks').conflict(a,c))
end)
test('auto and fast previews never export after SDK errors',function()
    local probes=0;lastExport=nil
    function active.target:requestJpegThumbnail(w,h,cb)probes=probes+1;cb(nil,'unavailable');return {}end
    for _,mode in ipairs({'auto','fast'})do rejects(function()call('get_photo_preview',{photo_id=ref(),mode=mode})end,'PREVIEW_FAILED')end
    assert(probes==2 and lastExport==nil)
end)

test('valid oversized thumbnail is handed to Rust without another SDK request',function()
    mkdir(require('Bridge').root..'/artifacts/sdk-previews');lastExport=nil
    local date=imports.LrDate;local oldTime=date.currentTime;local now=0
    date.currentTime=function()return now end
    function active.target:requestJpegThumbnail(_,_,cb)
        now=now+3;cb('\255\216\255\192\0\11\8\16\0\16\0\1\1\17\0\255\217');return {}
    end
    local r=call('get_photo_preview',{photo_id=ref()})
    local a=r.thumbnail_attempts[1]
    assert(r.source=='thumbnail' and #r.thumbnail_attempts==1 and a.requested_edge==512 and lastExport==nil)
    assert(r.image_file and not r.image and exists(r.image_file)=='file')
    assert(a.request_ms==3000 and a.callback_ms==3000 and a.wait_ms==0)
    assert(a.width==4096 and a.height==4096 and not a.rejection and not r.fallback_reason)
    date.currentTime=oldTime
end)


test('preview cancellation propagates without launching a fallback render',function()
    local p=active.target;local requested=false;local original=p.requestJpegThumbnail
    function p:requestJpegThumbnail(w,h,callback)requested=true;return {}end
    lastExport=nil
    rejects(function()X.run('get_photo_preview',args({photo_id=ref()}),{check_cancel=function()if requested then U.fail('CANCELLED','test cancellation')end end})end,'CANCELLED')
    assert(requested)
    assert(lastExport==nil)
    p.requestJpegThumbnail=original
    assert(call('get_photo_preview',{photo_id=ref()}).source=='thumbnail')
end)
test('thumbnail waits ten seconds and ignores callbacks after timeout',function()
    local date,tasks=imports.LrDate,imports.LrTasks;local oldTime,oldSleep=date.currentTime,tasks.sleep
    local now,callback,probes=0,nil,0;lastExport=nil
    date.currentTime=function()return now end;tasks.sleep=function(seconds)now=now+seconds end
    function active.target:requestJpegThumbnail(w,h,cb)probes=probes+1;callback=cb;return {}end
    rejects(function()call('get_photo_preview',{photo_id=ref()})end,'PREVIEW_TIMEOUT')
    assert(now>=10 and now<10.1 and probes==1 and lastExport==nil)
    callback(nil,'late');callback('duplicate')
    date.currentTime=oldTime;tasks.sleep=oldSleep
end)

test('oversized thumbnail retries share one deadline',function()
    local date,tasks=imports.LrDate,imports.LrTasks;local oldTime,oldSleep=date.currentTime,tasks.sleep
    local now,pending,edges=0,nil,{}
    date.currentTime=function()return now end
    tasks.sleep=function(seconds)
        now=now+seconds
        if pending and now>=.15 then local cb=pending;pending=nil;cb('invalid JPEG') end
    end
    function active.target:requestJpegThumbnail(w,h,cb)
        edges[#edges+1]=w;if #edges==1 then pending=cb end;return {}
    end
    rejects(function()call('get_photo_preview',{photo_id=ref()})end,'PREVIEW_TIMEOUT')
    assert(#edges==2 and edges[1]==512 and edges[2]==256 and now>=10 and now<10.1)
    date.currentTime=oldTime;tasks.sleep=oldSleep
end)


test('excessive pixel dimensions cannot start more SDK calls after the retry deadline',function()
    local date=imports.LrDate;local oldTime=date.currentTime;local now,probes=0,0
    date.currentTime=function()return now end
    function active.target:requestJpegThumbnail(_,_,cb)
        probes=probes+1;now=now+10
        cb('\255\216\255\192\0\11\8\64\1\64\1\1\1\17\0\255\217');return {}
    end
    rejects(function()call('get_photo_preview',{photo_id=ref()})end,'PREVIEW_TIMEOUT')
    assert(probes==1)
    date.currentTime=oldTime
end)
test('preview readers exclude writes to the same photo but allow unrelated reads',function()
    local _,preview=X.prepare('get_photo_preview',args({photo_id=ref(),mode='fresh'}))
    local _,edit=X.prepare('set_mask_settings',args({photo_id=ref(),mask_id='m',settings={local_Exposure=1}}))
    local _,other=X.prepare('get_photo_preview',args({photo_id=ref(3)}))
    assert(require('OperationLocks').conflict(preview,edit) and not require('OperationLocks').conflict(preview,other))
end)
test('render manifest verifies output and uses fractional quality',function()
    local r=X.run('_render_photo',args({photo_id=ref(),destination=temp..'/render-good',quality=87,width=4000,height=4000,expected_settings=copy(active.photosById[1].settings)}))
    assert(r.status=='rendered' and exists(r.path)=='file' and r.bytes>0)
    assert(lastExport.LR_jpeg_quality==.87 and lastExport.LR_removeLocationMetadata==true and lastExport.LR_size_resizeType=='wh')
end)
test('skipped and failed renders are not reported as exported',function()
    local a=args({photo_id=ref(),destination=temp..'/render-skip'});exportBehavior='skip';assert(X.run('_render_photo',a).status=='skipped')
    exportBehavior='error';rejects(function()X.run('_render_photo',a)end,'RENDER_FAILED')
    exportBehavior='missing';rejects(function()X.run('_render_photo',a)end,'RENDER_FAILED')
end)
test('edits changed during render prevent successful manifest',function()
    exportBehavior='changed';rejects(function()X.run('_render_photo',args({photo_id=ref(),destination=temp..'/render-change',expected_settings=copy(active.photosById[1].settings)}))end,'STALE_EDIT')
end)
test('empty collision-skip session is skipped without inventing an output',function()
    exportBehavior='omitted'
    local a=args({photo_id=ref(),destination=temp..'/render-omitted',on_existing='skip'})
    local r=X.run('_render_photo',a);assert(r.status=='skipped' and r.path==nil)
    a.on_existing='rename';rejects(function()X.run('_render_photo',a)end,'RENDER_FAILED')
end)
test('original exports require explicit unsanitized opt-in',function()rejects(function()X.run('_render_photo',args({photo_id=ref(),destination=temp..'/original',format='original'}))end,'UNSANITIZED_ORIGINAL')end)
test('metadata JSON export atomic and protected from overwrite',function()
    local a={photo_ids=J.array({ref(1),ref(2)}),destination=temp..'/metadata-'..uuid()..'.json'}
    local r=call('export_photo_metadata',a);assert(r.exported==2 and #J.decode(read(r.path)).photos==2)
    rejects(function()call('export_photo_metadata',a)end,'FILE_EXISTS')
    local original=read(a.destination);a.overwrite=true;a.photo_ids=J.array({ref(1)})
    local replacement=call('export_photo_metadata',a)
    assert(replacement.staged_path and exists(replacement.staged_path))
    assert(read(a.destination)==original,'Lua must preserve the existing file until Rust finalizes replacement')
    assert(#J.decode(read(replacement.staged_path)).photos==1)
end)
test('imports never overwrite copy destinations',function()
    local source=temp..'/import-'..uuid()..'.jpg';write(source,'photo')
    local a={recursive=true,files=J.array({{source=source,target=temp..'/import-copy-'..uuid()..'/image.jpg'}})};local r=call('_import_photos',a);assert(#r.photos==1 and exists(r.photos[1].path))
    rejects(function()call('_import_photos',a)end,'FILE_EXISTS')
end)

test('zero stars clears with nil and reports zero',function()
    active.photosById[1].raw.rating=5
    local p=active.photosById[1];local previous=p.setRawMetadata
    p.setRawMetadata=function(self,k,v)if k=='rating' then assert(v==nil) end;return previous(self,k,v)end
    local result=call('set_rating',{photo_ids=J.array({ref()}),rating=0})
    assert(p.raw.rating==nil and result.photos[1].rating==nil)
end)

test('numeric text identity resolves safely',function()assert(C.resolve(active,'3')==active.photosById[3])end)
test('unique absolute path edits and returns canonical reference',function()
    local path=active.photosById[3].raw.path
    local result=call('set_develop_settings',{photo_id=path,settings={Exposure2012=.75}})
    assert(outcome(result,ref(3)).status=='applied' and active.photosById[3].settings.Exposure2012==.75)
    assert(call('get_develop_settings',{photo_id=path}).photo_ref==ref(3))
end)
test('exact filename lookup does not choose partial matches',function()
    assert(C.resolve(active,'raw-3.dng')==active.photosById[3])
    rejects(function()C.resolve(active,'raw-3')end,'PHOTO_NOT_FOUND')
end)
test('duplicate paths include virtual copies and reject edits',function()
    local path=active.photosById[1].raw.path
    local resolved=call('resolve_photo',{photo_id=path})
    assert(resolved.ambiguous and resolved.total==2 and #resolved.photos==2)
    rejects(function()call('set_develop_settings',{photo_id=path,settings={Exposure2012=1}})end,'AMBIGUOUS_PHOTO')
    assert(#active.photosById[1].snapshots==0 and #active.photosById[2].snapshots==0)
end)
test('duplicate filenames in different folders reject edits',function()
    active.photosById[4]=photo(4,temp..'/other/raw-3.dng')
    rejects(function()call('set_rating',{photo_ids=J.array({'raw-3.dng'}),rating=4})end,'AMBIGUOUS_PHOTO')
    assert(active.photosById[3].raw.rating==0 and active.photosById[4].raw.rating==0)
end)
test('aliases for one photo do not duplicate mutations',function()
    local result=call('set_rating',{photo_ids=J.array({ref(3),scoped(3),active.photosById[3].raw.path}),rating=4})
    assert(result.updated==1)
end)
test('Windows path and filename selectors are case insensitive',function()
    WIN_ENV=true
    local p=active.photosById[3];p.raw.path=[[C:\Photos\Autumn.DNG]]
    active.findPhotoByPath=function(_,path)if path:gsub('\\','/'):lower()=='c:/photos/autumn.dng' then return p end end
    assert(C.resolve(active,'c:/photos/autumn.dng')==p)
    assert(C.resolve(active,'autumn.dng')==p)
end)
test('native paths reject traversal streams and device names',function()
    local P=require 'Paths';WIN_ENV=true
    for _,path in ipairs({[[C:\Photos\..\x.jpg]],[[C:\Photos\x.jpg:stream]],[[\\.\C:\x.jpg]],[[C:\Photos\NUL.jpg]],[[C:\Photos\a?.jpg]],[[C:relative.jpg]]})do rejects(function()P.validate(path)end,'INVALID_PATH')end
    assert(P.validate([[C:\Photos\東京\Image.dng]]))
    assert(P.validate([[\\server\share\photos\image.jpg]]))
    WIN_ENV=false;assert(P.validate('/Photos/東京/Image.dng'));rejects(function()P.validate('relative/image.jpg')end,'INVALID_PATH')
end)
test('missing keywords are created by default',function()
    call('set_keywords',{photo_ids=J.array({ref()}),add_keywords=J.array({'Personal|Family'})})
    assert(#active.keywords==1 and active.photosById[1].raw.keywords[1]:getName()=='Family')
end)
test('keyword creation can explicitly be disabled',function()
    rejects(function()call('set_keywords',{photo_ids=J.array({ref()}),add_keywords=J.array({'Missing'}),create_missing=false})end,'KEYWORD_NOT_FOUND')
    assert(#active.keywords==0)
end)
test('plain-name removal detaches every same-named keyword only from targets',function()
    local a,b=keyword('A'),keyword('B');local one,two=keyword('Same',a),keyword('same',b);a.children={one};b.children={two};active.keywords={a,b}
    active.photosById[1].raw.keywords={one,two};active.photosById[3].raw.keywords={one,two}
    local result=call('set_keywords',{photo_ids=J.array({ref(1)}),remove_keywords=J.array({'same'})})
    assert(#active.photosById[1].raw.keywords==0 and #active.photosById[3].raw.keywords==2)
    assert(#a.children==1 and #b.children==1 and #result.removed_keyword_paths==2 and not result.catalog_keywords_deleted)
end)
test('full-path removal remains exact',function()
    local a,b=keyword('A'),keyword('B');local one,two=keyword('Same',a),keyword('Same',b);a.children={one};b.children={two};active.keywords={a,b}
    active.photosById[1].raw.keywords={one,two}
    call('set_keywords',{photo_ids=J.array({ref()}),remove_keywords=J.array({'A|Same'})})
    assert(#active.photosById[1].raw.keywords==1 and active.photosById[1].raw.keywords[1]==two)
end)
test('add/remove keyword conflicts fail before new keyword creation',function()
    rejects(function()call('set_keywords',{photo_ids=J.array({ref()}),add_keywords=J.array({'Tree|Same'}),remove_keywords=J.array({'Same'})})end,'KEYWORD_CONFLICT')
    assert(#active.keywords==0)
end)
test('expanded EXIF and raw flash retain values and type',function()
    local p=active.photosById[1];p.formatted.cameraSerialNumber='SN-123';p.formatted.exposureProgram='Manual';p.formatted.dateTimeDigitized='2026-10-18';p.raw.flash=false;p.raw.exposureBias=-.67
    local out=call('get_photo_metadata',{photo_id=ref()})
    assert(out.exif.cameraSerialNumber=='SN-123' and out.exif.exposureProgram=='Manual' and out.exif_raw.flash==false and out.exif_raw.exposureBias==-.67)
    assert(out.metadata.cameraSerialNumber=='SN-123' and out.exif.focalLength35mm==nil)
end)
test('IPTC contact and editorial updates survive readback/export',function()
    local patch={photo_ids=J.array({ref()}),creator_email='artist@example.com',creator_address='Atelier 3',provider='Example provider',source='Archive',description_writer='Editor',job_identifier='Story-42',instructions='Private review',iptc_subject_code='01000000'}
    call('set_metadata',patch)
    local out=call('get_photo_metadata',{photo_id=ref()})
    assert(out.iptc.creator_email=='artist@example.com' and out.iptc.instructions=='Private review' and out.iptc.job_identifier=='Story-42')
    local file=temp..'/iptc-'..uuid()..'.json';call('export_photo_metadata',{photo_ids=J.array({ref()}),destination=file})
    local exported=J.decode(read(file));assert(exported.photos[1].iptc.provider=='Example provider')
    call('set_metadata',{photo_ids=J.array({ref()}),creator_email=''});assert(active.photosById[1].raw.creatorEmail=='')
end)
test('unsupported metadata fields do not fail complete metadata retrieval',function()
    local p=active.photosById[1];local old=p.getFormattedMetadata
    p.getFormattedMetadata=function(self,k)if k=='subjectDistance' then error('Unsupported SDK key')end;return old(self,k)end
    local out=call('get_photo_metadata',{photo_id=ref()});assert(out.exif.subjectDistance==nil)
    local found=false;for _,key in ipairs(out.unsupported_fields)do if key=='exif.subjectDistance' then found=true end end;assert(found)
end)
test('recursive manifest preserves identical filenames in separate folders',function()
    local base=temp..'/recursive-'..uuid();write(base..'/source/a/same.jpg','one');write(base..'/source/b/same.jpg','two')
    local result=call('_import_photos',{recursive=true,files=J.array({
        {source=base..'/source/a/same.jpg',target=base..'/copy/a/same.jpg'},
        {source=base..'/source/b/same.jpg',target=base..'/copy/b/same.jpg'},
    })})
    assert(result.count==2 and read(base..'/copy/a/same.jpg')=='one' and read(base..'/copy/b/same.jpg')=='two')
end)
test('import manifest preflights every destination before first copy',function()
    local base=temp..'/preflight-'..uuid();write(base..'/a.jpg','one');write(base..'/b.jpg','two');write(base..'/copy/b.jpg','old')
    rejects(function()call('_import_photos',{recursive=true,files=J.array({{source=base..'/a.jpg',target=base..'/copy/a.jpg'},{source=base..'/b.jpg',target=base..'/copy/b.jpg'}})})end,'FILE_EXISTS')
    assert(not exists(base..'/copy/a.jpg') and read(base..'/copy/b.jpg')=='old')
end)
local function setupMailbox()
    for _,k in ipairs({'requests','running','responses','cancel','native','native-results'})do mkdir(B.dir(k));for p in File.files(B.dir(k))do os.remove(p)end end
end
local function enqueue(action,a,expires)
    local id=uuid();write(B.dir('requests')..'/'..id..'.json',J.encode({id=id,version=1,action=action,params=a,expires_at=expires or os.time()+90}));return id
end
test('scheduled lookup returns ambiguous and missing candidates while edits stay exact',function()
    setupMailbox();active.photosById[4]=photo(4,temp..'/other/raw-3.dng')
    local ambiguous=enqueue('resolve_photo',args({photo_id='raw-3.dng'}))
    local missing=enqueue('resolve_photo',args({photo_id='missing.dng'}))
    local edit=enqueue('set_rating',args({photo_ids=J.array({'raw-3.dng'}),rating=5}))
    assert(B.tick()=='completed')
    local found=J.decode(read(B.dir('responses')..'/'..ambiguous..'.json'))
    assert(found.ok and found.result.ambiguous and found.result.total==2 and #found.result.photos==2)
    local empty=J.decode(read(B.dir('responses')..'/'..missing..'.json'))
    assert(empty.ok and not empty.result.ambiguous and empty.result.total==0 and empty.result.photos==nil)
    assert(J.decode(read(B.dir('responses')..'/'..edit..'.json')).error.code=='AMBIGUOUS_PHOTO')
    assert(active.photosById[3].raw.rating==0 and active.photosById[4].raw.rating==0)
end)
test('file bridge executes a write once and retains receipt',function()
    setupMailbox();local id=enqueue('set_develop_settings',args({photo_id=ref(),settings={Exposure2012=1}}));assert(B.tick()=='completed')
    local receipt=J.decode(read(B.dir('responses')..'/'..id..'.json'));assert(receipt.ok and #active.photosById[1].snapshots==1)
    write(B.dir('requests')..'/'..id..'.json',J.encode({id=id,version=1,action='set_develop_settings',params=args({photo_id=ref(),settings={Exposure2012=3}}),expires_at=os.time()+90}))
    assert(B.tick()=='completed' and active.photosById[1].settings.Exposure2012==1)
end)
test('expired and cancelled requests have no side effects',function()
    setupMailbox();local id=enqueue('set_rating',args({photo_ids=J.array({ref()}),rating=5}),os.time()-5);B.tick()
    assert(J.decode(read(B.dir('responses')..'/'..id..'.json')).error.code=='EXPIRED' and active.photosById[1].raw.rating==0)
    id=enqueue('set_rating',args({photo_ids=J.array({ref()}),rating=4}));write(B.dir('cancel')..'/'..id..'.json','{}');B.tick();assert(active.photosById[1].raw.rating==0)
end)
test('a request withdrawn before its claim is skipped without running',function()
    setupMailbox();local id=enqueue('set_rating',args({photo_ids=J.array({ref()}),rating=3}));local move=File.move
    File.move=function(source,target)if source:find(id,1,true) then os.remove(source) end;return move(source,target)end
    local ok,result=pcall(B.tick);File.move=move
    assert(ok and result=='idle',tostring(result))
    assert(active.photosById[1].raw.rating==0 and not exists(B.dir('running')..'/'..id..'.json') and not exists(B.dir('responses')..'/'..id..'.json'))
end)
test('heartbeat records the plug-in version for the companion',function()
    B.beat();assert(J.decode(read(B.root..'/lightroom.json')).version==U.VERSION)
end)
test('stopping the worker removes the heartbeat so the companion stops waiting',function()
    B.beat();B.stop();assert(not exists(B.root..'/lightroom.json'));B.stop()
end)
test('orphaned claims block replay; completed claims self-clean',function()
    setupMailbox();local id=uuid();write(B.dir('running')..'/'..id..'.json','{}');assert(B.tick()=='blocked_by_claim')
    write(B.dir('responses')..'/'..id..'.json',J.encode({version=1,id=id,ok=true,result={}}));assert(B.tick()=='idle' and not exists(B.dir('running')..'/'..id..'.json'))
end)
test('malformed claimed request creates error receipt',function()
    setupMailbox();local id=uuid();write(B.dir('requests')..'/'..id..'.json','{not json');assert(B.tick()=='completed')
    local r=J.decode(read(B.dir('responses')..'/'..id..'.json'));assert(not r.ok and not exists(B.dir('running')..'/'..id..'.json'))
end)
test('malformed envelopes cannot block valid or legacy queued requests',function()
    setupMailbox();local bad={}
    for _,bytes in ipairs({'42','true','false','"text"','null','[]'})do
        local id=uuid();bad[#bad+1]=id;write(B.dir('requests')..'/'..id..'.json',bytes)
    end
    for _,created in ipairs({false,'yesterday',{},J.null})do
        local id=uuid();bad[#bad+1]=id
        write(B.dir('requests')..'/'..id..'.json',J.encode({id=id,version=1,action='lightroom_status',params={},expires_at=os.time()+90,created_at=created}))
    end
    local valid=enqueue('lightroom_status',{}) -- Legacy requests omit created_at.
    assert(B.tick()=='completed')
    assert(J.decode(read(B.dir('responses')..'/'..valid..'.json')).ok)
    for _,id in ipairs(bad)do
        local result=J.decode(read(B.dir('responses')..'/'..id..'.json'))
        assert(not result.ok and result.error.code=='INVALID_REQUEST')
        assert(not exists(B.dir('requests')..'/'..id..'.json') and not exists(B.dir('running')..'/'..id..'.json'))
    end
end)
test('running idle worker has no error and start does not duplicate it',function()
    setupMailbox();write(B.root..'/config.json',J.encode({poll_ms=100}))
    local tasks=imports.LrTasks;local oldStart,oldSleep=tasks.startAsyncTask,tasks.sleep
    local worker;local starts=0
    tasks.startAsyncTask=function(fn)starts=starts+1;worker=coroutine.create(fn)end
    tasks.sleep=function()coroutine.yield()end
    _G.LightroomMCPWorker=nil
    B.start();assert(coroutine.resume(worker))
    assert(_G.LightroomMCPWorker.status=='idle' and _G.LightroomMCPWorker.error==nil)
    B.start();assert(starts==1)
    B.stop();assert(coroutine.resume(worker));assert(coroutine.status(worker)=='dead')
    tasks.startAsyncTask=oldStart;tasks.sleep=oldSleep;_G.LightroomMCPWorker=nil
end)
test('scheduler overlaps different photos but serializes aliases of one photo',function()
    setupMailbox()
    local tasks=imports.LrTasks;local oldStart,oldRun=tasks.startAsyncTask,X.run
    local queued,started={},{}
    tasks.startAsyncTask=function(fn)queued[#queued+1]=coroutine.create(fn)end
    X.run=function(name,a)started[#started+1]=a.photo_id;coroutine.yield();return {}end
    local first=enqueue('set_develop_settings',args({photo_id=ref(1),settings={Exposure2012=1}}))
    local same=enqueue('set_develop_settings',args({photo_id='1',settings={Exposure2012=2}}))
    local other=enqueue('set_develop_settings',args({photo_id=ref(2),settings={Exposure2012=3}}))
    assert(B.tick()=='working' and #queued==2)
    assert(coroutine.resume(queued[1]));assert(coroutine.resume(queued[2]))
    assert(#started==2 and started[1]~=started[2])
    assert(exists(B.dir('requests')..'/'..same..'.json'),'Alias must wait for its photo')
    assert(coroutine.resume(queued[1]));B.tick();assert(#queued==3)
    assert(coroutine.resume(queued[3]));assert(coroutine.resume(queued[3]))
    assert(coroutine.resume(queued[2]))
    for _,id in ipairs({first,same,other})do assert(J.decode(read(B.dir('responses')..'/'..id..'.json')).ok)end
    tasks.startAsyncTask=oldStart;X.run=oldRun
end)
test('blocked operations prepare once and retain the resolved photo when filenames change',function()
    setupMailbox()
    local tasks=imports.LrTasks;local oldStart,oldRun,oldPrepare,oldRead=tasks.startAsyncTask,X.run,X.prepare,U.read
    local workers={};local preparations,reads=0,0
    tasks.startAsyncTask=function(fn)workers[#workers+1]=coroutine.create(fn)end
    X.prepare=function(...)preparations=preparations+1;return oldPrepare(...)end
    X.run=function(name,a,ctx)if a.rating==1 then coroutine.yield()end;return oldRun(name,a,ctx)end
    local first=enqueue('set_rating',args({photo_ids=J.array({ref(3)}),rating=1}))
    local waiting=enqueue('set_rating',args({photo_ids=J.array({'raw-3.dng'}),rating=5}))
    local pendingPath=B.dir('requests')..'/'..waiting..'.json'
    U.read=function(path,limit)if path==pendingPath then reads=reads+1 end;return oldRead(path,limit)end
    B.tick();assert(#workers==1 and preparations==2 and reads==1)
    assert(coroutine.resume(workers[1]))
    local original=active.photosById[3];local filename=original.raw.path
    original.raw.path=temp..'/renamed.dng';active.photosById[1].raw.path=filename
    for _=1,20 do B.tick()end
    assert(preparations==2 and reads==1,'A blocked operation must not repeat catalog lookup/JSON parsing')
    assert(coroutine.resume(workers[1]));B.tick();assert(#workers==2)
    assert(coroutine.resume(workers[2]))
    assert(original.raw.rating==5 and active.photosById[1].raw.rating==0,'Queued aliases must never retarget another photo')
    for _,id in ipairs({first,waiting})do assert(J.decode(read(B.dir('responses')..'/'..id..'.json')).ok)end
    tasks.startAsyncTask=oldStart;X.run=oldRun;X.prepare=oldPrepare;U.read=oldRead
end)
test('partial queued batches resolve newly valid targets before acquiring locks',function()
    setupMailbox()
    local tasks=imports.LrTasks;local oldStart,oldRun=tasks.startAsyncTask,X.run
    local workers={};tasks.startAsyncTask=function(fn)workers[#workers+1]=coroutine.create(fn)end
    X.run=function()coroutine.yield();return {}end
    enqueue('set_rating',args({photo_ids=J.array({ref(1)}),rating=1}))
    enqueue('set_rating',args({photo_ids=J.array({ref(3)}),rating=1}))
    local waiting=enqueue('apply_develop_preset',args({photo_ids=J.array({ref(1),'missing.dng'}),preset_name='Natural',allow_partial=true}))
    B.tick();assert(#workers==2)
    assert(coroutine.resume(workers[1]));assert(coroutine.resume(workers[2]))
    active.photosById[3].raw.path=temp..'/missing.dng'
    assert(coroutine.resume(workers[1]));B.tick()
    assert(#workers==2 and exists(B.dir('requests')..'/'..waiting..'.json'),'A newly resolved target must share its existing lock')
    assert(coroutine.resume(workers[2]));B.tick();assert(#workers==3)
    assert(coroutine.resume(workers[3]));assert(coroutine.resume(workers[3]))
    assert(J.decode(read(B.dir('responses')..'/'..waiting..'.json')).ok)
    tasks.startAsyncTask=oldStart;X.run=oldRun
end)
test('prepared operations still expire while waiting for their photo',function()
    setupMailbox()
    local tasks=imports.LrTasks;local oldStart,oldRun,oldTime=tasks.startAsyncTask,X.run,os.time
    local workers={};local clock=100
    tasks.startAsyncTask=function(fn)workers[#workers+1]=coroutine.create(fn)end
    os.time=function()return clock end
    X.run=function()coroutine.yield();return {}end
    local first=enqueue('set_rating',args({photo_ids=J.array({ref()}),rating=1}),150)
    local waiting=enqueue('set_rating',args({photo_ids=J.array({ref()}),rating=5}),105)
    B.tick();assert(#workers==1)
    clock=106;B.tick()
    local result=J.decode(read(B.dir('responses')..'/'..waiting..'.json'))
    assert(not result.ok and result.error.code=='EXPIRED' and #workers==1)
    assert(active.photosById[1].raw.rating==0 and not exists(B.dir('requests')..'/'..waiting..'.json'))
    assert(coroutine.resume(workers[1]));assert(coroutine.resume(workers[1]))
    assert(J.decode(read(B.dir('responses')..'/'..first..'.json')).ok)
    tasks.startAsyncTask=oldStart;X.run=oldRun;os.time=oldTime
end)
test('new orphan barriers reject an already prepared waiting write',function()
    setupMailbox()
    local tasks=imports.LrTasks;local oldStart,oldRun=tasks.startAsyncTask,X.run
    local workers={};tasks.startAsyncTask=function(fn)workers[#workers+1]=coroutine.create(fn)end
    X.run=function()coroutine.yield();return {}end
    enqueue('set_rating',args({photo_ids=J.array({ref()}),rating=1}))
    local waiting=enqueue('set_rating',args({photo_ids=J.array({ref()}),rating=5}))
    B.tick();assert(#workers==1)
    local orphan=uuid();write(B.dir('running')..'/'..orphan..'.json','{}');B.tick()
    local result=J.decode(read(B.dir('responses')..'/'..waiting..'.json'))
    assert(not result.ok and result.error.code=='RECOVERY_REQUIRED' and #workers==1)
    assert(active.photosById[1].raw.rating==0)
    assert(coroutine.resume(workers[1]));assert(coroutine.resume(workers[1]))
    tasks.startAsyncTask=oldStart;X.run=oldRun
end)
test('an orphaned edit permits reads but rejects further writes without replay',function()
    setupMailbox();local orphan=uuid();write(B.dir('running')..'/'..orphan..'.json','{}')
    local readId=enqueue('get_develop_settings',args({photo_id=ref()}))
    local writeId=enqueue('set_rating',args({photo_ids=J.array({ref()}),rating=5}))
    B.tick()
    assert(J.decode(read(B.dir('responses')..'/'..readId..'.json')).ok)
    assert(J.decode(read(B.dir('responses')..'/'..writeId..'.json')).error.code=='RECOVERY_REQUIRED')
    assert(active.photosById[1].raw.rating==0 and exists(B.dir('running')..'/'..orphan..'.json'))
end)
test('companion health check returns response and removes its receipt',function()
    setupMailbox()
    local oldSleep=imports.LrTasks.sleep
    imports.LrTasks.sleep=function()
        for path in File.files(B.dir('native')) do
            local request=J.decode(read(path));assert(request.method=='doctor')
            write(B.dir('native-results')..'/'..request.id..'.json',J.encode({version=1,id=request.id,response={ok=true,result={pid=123}}}))
            os.remove(path)
        end
    end
    assert(B.native('doctor',{},5).pid==123)
    assert(File.files(B.dir('native-results'))()==nil)
    imports.LrTasks.sleep=oldSleep
end)
test('companion health timeout is bounded and removes pending read request',function()
    setupMailbox()
    local oldTime,oldSleep=os.time,imports.LrTasks.sleep
    local now=100;os.time=function()return now end
    imports.LrTasks.sleep=function()now=now+1 end
    rejects(function()B.native('doctor',{},5)end,'COMPANION_TIMEOUT')
    assert(now==105 and File.files(B.dir('native'))()==nil)
    os.time=oldTime;imports.LrTasks.sleep=oldSleep
end)
test('plugin panel switches between check and reconnect and ends its updater',function()
    local tasks=imports.LrTasks
    local oldStart,oldSleep,oldNative=tasks.startAsyncTask,tasks.sleep,B.native
    local queued={}
    tasks.startAsyncTask=function(fn)queued[#queued+1]=coroutine.create(fn)end
    tasks.sleep=function()coroutine.yield()end
    imports.LrView={bind=function(key)return key end}
    B.native=function(method,params,timeout)assert(method=='doctor' and timeout==5);return {pid=123}end
    local provider=require 'PluginInfoProvider'
    local properties={}
    _G.LightroomMCPWorker={running=true,status='idle'}
    provider.startDialog(properties)
    assert(properties.connectionAction=='Check connection' and properties.canCheck==false)
    assert(coroutine.resume(queued[1]))
    assert(properties.serverStatus:find('MCP server running',1,true) and properties.canCheck)
    assert(coroutine.resume(queued[2]))
    _G.LightroomMCPWorker={running=false,status='error',error='Initialization failed'}
    assert(coroutine.resume(queued[2]))
    assert(properties.connectionAction=='Reconnect' and properties.bridgeError=='Initialization failed')
    local factory={checkbox=function(_,v)return v end,static_text=function(_,v)return v end,push_button=function(_,v)return v end}
    local panel=provider.sectionsForTopOfDialog(factory,properties)[1]
    B.native=function()error('No companion response')end
    _G.LightroomMCPWorker={running=true,status='idle'}
    panel[3].action()
    assert(coroutine.resume(queued[3]))
    assert(properties.serverStatus:find('not responding',1,true) and properties.canCheck)
    _G.LightroomMCPWorker={running=true,status='idle'}
    panel[3].action()
    provider.endDialog(properties)
    assert(coroutine.resume(queued[2]))
    assert(coroutine.status(queued[2])=='dead')
    local previous=properties.serverStatus
    assert(coroutine.resume(queued[4]))
    assert(properties.serverStatus==previous,'Closed panel must not receive late results')
    tasks.startAsyncTask=oldStart;tasks.sleep=oldSleep;B.native=oldNative
    _G.LightroomMCPWorker=nil
end)
-- Cooperative SDK fixture: callbacks and worker sleeps share a deterministic clock.
local function previewScheduler(fn)
    local tasks,date=imports.LrTasks,imports.LrDate
    local oldStart,oldSleep,oldTime=tasks.startAsyncTask,tasks.sleep,date.currentTime
    local now,workers,events=0,{},{}
    local main=coroutine.running()
    date.currentTime=function()return now end
    tasks.startAsyncTask=function(work)workers[#workers+1]={thread=coroutine.create(work),wake=now}end
    tasks.sleep=function(seconds)
        if coroutine.running()~=main then return coroutine.yield(seconds) end
        now=now+seconds
        for i=#events,1,-1 do
            if events[i].at<=now then local event=table.remove(events,i);event.fn() end
        end
        for _,worker in ipairs(workers) do
            if coroutine.status(worker.thread)~='dead' and worker.wake<=now then
                local ok,delay=coroutine.resume(worker.thread);assert(ok,delay)
                worker.wake=now+(delay or 0)
            end
        end
    end
    local ok,err=pcall(fn,function(delay,callback)events[#events+1]={at=now+delay,fn=callback}end,function()return now end)
    tasks.startAsyncTask=oldStart;tasks.sleep=oldSleep;date.currentTime=oldTime
    assert(ok,err)
    for _,worker in ipairs(workers) do assert(coroutine.status(worker.thread)=='dead','Preview worker leaked')end
end
for _,delay in ipairs({0,2}) do
    test('comparison retries a thumbnail load error after '..delay..' seconds',function()
        local id=uuid()
        mkdir(require('Bridge').root..'/artifacts/preview-races/'..id)
        local p=active.target
        local original=p.requestJpegThumbnail
        lastExport=nil
        previewScheduler(function(schedule,now)
            function p:requestJpegThumbnail(w,h,callback)
                if w==960 then
                    if delay==0 then callback(nil,'error loading thumb')
                    else schedule(delay,function()callback(nil,'error loading thumb')end) end
                else
                    assert(w==256 and h==256)
                    schedule(4,function()original(self,w,h,callback)end)
                end
                return {}
            end
            local result=X.run('_comparison_preview',args({photo_id=ref(),size=960}),{operation_id=id,check_cancel=function()end})
            local first,second=result.thumbnail_attempts[1],result.thumbnail_attempts[2]
            assert(#result.thumbnail_attempts==2 and first.requested_edge==960 and first.rejection=='sdk_error')
            assert(second.requested_edge==256 and not second.rejection)
            assert(now()>=delay+4 and now()<delay+4.2)
            assert(result.source=='thumbnail' and result.freshness=='unverified' and lastExport==nil)
        end)
    end)
end
test('thumbnail load error retry shares the original deadline',function()
    local probes=0
    previewScheduler(function(schedule,now)
        function active.target:requestJpegThumbnail(w,h,callback)
            probes=probes+1
            if probes==1 then schedule(8,function()callback(nil,'error loading thumb')end)
            else assert(w==256) end
            return {}
        end
        rejects(function()call('get_photo_preview',{photo_id=ref(),size=960})end,'PREVIEW_TIMEOUT')
        assert(probes==2 and now()>=10 and now()<10.2)
    end)
end)
test('failed small retry keeps waiting for a filesystem candidate',function()
    local id=uuid()
    local folder=require('Bridge').root..'/artifacts/preview-races/'..id
    mkdir(folder)
    local p=active.target
    p.raw.lastEditTime=123
    local original=p.requestJpegThumbnail
    local probes=0
    previewScheduler(function(schedule,now)
        function p:requestJpegThumbnail(w,h,callback)
            probes=probes+1
            callback(nil,'error loading thumb')
            return {}
        end
        schedule(6,function()
            original(p,256,256,function(bytes)
                write(folder..'/1.jpg',bytes)
                write(folder..'/1.json',J.encode({photo_ref=ref(),last_edit_time=123,width=200,height=100,cache={kind='lightroom_filesystem'}}))
            end)
        end)
        local result=X.run('_comparison_preview',args({photo_id=ref(),size=960}),{operation_id=id,check_cancel=function()end})
        assert(probes==2 and now()>=6 and now()<6.2)
        assert(result.source=='cache' and result.freshness=='unverified')
        assert(result.thumbnail_attempts[2].cache_won)
    end)
end)
local function sheetFixture(ids,mode)
    setupMailbox();local sheet,request=uuid(),uuid()
    local folder=B.root..'/artifacts/contact-sheets/'..sheet..'/'..request;File.createAllDirectories(folder)
    local refs={};for _,id in ipairs(ids) do
        if not active.photosById[id] then active.photosById[id]=photo(id,temp..'/raw-'..id..'.dng')end
        refs[#refs+1]=ref(id)
    end
    return args({sheet_id=sheet,request_id=request,photo_refs=refs,preview_mode=mode}),folder
end
test('cache metadata resolves exact copies without requesting pixels',function()
    function active.target:requestJpegThumbnail()error('Must not render')end
    local info=require('IO').cacheInfo(args({photo_refs={ref(),C.identity(active)..':99999'}}))
    assert(info.catalog_id==C.identity(active) and info.cells[1].photo_ref==ref() and info.cells[2].error)
    assert(#require('IO').cacheInfo(args({photo_refs={}})).cells==0)
end)
test('sheet validates per-operation cache candidates and falls back for stale cells',function()
    local a,folder=sheetFixture({1,2},'auto');local probes=0
    local race=B.root..'/artifacts/preview-races/'..a.request_id;File.createAllDirectories(race)
    local original=active.photosById[2].requestJpegThumbnail
    local jpeg;original(active.photosById[2],512,512,function(bytes)jpeg=bytes end)
    for index=1,2 do
        active.photosById[index].raw.lastEditTime=10
        write(race..'/'..index..'.jpg',jpeg)
        write(race..'/'..index..'.json',J.encode({photo_ref=ref(index),last_edit_time=index==1 and 10 or 9,width=200,height=100,cache={digest='observed'}}))
    end
    active.photosById[1].requestJpegThumbnail=function()error('Cached photo must not request pixels')end
    active.photosById[2].requestJpegThumbnail=function(self,w,h,cb)probes=probes+1;return original(self,w,h,cb)end
    previewScheduler(function()
        local r=require('IO').sheetThumbnails(a,{operation_id=a.request_id,check_cancel=function()end})
        assert(r.cells[1].source=='cache' and r.cells[1].freshness=='unverified')
        assert(r.cells[2].source=='thumbnail' and probes==1)
        assert(read(folder..'/1.jpg')==jpeg and read(folder..'/2.jpg')==jpeg)
    end)
end)
test('sheet scene facts use one batch read and only when requested',function()
    local a=sheetFixture({1,2},'auto');local reads=0;local raw=active.batchGetRawMetadata
    function active:batchGetRawMetadata(p,k)reads=reads+1;return raw(self,p,k)end
    local p1,p2=active.photosById[1],active.photosById[2]
    p1.raw.dateTimeOriginal=1000;p1.raw.isoSpeedRating=400;p1.raw.shutterSpeed=.01;p1.raw.aperture=2.8;p1.raw.cameraModel='Z 6';p1.raw.editCount=3
    p2.raw.editCount=0
    previewScheduler(function()
        local r=require('IO').sheetThumbnails(a)
        assert(r.cells[1].facts==nil)
        local plain=reads;local before=reads;a.facts=true
        r=require('IO').sheetThumbnails(a)
        local f=r.cells[1].facts
        assert(f.t==1000 and f.iso==400 and f.ss==.01 and f.f==2.8 and f.cam=='Z 6' and f.ed==true)
        assert(r.cells[2].facts.ed==false and r.cells[2].facts.cam==nil)
        assert(reads-before==plain+1)
    end)
    active.batchGetRawMetadata=raw
end)
test('fresh sheet rejects unsupported guarantee without exporting',function()
    local a=sheetFixture({1},'fresh');lastExport=nil
    rejects(function()require('IO').sheetThumbnails(a)end,'FRESH_PREVIEW_UNAVAILABLE')
    assert(lastExport==nil)
end)

test('sheet callbacks get a bounded opportunity and ready workers do not wait for a slow cell',function()
    local a=sheetFixture({1,2,3,4,5,6,7,8},'auto');lastExport=nil
    previewScheduler(function(schedule,now)
        local original=active.target.requestJpegThumbnail;local started={};local pending,peak=0,0
        for id,p in pairs(active.photosById) do
            function p:requestJpegThumbnail(w,h,callback)
                started[id]=now();pending=pending+1;peak=math.max(peak,pending)
                schedule(id==1 and .8 or .05,function()pending=pending-1;original(self,w,h,callback)end)
                return {}
            end
        end
        local r=require('IO').sheetThumbnails(a)
        assert(started[5]<.8 and peak==5 and now()<1.1 and lastExport==nil)
        for i,cell in ipairs(r.cells) do
            assert(cell.status=='ok' and cell.source=='thumbnail' and cell.freshness=='unverified' and cell.photo_ref==a.photo_refs[i])
        end
    end)
end)
test('sheet retains callbacks for eight seconds with no retries or exports',function()
    local a=sheetFixture({1,2,3,4,5},'auto');local probes={};lastExport=nil
    previewScheduler(function(schedule,now)
        local original=active.target.requestJpegThumbnail
        for id,p in pairs(active.photosById)do
            function p:requestJpegThumbnail(w,h,cb)
                probes[id]=(probes[id] or 0)+1
                schedule(id<=4 and 8 or .05,function()original(self,w,h,cb)end);return {}
            end
        end
        local r=require('IO').sheetThumbnails(a)
        assert(now()>=8 and now()<8.5 and lastExport==nil)
        for id,c in ipairs(r.cells)do assert(c.status=='ok' and c.source=='thumbnail' and probes[id]==1)end
    end)
end)
test('sheet gives admitted requests ten seconds and retains successful cells',function()
    local a=sheetFixture({1,2,3,4,5,6},'auto');lastExport=nil
    previewScheduler(function(schedule,now)
        local original=active.target.requestJpegThumbnail
        for id,p in pairs(active.photosById)do
            function p:requestJpegThumbnail(w,h,cb)
                if id==1 then return original(self,w,h,cb)end
                return {}
            end
        end
        local r=require('IO').sheetThumbnails(a)
        assert(now()>=10 and now()<10.2 and lastExport==nil and r.cells[1].status=='ok')
        for i=2,6 do assert(r.cells[i].status=='failed' and r.cells[i].error:find('PREVIEW_TIMEOUT',1,true))end
    end)
end)

test('queued sheet cells get full waits and no more than five requests overlap',function()
    local a=sheetFixture({1,2,3,4,5,6,7,8,9,10},'auto');lastExport=nil
    previewScheduler(function(schedule,now)
        local original=active.target.requestJpegThumbnail;local pending,peak=0,0;local started={}
        for id,p in pairs(active.photosById)do
            function p:requestJpegThumbnail(w,h,cb)
                started[id]=now();pending=pending+1;peak=math.max(peak,pending)
                schedule(8,function()pending=pending-1;original(self,w,h,cb)end);return {}
            end
        end
        local r=require('IO').sheetThumbnails(a)
        assert(peak==5 and pending==0 and started[6]>=8 and now()>=16 and now()<16.5 and lastExport==nil)
        for _,cell in ipairs(r.cells)do assert(cell.status=='ok')end
    end)
end)
test('concurrent contact sheets share the five-request cap',function()
    local a=sheetFixture({1,2,3,4,5},'auto')
    local b=sheetFixture({6,7,8,9,10},'auto');lastExport=nil
    previewScheduler(function(schedule,now)
        local original=active.target.requestJpegThumbnail;local pending,peak=0,0;local results={}
        for _,p in pairs(active.photosById)do
            function p:requestJpegThumbnail(w,h,cb)
                pending=pending+1;peak=math.max(peak,pending)
                schedule(2,function()pending=pending-1;original(self,w,h,cb)end);return {}
            end
        end
        imports.LrTasks.startAsyncTask(function()results[1]=require('IO').sheetThumbnails(a)end)
        imports.LrTasks.startAsyncTask(function()results[2]=require('IO').sheetThumbnails(b)end)
        while not results[1] or not results[2]do imports.LrTasks.sleep(.01)end
        assert(peak==5 and pending==0 and now()>=4 and now()<4.5 and lastExport==nil)
        for _,result in ipairs(results)do for _,cell in ipairs(result.cells)do assert(cell.status=='ok')end end
    end)
end)
test('sheet cancellation drains workers without rendering or publishing remaining cells',function()
    local a,folder=sheetFixture({1,2,3,4,5},'auto');lastExport=nil
    previewScheduler(function(schedule,now)
        local cancelled=false;local probes=0
        for _,p in pairs(active.photosById) do
            function p:requestJpegThumbnail()probes=probes+1;cancelled=true;return {}end
        end
        rejects(function()require('IO').sheetThumbnails(a,{check_cancel=function()if cancelled then U.fail('CANCELLED','test')end end})end,'CANCELLED')
        assert(probes==1 and lastExport==nil and not exists(folder..'/1.jpg'))
    end)
end)
test('contact sheet preserves exact cell order and failed thumbnails',function()
    setupMailbox();local sheet,request=uuid(),uuid()
    local folder=B.root..'/artifacts/contact-sheets/'..sheet..'/'..request;File.createAllDirectories(folder)
    local IO=require 'IO'
    rejects(function()IO.sheetMembers(args({use_selection=true,photo_refs={ref(1)}}))end,'INVALID_ARGUMENT')
    local members=IO.sheetMembers(args({photo_refs={ref(3),ref(1)}}));assert(members.photo_refs[1]==ref(3))
    active.photosById[1].requestJpegThumbnail=function(_,w,h,callback)callback(nil,'Unavailable')end
    local result=IO.sheetThumbnails(args({sheet_id=sheet,request_id=request,photo_refs=members.photo_refs,preview_mode='fast'}))
    assert(#result.cells==2 and result.cells[1].photo_ref==ref(3) and result.cells[1].status=='ok')
    assert(result.cells[2].photo_ref==ref(1) and result.cells[2].status=='failed')
    assert(exists(folder..'/1.jpg') and not exists(folder..'/2.jpg'))
end)
test('contact sheets preserve partial success without export fallback',function()
    local a,folder=sheetFixture({1,3},'auto');lastExport=nil
    active.photosById[1].requestJpegThumbnail=function(_,w,h,cb)cb(nil,'unavailable');return {}end
    local r=require('IO').sheetThumbnails(a)
    assert(r.cells[1].status=='failed' and r.cells[2].status=='ok' and lastExport==nil)
    assert(not exists(folder..'/1.jpg') and exists(folder..'/2.jpg'))
end)
test('filesystem candidate wins against pending SDK request and keeps provenance',function()
    local a=sheetFixture({1},'auto');local id=a.request_id
    local folder=B.root..'/artifacts/preview-races/'..id;mkdir(folder)
    local p=active.target;p.raw.lastEditTime=123
    local original=p.requestJpegThumbnail;local probes=0;lastExport=nil
    previewScheduler(function(schedule,now)
        function p:requestJpegThumbnail(w,h,cb)
            probes=probes+1
            schedule(9,function()original(self,w,h,cb)end);return {}
        end
        schedule(6,function()
            original(p,512,512,function(bytes)
                write(folder..'/1.jpg',bytes)
                write(folder..'/1.json',J.encode({photo_ref=ref(),last_edit_time=123,width=200,height=100,cache={kind='lightroom_filesystem'}}))
            end)
        end)
        local r=require('IO').sheetThumbnails(a,{operation_id=id,check_cancel=function()end})
        assert(now()>=6 and now()<6.2 and probes==1 and lastExport==nil)
        assert(r.cells[1].source=='cache' and r.cells[1].freshness=='unverified' and r.cells[1].cache.kind=='lightroom_filesystem')
    end)
end)
test('filesystem candidate rejects wrong copy or changed edit before SDK wins',function()
    local a=sheetFixture({1},'auto');local folder=B.root..'/artifacts/preview-races/'..a.request_id;mkdir(folder)
    local p=active.target;p.raw.lastEditTime=123;local original=p.requestJpegThumbnail
    original(p,512,512,function(bytes)write(folder..'/1.jpg',bytes)end)
    write(folder..'/1.json',J.encode({photo_ref=ref(3),last_edit_time=123,width=200,height=100,cache={}}))
    previewScheduler(function(schedule,now)
        function p:requestJpegThumbnail(w,h,cb)schedule(7,function()original(self,w,h,cb)end);return {}end
        schedule(2,function()write(folder..'/1.json',J.encode({photo_ref=ref(),last_edit_time=122,width=200,height=100,cache={}}))end)
        local r=require('IO').sheetThumbnails(a,{operation_id=a.request_id,check_cancel=function()end})
        assert(now()>=7 and r.cells[1].source=='thumbnail')
    end)
end)

test('stream failure leaves no published or temporary metadata file',function()
    local path=temp..'/failed-stream.json'
    rejects(function()U.atomicStream(path,function(write)write('{');error('disk simulation')end)end,'disk simulation')
    assert(not exists(path))
    for entry in File.files(temp) do assert(not entry:find('failed-stream.json',1,true)) end
end)
test('failed durable checkpoint retains running claim and recovery barrier',function()
    setupMailbox();local original=U.atomic
    U.atomic=function(path,...)if path:find('.chunk-',1,true) then error('disk full')end;return original(path,...)end
    local id=enqueue('set_develop_settings',args({photo_id=ref(),settings={Exposure2012=1}}))
    rejects(B.tick,'RECEIPT_FAILED');U.atomic=original
    assert(exists(B.dir('running')..'/'..id..'.json') and not exists(B.dir('responses')..'/'..id..'.json'))
    assert(active.photosById[1].settings.Exposure2012==0 and #active.photosById[1].snapshots==0)
end)
test('new Color Grading, B&W, Calibration and lens keys validate, write and read back',function()
    local settings={ColorGradeBlending=60,ColorGradeGlobalHue=200,ColorGradeGlobalSat=5,ColorGradeGlobalLum=-3,ColorGradeMidtoneHue=30,ColorGradeMidtoneSat=8,ColorGradeMidtoneLum=2,
        ColorGradeShadowLum=-10,ColorGradeHighlightLum=6,SplitToningShadowHue=215,SplitToningShadowSaturation=18,SplitToningHighlightHue=45,SplitToningHighlightSaturation=12,SplitToningBalance=-20,
        ConvertToGrayscale=true,GrayMixerRed=10,GrayMixerOrange=-5,GrayMixerYellow=0,GrayMixerGreen=-30,GrayMixerAqua=4,GrayMixerBlue=-40,GrayMixerPurple=3,GrayMixerMagenta=1,
        ShadowTint=-4,RedHue=6,RedSaturation=10,GreenHue=-8,GreenSaturation=5,BlueHue=-12,BlueSaturation=20,
        DefringePurpleAmount=2,DefringePurpleHueLo=30,DefringePurpleHueHi=70,DefringeGreenAmount=1,DefringeGreenHueLo=40,DefringeGreenHueHi=60,AutoLateralCA=1,
        VignetteAmount=15,VignetteMidpoint=50,LensProfileDistortionScale=100,LensProfileVignettingScale=120,PerspectiveX=-5,PerspectiveY=3,PostCropVignetteHighlightContrast=40}
    local r=call('set_develop_settings',{photo_id=ref(),settings=settings,snapshot=false})
    local row=outcome(r,ref());assert(row.status=='applied',tostring(row.error))
    for k,v in pairs(settings) do assert(active.photosById[1].settings[k]==v,k) end
    assert(row.changed.ConvertToGrayscale==true and row.changed.ColorGradeGlobalHue==200)
    local history=active.photosById[1].history;assert(history[#history]=='Lightroom MCP: lens and geometry, color grading and more',history[#history])
    rejects(function()call('set_develop_settings',{photo_id=ref(),settings={ColorGradeGlobalHue=361}})end,'settings.ColorGradeGlobalHue must be number 0..360')
    rejects(function()call('set_develop_settings',{photo_id=ref(),settings={GrayMixerBlue=-101}})end,'GrayMixerBlue must be number -100..100')
    rejects(function()call('set_develop_settings',{photo_id=ref(),settings={DefringePurpleHueLo=20}})end,'DefringePurpleHueLo must be number 30..60')
    rejects(function()call('set_develop_settings',{photo_id=ref(),settings={AutoLateralCA=.5}})end,'AutoLateralCA must be integer 0..1')
    rejects(function()call('set_develop_settings',{photo_id=ref(),settings={DefringeGreenHueLo=50,DefringeGreenHueHi=50}})end,'INVALID_DEFRINGE')
    call('set_develop_settings',{photo_id=ref(),settings={DefringePurpleHueHi=45},snapshot=false})
    rejects(function()call('set_develop_settings',{photo_id=ref(),settings={DefringePurpleHueLo=50}})end,'INVALID_DEFRINGE')
end)
test('history step names describe what changed',function()
    local D=require 'Develop'
    assert(D.historyName({Exposure2012=1,Temperature=5000})=='Lightroom MCP: tone and color')
    assert(D.historyName({SplitToningShadowHue=200})=='Lightroom MCP: color grading')
    assert(D.historyName({GrainAmount=10})=='Lightroom MCP: effects')
    call('set_develop_settings',{photo_id=ref(),settings={Exposure2012=.5,Vibrance=5}})
    local h=active.photosById[1].history;assert(h[#h]=='Lightroom MCP: tone and color',h[#h])
    call('copy_develop_settings',{source_id=ref(1),target_ids=J.array({ref(3)}),settings=J.array({'Exposure2012'}),snapshot=false})
    h=active.photosById[3].history;assert(h[#h]=='Lightroom MCP: copy tone',h[#h])
end)
test('copy scopes and preset effects classify the new keys',function()
    local p=active.photosById[1]
    for k,v in pairs({SplitToningShadowHue=210,GrayMixerBlue=-20,RedHue=8,PerspectiveX=4,DefringePurpleAmount=3,VignetteAmount=-10}) do p.settings[k]=v end
    local r=call('copy_develop_settings',{source_id=ref(1),target_ids=J.array({ref(3)}),settings=J.array({'SplitToningShadowHue','GrayMixerBlue','RedHue'}),snapshot=false})
    local t=active.photosById[3].settings
    assert(outcome(r,ref(3)).status=='applied' and t.SplitToningShadowHue==210 and t.GrayMixerBlue==-20 and t.RedHue==8 and t.PerspectiveX==nil and t.VignetteAmount==nil)
    local E=require 'PresetEffects'
    local f=E.summarize({SplitToningShadowHue=1,ColorGradeBlending=50,GrayMixerRed=1,RedHue=1,ShadowTint=1,PerspectiveX=1,DefringeGreenAmount=1,AutoLateralCA=1,VignetteAmount=1,LensProfileDistortionScale=100,PostCropVignetteAmount=-5}).families
    assert(#f.color_grading==2 and #f.black_white_mix==1 and #f.calibration==2 and #f.geometry_optics==5 and #f.texture_detail==1)
end)
test('auto adjustments flatten Auto without changing selection and report readback',function()
    moduleName='library';local before=active.target;local selected=#active.selected
    local r=call('apply_auto_adjustments',{photo_ids=J.array({ref(1),ref(3)}),tone=true,white_balance=true,snapshot=false,detail=true})
    assert(r.updated==2 and r.history_name=='Lightroom MCP: auto tone and white balance')
    assert(#r.results==1,'identical outcomes share one entry')
    for _,id in ipairs({1,3}) do
        local row=outcome(r,ref(id));local p=active.photosById[id]
        assert(row.status=='applied' and row.changed.WhiteBalance=='Auto' and row.changed.Temperature==4850 and row.changed.Exposure2012==.35)
        assert(p.history[#p.history]=='Lightroom MCP: auto tone and white balance')
    end
    assert(active.target==before and #active.selected==selected and moduleName=='library')
    r=call('apply_auto_adjustments',{photo_id=ref(1),white_balance=true,snapshot=false})
    local row=outcome(r,ref(1));assert(row.status=='applied' and row.message and next(row.changed)==nil)
    rejects(function()call('apply_auto_adjustments',{photo_id=ref(1),tone=false,white_balance=false})end,'INVALID_ARGUMENT')
    rejects(function()call('apply_auto_adjustments',{photo_id=ref(1)})end,'INVALID_ARGUMENT')
    rejects(function()call('apply_auto_adjustments',{photo_id=ref(1),photo_ids=J.array({ref(3)}),tone=true})end,'INVALID_ARGUMENT')
end)
test('snapshots can be listed, applied with readback and preconditions, and deleted with confirmation',function()
    local p=active.photosById[1]
    local created=call('create_snapshot',{photo_id=ref(),name='Before'})
    assert(created.snapshot_id)
    call('set_develop_settings',{photo_id=ref(),settings={Exposure2012=1.5},snapshot=false})
    local listed=call('list_snapshots',{photo_id=ref()})
    assert(#listed.snapshots==1 and listed.snapshots[1].snapshot_id==created.snapshot_id and listed.snapshots[1].name==created.name and listed.snapshots[1].sdk_id==nil)
    rejects(function()call('apply_snapshot',{photo_id=ref(),snapshot_id=created.snapshot_id,expected_settings={Exposure2012=0}})end,'STALE_EDIT')
    assert(p.settings.Exposure2012==1.5)
    rejects(function()call('apply_snapshot',{photo_id=ref(),snapshot_id='missing'})end,'SNAPSHOT_NOT_FOUND')
    local r=call('apply_snapshot',{photo_id=ref(),snapshot_id=created.snapshot_id,expected_settings={Exposure2012=1.5},snapshot=true})
    local row=outcome(r,ref());assert(row.status=='applied' and row.changed.Exposure2012==0 and p.settings.Exposure2012==0)
    assert(r.snapshots[ref()] and #p.snapshots==2 and r.snapshot==nil)
    rejects(function()call('delete_snapshot',{photo_id=ref(),snapshot_id=created.snapshot_id})end,'required')
    rejects(function()call('delete_snapshot',{photo_id=ref(),snapshot_id=created.snapshot_id,confirm=false})end,'not an allowed value')
    local d=call('delete_snapshot',{photo_id=ref(),snapshot_id=created.snapshot_id,confirm=true})
    assert(d.deleted.snapshot_id==created.snapshot_id and #d.snapshots==1 and #p.snapshots==1)
    p.ignoreDelete=true
    rejects(function()call('delete_snapshot',{photo_id=ref(),snapshot_id=d.snapshots[1].snapshot_id,confirm=true})end,'DELETE_UNVERIFIED')
    local _,resources=X.prepare('apply_snapshot',args({photo_id=ref(),snapshot_id='x'}))
    assert(resources.write and not resources.global)
end)
test('single-photo Develop writes skip the redundant prepared checkpoint only without snapshots',function()
    local phases={}
    local function run(extra)phases={};X.run('set_develop_settings',args(extra),{check_cancel=function()end,checkpoint=function(_,phase)phases[#phases+1]=phase end})return table.concat(phases,',') end
    assert(run({photo_id=ref(),settings={Exposure2012=.3},snapshot=false})=='applying,completed')
    assert(run({photo_id=ref(),settings={Exposure2012=.4},snapshot=true})=='prepared,applying,completed')
    local failing=function(_,phase)if phase=='applying' then error('disk full')end end
    rejects(function()X.run('set_develop_settings',args({photo_id=ref(),settings={Exposure2012=2},snapshot=false}),{check_cancel=function()end,checkpoint=failing})end,'disk full')
    assert(active.photosById[1].settings.Exposure2012==.4)
end)
test('search filters build one SDK descriptor and fall back only for virtual copy, aperture and shutter',function()
    local r=call('search_photos',{camera='Z 6',lens='24-70',iso={min=100,max=800},focal_length={max=50},min_rating=3,flag='reject',color_label='none',edited=false,file_type='jpeg',text='harbour'})
    local d=active.lastSearch.searchDesc;local by={}
    for _,x in ipairs(d) do by[(x.criteria or 'text')..(x.operation or '')]=x end
    assert(d.combine=='intersect' and by['camera'..'all'].value=='Z 6' and by.lensall.value=='24-70' and by['isoSpeedRating>='].value==100 and by['isoSpeedRating<='].value==800)
    assert(by['focalLength<='].value==50 and not by['focalLength>='] and by['rating>='].value==3 and by['pick=='].value==-1 and by['labelColor=='].value=='none')
    assert(by.hasAdjustmentsisFalse and by['fileFormat=='].value=='JPG' and by.text.combine=='union' and #by.text==3 and r.total==3)
    rejects(function()call('search_photos',{flag='maybe'})end,'not an allowed value')
    rejects(function()call('search_photos',{file_type='gif'})end,'not an allowed value')
    rejects(function()call('search_photos',{iso={min=800,max=100}})end,'INVALID_RANGE')
    rejects(function()call('search_photos',{iso={}})end,'is empty')
    rejects(function()call('search_photos',{include_subfolders=true,rating=1})end,'INVALID_ARGUMENT')
    active.photosById[3].raw.aperture=2.8;active.photosById[1].raw.aperture=8
    function active:findPhotos()error('Descriptor must not run for metadata-only filters')end
    local v=call('search_photos',{virtual_copy=true});assert(v.total==1 and v.photos[1].photo_ref==ref(2))
    local ap=call('search_photos',{aperture={max=4},virtual_copy=false});assert(ap.total==1 and ap.photos[1].photo_ref==ref(3))
    rejects(function()call('search_photos',{query_id=ap.query_id,camera='X'})end,'INVALID_ARGUMENT')
end)
local function folder(path,photos,children)
    local f={path=path,photos=photos or {},children=children or {}}
    function f:getPath()return self.path end
    function f:getName()return self.path:match('[^/]+$')end
    function f:getChildren()return self.children end
    function f:getPhotos(deep)local out={};for _,p in ipairs(self.photos)do out[#out+1]=p end
        if deep then for _,child in ipairs(self.children)do for _,p in ipairs(child:getPhotos(true))do out[#out+1]=p end end end;return out end
    return f
end
test('folder tree pages with depth limit and folder and collection search use exact membership',function()
    local p=active.photosById
    local leaf=folder('/Photos/2026/Trip',{p[3]});local year=folder('/Photos/2026',{p[2]},{leaf});local root=folder('/Photos',{p[1]},{year})
    local byPath={['/Photos']=root,['/Photos/2026']=year,['/Photos/2026/Trip']=leaf}
    function active:getFolders()return {root}end
    function active:getFolderByPath(path)return byPath[path]end
    local t=call('list_folders',{})
    assert(t.total==2 and t.folders[1].path=='/Photos' and t.folders[1].photo_count==1 and t.folders[2].child_count==1 and t.folders[2].parent=='/Photos')
    local deep=call('list_folders',{depth=5,limit=1,offset=2});assert(deep.total==3 and deep.folders[1].path=='/Photos/2026/Trip' and deep.folders[1].depth==3)
    assert(call('list_folders',{parent='/Photos/2026'}).folders[1].path=='/Photos/2026/Trip')
    rejects(function()call('list_folders',{parent='/Missing'})end,'FOLDER_NOT_FOUND')
    function active:findPhotos()return {p[1],p[2],p[3]}end
    assert(call('search_photos',{folder='/Photos/2026'}).total==1)
    assert(call('search_photos',{folder='/Photos/2026',include_subfolders=true,rating=0}).total==2)
    rejects(function()call('search_photos',{folder='/Missing'})end,'FOLDER_NOT_FOUND')
    local smart=collection('Best','smart');smart.localIdentifier=77;smart.photos={p[3]}
    function smart:getSearchDescription()return {combine='intersect',{criteria='rating',operation='>=',value=4}}end
    local regular=collection('Plain','collection');regular.localIdentifier=78
    function regular:getSearchDescription()error('This function can only be called by a smart collection')end
    active.collections={smart,regular}
    local listed=call('list_collections',{include_smart_rules=true})
    assert(listed.collections[1].id=='77' and listed.collections[1].smart and listed.collections[1].search_description[1].criteria=='rating')
    assert(listed.collections[2].search_description==nil and not listed.collections[2].smart)
    assert(call('list_collections',{}).collections[1].search_description==nil)
    local s=call('search_photos',{collection_id='77',folder='/Photos',include_subfolders=true});assert(s.total==1 and s.photos[1].photo_ref==ref(3))
    rejects(function()call('search_photos',{collection_id='999'})end,'COLLECTION_NOT_FOUND')
    assert(call('get_collection_photos',{collection_name='Best'}).photos[1].photo_ref==ref(3))
end)
test('create_collection can create a set inside a named parent set',function()
    local r=call('create_collection',{name='2026',parent='Travel',kind='set'})
    assert(r.kind=='set' and r.path=='Travel/2026' and #active.sets[1].sets==1 and #active.sets[1].sets[1].collections==0)
    local c=call('create_collection',{name='Lisbon',parent='Travel/2026'});assert(c.kind=='collection' and #active.sets[1].sets[1].collections==1)
    rejects(function()call('create_collection',{name='2026',parent='Travel',kind='set'})end,'COLLECTION_EXISTS')
end)
test('virtual copies select briefly and restore source, selection and active photo',function()
    local p=active.photosById;local made=0
    active.sources={'folder-A'};active.kAllPhotos='all'
    function active:getActiveSources()return self.sources end
    function active:getFolderByPath(path)return {folder=path}end
    local loading=0;local oldSources=active.setActiveSources
    -- A newly shown source ignores the first selection requests while it loads.
    function active:setActiveSources(sources)self.sources=sources;loading=2 end
    function active:setSelectedPhotos(target,others)
        if loading>0 then loading=loading-1;return end
        -- Photo 3 is outside the current source until its folder is shown.
        local ok=true;for _,x in ipairs(others)do if x==p[3] and self.sources[1]=='folder-A' then ok=false end end
        if ok then self.target=target;self.selected=others end
    end
    function active:createVirtualCopies(name)
        assert(not currentWrite,'createVirtualCopies must run outside a write gate')
        local out={};for _,src in ipairs(self.selected)do made=made+1;local id=200+made;local copy=photo(id,src.raw.path);copy.raw.isVirtualCopy=true;copy.raw.masterPhoto=src.raw.masterPhoto or src;copy.formatted.copyName=name;self.photosById[id]=copy;out[#out+1]=copy end;return out
    end
    local r=call('create_virtual_copy',{photo_ids=J.array({ref(1),ref(3)}),copy_name='Warm'})
    assert(r.created==2 and r.selection_restored and r.copies[1].master_ref==ref(1) and r.copies[2].master_ref==ref(3) and r.copies[1].copy_name=='Warm')
    assert(active.sources[1]=='folder-A' and active.target==p[1] and #active.selected==2 and active.selected[2]==p[2])
    local none=false;imports.LrSelection={selectNone=function()none=true;active.target=nil;active.selected={}end}
    active.target=nil;active.selected={}
    local again=call('create_virtual_copy',{photo_ids=J.array({ref(1)})});assert(again.created==1 and none and active.target==nil)
    function active:createVirtualCopies()error('simulated failure')end
    active.target=p[2];active.selected={p[2]}
    rejects(function()call('create_virtual_copy',{photo_ids=J.array({ref(1)})})end,'simulated failure')
    assert(active.target==p[2] and active.selected[1]==p[2])
    local _,resources=X.prepare('create_virtual_copy',args({photo_ids=J.array({ref(1)})}));assert(resources.write and resources.global)
    active.setActiveSources=oldSources
end)
test('preview benchmark times SDK callbacks without a cache race or selection change',function()
    local date,tasks=imports.LrDate,imports.LrTasks;local oldTime,oldSleep=date.currentTime,tasks.sleep
    local now,pending=0,nil
    date.currentTime=function()return now end
    tasks.sleep=function(seconds)now=now+seconds;if pending and now>=.5 then local cb=pending;pending=nil;cb('\255\216\255\192\0\11\8\0\171\1\0\1\1\17\0\255\217')end end
    local big='\255\216\255\192\0\11\8\15\160\23\112\1\1\17\0\255\217'
    local p1,p2=active.photosById[1],active.photosById[2];local held={}
    function p1:requestJpegThumbnail(w,h,cb)now=now+.1;cb(big);pending=cb;local r={};held[#held+1]=r;return r end
    function p2:requestJpegThumbnail(w,h,cb)cb(nil,'error loading thumb');return {}end
    p1.raw.lastEditTime=123
    local before,target=#active.selected,active.target
    local r=X.run('_benchmark_previews',args({edges={256}}),{check_cancel=function()end})
    assert(#r.photos==2 and r.selected==2 and active.target==target and #active.selected==before)
    local a=r.photos[1];local s=a.sdk[1]
    assert(a.file_format=='RAW' and a.width==4000 and a.last_edit_time==123 and a.has_adjustments==J.null)
    assert(s.requested_edge==256 and s.first_callback_ms==100 and s.callback_count==2 and s.width==6000 and s.height==4000 and s.bytes==#big)
    assert(s.callbacks[2].width==256 and s.callbacks[2].height==171 and s.error==nil and s.request_returned)
    assert(now>2 and now<2.3,'each photo listens about one second after its first callback')
    local e=r.photos[2].sdk[1];assert(e.callback_count==1 and e.error=='error loading thumb' and e.width==nil)
    assert(r.photos[1].image==nil and r.photos[1].sdk[1].callbacks[1].data==nil)
    -- Limit caps photos; edges run one request at a time per photo.
    local edges={}
    function p1:requestJpegThumbnail(w,h,cb)edges[#edges+1]=w;cb(big);return {}end
    r=X.run('_benchmark_previews',args({limit=1}))
    assert(#r.photos==1 and table.concat(edges,',')=='256,512,1024,2048')
    date.currentTime=oldTime;tasks.sleep=oldSleep
end)
test('preview benchmark records a missing callback after fifteen seconds and honours cancellation',function()
    local date,tasks=imports.LrDate,imports.LrTasks;local oldTime,oldSleep=date.currentTime,tasks.sleep
    local now,late=0,nil
    date.currentTime=function()return now end;tasks.sleep=function(seconds)now=now+seconds end
    local p1=active.photosById[1]
    function p1:requestJpegThumbnail(w,h,cb)late=cb;return {}end
    local r=X.run('_benchmark_previews',args({limit=1,edges={512}}),{check_cancel=function()end})
    local s=r.photos[1].sdk[1]
    assert(now>=15 and now<15.1 and s.callback_count==0 and s.first_callback_ms==J.null and s.error:find('no callback',1,true))
    late('\255\216');assert(s.callback_count==0 and #s.callbacks==0,'late callbacks are ignored')
    local checks=0
    rejects(function()X.run('_benchmark_previews',args({limit=1,edges={512}}),{check_cancel=function()checks=checks+1;if checks>3 then error('CANCELLED') end end})end,'CANCELLED')
    assert(now<45)
    tasks.sleep=oldSleep;date.currentTime=oldTime
    active.target=nil
    rejects(function()X.run('_benchmark_previews',args())end,'NO_SELECTION')
    rejects(function()X.run('_benchmark_previews',args({limit=51}))end)
    local _,resources=X.prepare('_benchmark_previews',args());assert(not resources.write and resources.global)
end)
test('after-edit benchmark nudges exposure, requests once in phase B and restores the exact value',function()
    local date,tasks=imports.LrDate,imports.LrTasks;local oldTime,oldSleep=date.currentTime,tasks.sleep
    local now=0;date.currentTime=function()return now end;tasks.sleep=function(s)now=now+s end
    local p=active.target;p.settings.Exposure2012=.37;p.raw.fileSize=90000000;local seen,requests={},0
    local apply=p.applyDevelopSettings
    function p:applyDevelopSettings(s,h,f)seen[#seen+1]=s.Exposure2012;assert(h=='Lightroom MCP: benchmark');return apply(self,s,h,f)end
    function p:requestJpegThumbnail(w,h,cb)requests=requests+1;assert(w==512 and h==512);now=now+2;cb('\255\216\255\192\0\11\8\1\85\2\0\1\1\17\0\255\217');return {}end
    local info=X.run('_benchmark_after_edit',args({phase='info'}))
    assert(info.file_size==90000000 and info.file_format=='RAW' and #seen==0)
    local a=X.run('_benchmark_after_edit',args({phase='A',wait_seconds=10}),{check_cancel=function()end})
    assert(requests==0 and a.restored and a.callbacks==nil and now>=10 and p.settings.Exposure2012==.37)
    local b=X.run('_benchmark_after_edit',args({phase='B',wait_seconds=30}),{check_cancel=function()end})
    assert(requests==1 and b.restored and #b.callbacks==1 and b.callbacks[1].ms==2000 and b.callbacks[1].width==512 and b.callbacks[1].height==341)
    assert(#seen==4 and math.abs(seen[1]-.38)<1e-9 and seen[2]==.37 and seen[4]==.37 and p.settings.Exposure2012==.37)
    assert(active.target==p and #active.selected==2)
    local _,resources=X.prepare('_benchmark_after_edit',args({phase='A'}));assert(resources.write and resources.global)
    date.currentTime=oldTime;tasks.sleep=oldSleep
end)
test('after-edit benchmark restores exposure after a failure or cancellation mid-phase',function()
    local date,tasks=imports.LrDate,imports.LrTasks;local oldTime,oldSleep=date.currentTime,tasks.sleep
    local now=0;date.currentTime=function()return now end;tasks.sleep=function(s)now=now+s end
    local p=active.target;p.settings.Exposure2012=-.5
    function p:requestJpegThumbnail()error('SDK exploded')end
    rejects(function()X.run('_benchmark_after_edit',args({phase='B',wait_seconds=30}),{check_cancel=function()end})end,'exposure restored=true')
    assert(p.settings.Exposure2012==-.5)
    local checks=0
    rejects(function()X.run('_benchmark_after_edit',args({phase='A',wait_seconds=10}),{check_cancel=function()checks=checks+1;if checks>5 then error('CANCELLED: stop',0) end end})end,'CANCELLED')
    assert(p.settings.Exposure2012==-.5)
    -- Not busy afterwards: the guard is released after failures.
    assert(X.run('_benchmark_after_edit',args({phase='A',wait_seconds=1}),{check_cancel=function()end}).restored)
    date.currentTime=oldTime;tasks.sleep=oldSleep
end)
test('after-edit benchmark refuses without an active photo',function()
    active.target=nil
    rejects(function()X.run('_benchmark_after_edit',args({phase='A'}))end,'NO_SELECTION')
    rejects(function()X.run('_benchmark_after_edit',args({phase='C'}))end)
end)
-- Built-in looks (Looks.lua / apply_look).
local Looks=require 'Looks'
local function lookAllowed(k)
    return k:match('^ToneCurvePV2012') or k:match('^HueAdjustment') or k:match('^SaturationAdjustment') or k:match('^LuminanceAdjustment')
        or k:match('^ColorGrade') or k:match('^SplitToning') or k:match('^GrayMixer') or k:match('^Grain') or k:match('^PostCropVignette')
        or k=='ParametricShadows' or k=='ParametricDarks' or k=='ParametricLights' or k=='ParametricHighlights'
        or ({ShadowTint=1,RedHue=1,RedSaturation=1,GreenHue=1,GreenSaturation=1,BlueHue=1,BlueSaturation=1,Vibrance=1,Saturation=1,
            Texture=1,Clarity2012=1,Dehaze=1,ConvertToGrayscale=1})[k]~=nil
end
local LOOK_FORBIDDEN={'Exposure2012','Temperature','Tint','WhiteBalance','Contrast2012','Highlights2012','Shadows2012','Whites2012','Blacks2012'}
test('every built-in look is valid, typed, in range, restrained and smooth',function()
    local schema=J.decode(read(root..'/plugin/LightroomMCP.lrplugin/develop.json')).properties
    local tools=J.decode(read(root..'/plugin/LightroomMCP.lrplugin/tools.json'));local enum
    for _,t in ipairs(tools) do if t.name=='apply_look' then enum=t.inputSchema.properties.look.enum end end
    assert(#Looks.LOOKS>=10 and #enum==#Looks.LOOKS,'tools.json enum must match Looks.lua')
    local ids={}
    for i,look in ipairs(Looks.LOOKS) do
        assert(enum[i]==look.id and look.id:match('^[a-z][a-z0-9%-]*$') and not ids[look.id],look.id);ids[look.id]=true
        local _,words=look.description:gsub('%S+','');assert(words>=3 and words<=6,look.id..' description length')
        for k,v in pairs(look.settings) do
            assert(lookAllowed(k),look.id..' uses forbidden key '..k)
            for _,f in ipairs(LOOK_FORBIDDEN) do assert(k~=f,look.id..' sets '..k) end
            local s=assert(schema[k],look.id..' uses untyped key '..k)
            if k:match('^ToneCurvePV2012') then
                assert(#v>=4 and #v%2==0 and v[1]==0 and v[#v-1]==255,look.id..' curve endpoints')
                for j=1,#v do assert(v[j]%1==0 and v[j]>=0 and v[j]<=255) end
                for j=3,#v,2 do assert(v[j]>v[j-2] and v[j+1]>=v[j-1],look.id..' curve must be monotonic') end
            elseif s.type=='boolean' then assert(type(v)=='boolean')
            else assert(type(v)=='number' and v>=s.minimum and v<=s.maximum,look.id..' '..k..' out of range') end
            if k:match('^SaturationAdjustment') then assert(math.abs(v)<=35,look.id..' '..k) end
            if k:match('Sat') and (k:match('^ColorGrade') or k:match('^SplitToning')) then assert(v<=25,look.id..' '..k) end
            if k=='HueAdjustmentOrange' or k=='HueAdjustmentRed' then assert(math.abs(v)<=8,look.id..' skin hue') end
            if k=='Texture' or k=='Clarity2012' or k=='Dehaze' then assert(math.abs(v)<=15,look.id..' '..k) end
            if not look.settings.ConvertToGrayscale then
                assert(not (k=='Clarity2012' and v>0),look.id..' colour looks never add Clarity')
                assert(not k:match('^PostCropVignette'),look.id..' colour looks carry no vignette')
            end
            if k:match('^Parametric') then assert(math.abs(v)<=20,look.id..' '..k) end
        end
        for _,amount in ipairs({0,50,100,150}) do
            local out=Looks.settings(look.id,amount)
            for k,v in pairs(out) do
                local s=schema[k]
                if type(v)=='number' then assert(v>=s.minimum and v<=s.maximum and v%1==0,look.id..' '..k..' at '..amount) end
                if k:match('^ToneCurvePV2012') then for j=3,#v,2 do assert(v[j+1]>=v[j-1] and v[j+1]<=255 and v[j+1]>=0) end end
            end
            local ok,e=pcall(require('Validate').curves,out);assert(ok,e)
        end
    end
end)
test('look amount interpolates from neutral, clamps and treats hues and curves correctly',function()
    local full=Looks.settings('film-muted',100);local half=Looks.settings('film-muted',50)
    local zero=Looks.settings('film-muted',0);local over=Looks.settings('film-muted',150)
    assert(full.SaturationAdjustmentGreen==-15 and half.SaturationAdjustmentGreen==-8 and over.SaturationAdjustmentGreen==-23 and zero.SaturationAdjustmentGreen==0)
    assert(full.SplitToningShadowHue==228 and half.SplitToningShadowHue==228 and zero.SplitToningShadowHue==0,'hues are shape keys')
    assert(half.SplitToningHighlightSaturation==6 and zero.ColorGradeBlending==50 and half.ColorGradeBlending==60)
    assert(zero.GrainAmount==0 and zero.GrainSize==25 and half.GrainAmount==13)
    assert(half.ParametricDarks==-5 and zero.ParametricDarks==0 and over.ParametricDarks==-15,'parametric regions scale from 0')
    assert(U.equal(full.ToneCurvePV2012,J.array({0,12,64,66,128,128,192,190,255,238})))
    assert(U.equal(half.ToneCurvePV2012,J.array({0,6,64,65,128,128,192,191,255,247})))
    assert(U.equal(over.ToneCurvePV2012,J.array({0,18,64,67,128,128,192,189,255,230})))
    assert(U.equal(zero.ToneCurvePV2012,J.array({0,0,255,255})))
    local m=Looks.settings('soft-pastel',150);assert(m.ToneCurvePV2012[2]==24)
    -- Clamping: a strength key pushed past its range by 150% stays in range.
    local saved=Looks.BY_ID['clean-soft'].settings.Vibrance;Looks.BY_ID['clean-soft'].settings.Vibrance=90
    local ok,c=pcall(Looks.settings,'clean-soft',150);Looks.BY_ID['clean-soft'].settings.Vibrance=saved;assert(ok and c.Vibrance==100,tostring(c))
    local bw0=Looks.settings('graphic-bw',0);assert(bw0.ConvertToGrayscale==false and bw0.GrayMixerBlue==0)
    assert(Looks.settings('graphic-bw',1).ConvertToGrayscale==true)
    rejects(function()Looks.settings('nope',100)end,'UNKNOWN_LOOK')
end)
test('apply_look preserves exposure, white balance and basic tone and names the history step',function()
    editPrefs={}
    local p=active.photosById[1]
    for k,v in pairs({Exposure2012=.7,Temperature=6100,Tint=9,Contrast2012=12,Highlights2012=-40,Shadows2012=35,Whites2012=8,Blacks2012=-6,CropLeft=.1,Sharpness=60}) do p.settings[k]=v end
    local before=U.clone(p.settings)
    local r=call('apply_look',{photo_id=ref(1),look='cool-cinematic',detail=true})
    assert(r.updated==1 and r.state=='completed' and outcome(r,ref(1)).status=='applied',J.encode(r))
    for _,k in ipairs({'Exposure2012','Temperature','Tint','Contrast2012','Highlights2012','Shadows2012','Whites2012','Blacks2012','CropLeft','Sharpness'}) do assert(p.settings[k]==before[k],k) end
    assert(p.settings.SplitToningShadowHue==225 and p.settings.SaturationAdjustmentGreen==-20)
    assert(p.history[#p.history]=='Lightroom MCP: look Cool Cinematic 100%' and r.history_name==p.history[#p.history])
    r=call('apply_look',{photo_id=ref(1),look='cool-cinematic',amount=0})
    assert(p.settings.SplitToningShadowSaturation==0 and p.settings.SaturationAdjustmentGreen==0 and p.settings.Exposure2012==.7)
    assert(U.equal(p.settings.ToneCurvePV2012,J.array({0,0,255,255})) and p.history[#p.history]=='Lightroom MCP: look Cool Cinematic 0%')
    rejects(function()call('apply_look',{photo_id=ref(1),look='cool-cinematic',amount=151})end,'INVALID_ARGUMENT')
    rejects(function()call('apply_look',{photo_id=ref(1),photo_ids={ref(1)},look='cool-cinematic'})end,'INVALID_ARGUMENT')
    rejects(function()call('apply_look',{photo_id=ref(1),look='vintage'})end,'INVALID_ARGUMENT')
end)
test('apply_look batches with snapshots, preconditions and partial outcomes',function()
    local a=args({photo_ids=J.array({ref(1),ref(3)}),look='graphic-bw',amount=50,snapshot=true,expected_settings={Exposure2012=0}})
    local _,locks=X.prepare('apply_look',a);assert(locks.write and not locks.global and locks.keys[ref(1)] and locks.keys[ref(3)])
    active.photosById[3].settings.Exposure2012=1
    rejects(function()X.run('apply_look',a)end,'STALE_EDIT')
    assert(active.photosById[1].settings.ConvertToGrayscale==nil and #active.photosById[1].snapshots==0,'no write before preflight passes')
    a.allow_partial=true;a.detail=true
    local r=X.run('apply_look',a)
    assert(r.updated==1 and r.state=='partial' and outcome(r,ref(1)).status=='applied' and outcome(r,ref(3)).status=='conflict',J.encode(r))
    local p=active.photosById[1]
    assert(p.settings.ConvertToGrayscale==true and p.settings.GrayMixerBlue==-8 and #p.snapshots==1 and r.snapshots[ref(1)])
    assert(outcome(r,ref(1)).changed.GrayMixerOrange==13 and active.photosById[3].settings.ConvertToGrayscale==nil)
    assert(r.look.id=='graphic-bw' and r.look.amount==50 and p.history[#p.history]=='Lightroom MCP: look Graphic Black and White 50%')
end)
local function noNulls(changed)for k,v in pairs(changed or {}) do assert(v~=J.null,'null in changed: '..k) end end
local function mono(p)local l=p.settings.Look;return type(l)=='table' and type(l.Parameters)=='table' and l.Parameters.ConvertToGrayscale==true end
local function colorLook()return {Name='Adobe Color',Parameters={ConvertToGrayscale=false}} end
test('black and white looks write the monochrome profile and colour looks switch back',function()
    editPrefs={}
    local p=active.photosById[1];p.settings.Vibrance=10;p.settings.SaturationAdjustmentBlue=-5;p.settings.Look=colorLook()
    local r=call('apply_look',{photo_id=ref(1),look='graphic-bw'})
    local row=outcome(r,ref(1))
    assert(r.updated==1 and row.status=='applied' and mono(p) and p.settings.Look.UUID=='0CFE8F8AB5F63B2A73CE0B0077D20817',J.encode(r))
    assert(p.history[#p.history]:find("look",1,true) and p.settings.GrayMixerBlue==-15 and p.settings.GrayMixerOrange==25)
    noNulls(row.changed);assert(row.changed.Look==nil and row.changed.ConvertToGrayscale==true and row.changed.Vibrance==nil and row.changed.GrayMixerBlue==-15)
    -- Already black and white: the profile stays (a chosen monochrome look is kept).
    p.settings.Look={Name='Custom Mono',Parameters={ConvertToGrayscale=true}}
    call('apply_look',{photo_id=ref(1),look='grainy-bw'});assert(p.settings.Look.Name=='Custom Mono' and p.settings.GrayMixerBlue==-30)
    for _,amount in ipairs({50,150}) do
        r=call('apply_look',{photo_id=ref(1),look='film-muted',amount=amount});row=outcome(r,ref(1))
        assert(r.updated==1 and r.state=='completed' and row.status=='applied',J.encode(r))
        assert(not mono(p) and p.settings.ConvertToGrayscale==false and p.settings.Look.Name=='Adobe Color');noNulls(row.changed)
    end
    assert(p.settings.GrainAmount==38 and p.settings.SaturationAdjustmentGreen==-23)
    assert(Looks.settings('film-muted',0).ConvertToGrayscale==nil and Looks.settings('film-muted',100).ConvertToGrayscale==false)
    -- A colour photo keeps its own colour profile.
    p.settings.Look={Name='Custom Colour',Parameters={ConvertToGrayscale=false}}
    call('apply_look',{photo_id=ref(1),look='film-muted'});assert(p.settings.Look.Name=='Custom Colour')
    -- Look at amount 50 after a black and white look ends applied.
    call('apply_look',{photo_id=ref(1),look='graphic-bw'});assert(mono(p))
    r=call('apply_look',{photo_id=ref(1),look='graphic-bw',amount=50});assert(outcome(r,ref(1)).status=='applied' and mono(p),J.encode(r))
end)
test('ConvertToGrayscale writes repair a flag that disagrees with the profile',function()
    editPrefs={}
    local p=active.photosById[1]
    -- The model: a plain settings write flips the flag but does not render black and white.
    active:withWriteAccessDo('x',function()p:applyDevelopSettings({ConvertToGrayscale=true})end)
    assert(p.settings.ConvertToGrayscale==true and not mono(p))
    p.settings.Look=colorLook()
    local r=call('set_develop_settings',{photo_id=ref(1),settings={ConvertToGrayscale=true,GrayMixerRed=12}})
    assert(outcome(r,ref(1)).status=='applied' and mono(p) and p.settings.GrayMixerRed==12,J.encode(r))
    r=call('set_develop_settings',{photo_id=ref(1),settings={ConvertToGrayscale=false}})
    assert(outcome(r,ref(1)).status=='applied' and not mono(p) and p.settings.Look.Name=='Adobe Color')
    -- Broken the other way, written false: ends clean in colour.
    p.settings.ConvertToGrayscale=true;p.settings.Look=colorLook()
    r=call('set_develop_settings',{photo_id=ref(1),settings={ConvertToGrayscale=false}})
    assert(outcome(r,ref(1)).status=='applied' and p.settings.ConvertToGrayscale==false and p.settings.Look.Name=='Adobe Color',J.encode(r))
    -- Copy carries the treatment of the source.
    local q=active.photosById[3];call('apply_look',{photo_id=ref(1),look='graphic-bw'})
    r=call('copy_develop_settings',{source_id=ref(1),target_ids=J.array({ref(3)}),settings=J.array({'ConvertToGrayscale','GrayMixerBlue'})})
    assert(outcome(r,ref(3)).status=='applied' and mono(q) and q.settings.GrayMixerBlue==-15,J.encode(r))
    -- A caller-supplied Look is written as given.
    p.settings.Look=colorLook();p.settings.ConvertToGrayscale=false
    local own={Name='Own Mono',Parameters={ConvertToGrayscale=true}}
    local cur=p:getDevelopSettings();active:withWriteAccessDo('x',function()require('Develop').write(p,{ConvertToGrayscale=true,Look=own},'x',cur)end)
    assert(p.settings.Look.Name=='Own Mono')
end)
test('black and white looks remove a tint left by a colour look',function()
    editPrefs={}
    local p=active.photosById[1];p.settings.Look=colorLook()
    call('apply_look',{photo_id=ref(1),look='film-muted'})
    assert(p.settings.SplitToningHighlightSaturation>0 and p.settings.SplitToningShadowSaturation>0)
    for _,look in ipairs({'graphic-bw','grainy-bw'}) do
        p.settings.ColorGradeMidtoneSat=5;p.settings.ColorGradeGlobalSat=4;p.settings.SplitToningShadowSaturation=10
        local r=call('apply_look',{photo_id=ref(1),look=look,amount=60})
        assert(outcome(r,ref(1)).status=='applied',J.encode(r))
        for _,key in ipairs({'SplitToningShadowSaturation','SplitToningHighlightSaturation','ColorGradeMidtoneSat','ColorGradeGlobalSat'}) do assert(p.settings[key]==0,look..' '..key) end
    end
end)
test('a restamped profile version is not a readback difference',function()
    editPrefs={}
    local p,q=active.photosById[1],active.photosById[3]
    p.settings.Look=colorLook();p.settings.Look.Parameters.Version='19.0';p.settings.Look.Parameters.LookTable='A'
    local apply=q.applyDevelopSettings
    function q:applyDevelopSettings(s,...)apply(self,s,...);if type(self.settings.Look)=='table' then self.settings.Look.Parameters.Version='19.0.1' end end
    local r=call('copy_develop_settings',{source_id=ref(1),target_ids=J.array({ref(3)}),snapshot=false})
    assert(outcome(r,ref(3)).status=='applied' and q.settings.Look.Parameters.Version=='19.0.1' and p.settings.Look.Parameters.Version=='19.0',J.encode(r))
    -- Any other difference inside the profile still counts.
    function q:applyDevelopSettings(s,...)apply(self,s,...);self.settings.Look.Parameters.LookTable='B' end
    p.settings.Exposure2012=(p.settings.Exposure2012 or 0)+.5
    r=call('copy_develop_settings',{source_id=ref(1),target_ids=J.array({ref(3)}),snapshot=false})
    assert(outcome(r,ref(3)).status=='uncertain' and outcome(r,ref(3)).error:find('(Look)',1,true),J.encode(r))
    q.applyDevelopSettings=apply
end)
test('non-raw files get the flag only and an honest readback',function()
    editPrefs={}
    local p=active.photosById[1];p.raw.fileFormat='JPG';p.settings.Look=colorLook()
    local r=call('apply_look',{photo_id=ref(1),look='graphic-bw'});local row=outcome(r,ref(1))
    assert(p.settings.Look.Name=='Adobe Color' and p.settings.ConvertToGrayscale==true)
    assert(r.updated==0 and row.status=='uncertain' and row.error:find('TREATMENT_NOT_APPLIED',1,true),J.encode(r))
    assert(row.treatment_readback:find('Look=Adobe Color',1,true),row.treatment_readback)
    reset();editPrefs={}
    assert(outcome(call('apply_look',{photo_id=ref(1),look='graphic-bw'}),ref(1)).treatment_readback==nil)
end)
test('changed never lists keys with null values',function()
    local out=U.changed({Brightness=50,Exposure2012=0,Shadows=5},{Exposure2012=.35,Shadows=J.null})
    assert(out.Exposure2012==.35 and out.Brightness==nil and out.Shadows==nil)
    editPrefs={}
    local p=active.photosById[1];p.settings.Brightness=50;p.settings.Contrast=25
    local original=p.applyDevelopSettings
    function p:applyDevelopSettings(s,h,f)original(self,s,h,f);self.settings.Brightness=nil;self.settings.Contrast=nil end
    local r=call('apply_auto_adjustments',{photo_id=ref(1),tone=true});local row=outcome(r,ref(1))
    noNulls(row.changed);assert(row.changed.Exposure2012==.35 and row.changed.Brightness==nil,J.encode(r))
end)
test('IDs that are not photos are rejected although Lightroom returns an object',function()
    assert(active:getPhotoByLocalId(999999999),'model returns an object like Lightroom')
    rejects(function()call('get_photo_metadata',{photo_id='999999999',profile='labels'})end,'PHOTO_NOT_FOUND')
    rejects(function()call('get_develop_settings',{photo_id=scoped(999)})end,'PHOTO_NOT_FOUND')
    rejects(function()call('set_develop_settings',{photo_id='999',settings={Exposure2012=1}})end,'PHOTO_NOT_FOUND')
    rejects(function()call('apply_look',{photo_ids=J.array({ref(1),'999'}),look='graphic-bw'})end,'PHOTO_NOT_FOUND')
    local r=call('resolve_photo',{photo_id='999'});assert(r.total==0,J.encode(r))
    assert(call('get_photo_metadata',{photo_id=ref(1),profile='labels'}).photo_ref==ref(1))
end)
test('first Develop switch waits for repeated module and selection requests before writing',function()
    local View=imports.LrApplicationView;local switch,sleep=View.switchToModule,imports.LrTasks.sleep
    local selectPhotos=active.setSelectedPhotos;local switches,selects,ticks,pending=0,0,0,nil
    -- Lightroom ignores the first requests while it loads, then applies the module a few ticks later.
    View.switchToModule=function(name)switches=switches+1;if switches>=2 then pending=3 end end
    function active:setSelectedPhotos(p,others)selects=selects+1;if selects>=2 then selectPhotos(self,p,others) end end
    imports.LrTasks.sleep=function()ticks=ticks+1;if pending then pending=pending-1;if pending==0 then moduleName='develop';pending=nil end end end
    local ok,e=pcall(function()
        local r=call('create_mask',{photo_id=ref(1),mask_type='subject'})
        assert(r.mask_id and switches>=2 and selects>=2 and ticks>=5,J.encode(r))
        -- Never settling: nothing is written and the error says so.
        reset();moduleName='library';View.switchToModule=function()end
        rejects(function()call('create_mask',{photo_id=ref(1),mask_type='subject'})end,'DEVELOP_CONTEXT_UNAVAILABLE')
        assert(next(active.photosById[1].masks or {})==nil and #active.photosById[1].snapshots==0)
    end)
    View.switchToModule=switch;active.setSelectedPhotos=selectPhotos;imports.LrTasks.sleep=sleep
    assert(ok,e)
end)
test('preset folder listing reads no preset names and lookups reuse a short index',function()
    local reads=0
    for i=1,30 do local q=presets[1];presets[#presets+1]={name='P'..i,uuid=uuid(),settings={},getName=function(self)reads=reads+1;return self.name end,getUuid=function(self)reads=reads+1;return self.uuid end,getSetting=q.getSetting,getFile=q.getFile} end
    local r=call('list_develop_presets',{});assert(r.total==31 and r.folders[1].count==31 and reads==0,J.encode(r))
    call('list_develop_presets',{query='p1'});local first=reads;assert(first>0)
    call('list_develop_presets',{query='p2'});call('get_develop_preset',{preset_name='P3'});assert(reads==first,'index reused')
    call('create_develop_preset',{photo_id=ref(1),preset_name='Checkpoint',settings=J.array({'Exposure2012'})})
    r=call('list_develop_presets',{query='checkpoint'});assert(r.total==1,'creating a preset refreshes the index')
end)
-- Displayed-space mask geometry: orientation, crop and crop angle.
local function near(a,b,tol)return math.abs(a-b)<(tol or 1e-5) end
local function lastMask(p)local gs=p.settings.MaskGroupBasedCorrections;return gs[#gs].CorrectionMasks[1] end
test('displayed linear gradient from the top lands on the correct native edge for all eight orientations',function()
    local edge={AB='top',BA='top',CD='bottom',DC='bottom',AD='left',DA='left',CB='right',BC='right'}
    local exif={'AB','BA','CD','DC','AD','DA','CB','BC'}
    for i,o in ipairs(exif) do for _,form in ipairs({o,i}) do
        reset();local p=active.photosById[1];p.raw.orientation=form
        local g={center_x=.3,center_y=.1,angle=0,feather=.2}
        local r=call('create_mask',{photo_id=ref(),mask_type='linear',geometry=g})
        local m=lastMask(p);local cx,cy=(m.FullX+m.ZeroX)/2,(m.FullY+m.ZeroY)/2
        local e=edge[o]
        if e=='top' then assert(m.FullY<m.ZeroY and near(cy,.1),o)
        elseif e=='bottom' then assert(m.FullY>m.ZeroY and near(cy,.9),o)
        elseif e=='left' then assert(m.FullX<m.ZeroX and near(cx,.1),o)
        else assert(m.FullX>m.ZeroX and near(cx,.9),o) end
        g.type='linear';geometryNear(r.geometry,g)
        local read=call('get_mask_settings',{photo_id=ref(),mask_id=r.mask_id})
        geometryNear(read.geometry,g);assert(read.space=='displayed' and not read.geometry_approximate)
        local listed=call('list_masks',{photo_id=ref()}).masks;geometryNear(listed[1].geometry,g)
        local moved={type='linear',center_x=.6,center_y=.7,angle=90,feather=.3}
        local w=call('set_mask_geometry',{photo_id=ref(),mask_id=r.mask_id,geometry=moved,expected_geometry=read.geometry})
        geometryNear(w.geometry,moved)
        m=lastMask(p);local dx,dy=(m.ZeroX-m.FullX)*4000,(m.ZeroY-m.FullY)*3000
        -- 90 = strongest at the displayed right edge.
        local right={AB={1,0},BA={-1,0},CD={-1,0},DC={1,0},AD={0,1},DA={0,-1},CB={0,-1},BC={0,1}}
        local v=right[o];assert(dx*v[1]+dy*v[2]<0 and near(math.abs(dx*v[2]-dy*v[1]),0,1e-6),o)
    end end
end)
test('displayed geometry accounts for crop and rotated crop',function()
    local p=active.photosById[1];p.settings.CropLeft=.2;p.settings.CropRight=.8;p.settings.CropTop=.1;p.settings.CropBottom=.9
    local g={type='linear',center_x=.5,center_y=0,angle=0,feather=.25}
    local r=call('create_mask',{photo_id=ref(),mask_type='linear',geometry=g})
    local m=lastMask(p);assert(near((m.FullY+m.ZeroY)/2,.1) and near((m.FullX+m.ZeroX)/2,.5) and m.FullY<m.ZeroY)
    assert(near((m.ZeroY-m.FullY)*3000,.25*.8*3000))
    geometryNear(call('get_mask_settings',{photo_id=ref(),mask_id=r.mask_id}).geometry,g)
    reset();p=active.photosById[1]
    -- Rotated crop: corners are native and the rectangle turns by CropAngle about its center.
    local th=math.rad(10);local cw,ch=2000,1500;local cx,cy=2000,1500
    local function corner(sx,sy)return cx+sx*cw/2*math.cos(th)-sy*ch/2*math.sin(th),cy+sx*cw/2*math.sin(th)+sy*ch/2*math.cos(th)end
    local lx,ty=corner(-1,-1);local rx,by=corner(1,1)
    p.settings.CropLeft=lx/4000;p.settings.CropTop=ty/3000;p.settings.CropRight=rx/4000;p.settings.CropBottom=by/3000;p.settings.CropAngle=10
    g={type='linear',center_x=.5,center_y=.5,angle=0,feather=.2}
    r=call('create_mask',{photo_id=ref(),mask_type='linear',geometry=g})
    m=lastMask(p);assert(near((m.FullX+m.ZeroX)/2,.5) and near((m.FullY+m.ZeroY)/2,.5))
    local native=call('get_mask_settings',{photo_id=ref(),mask_id=r.mask_id,space='native'}).geometry
    assert(near(native.angle,100,1e-4) and near(native.feather,.2*ch/3000),J.encode(native))
    geometryNear(call('get_mask_settings',{photo_id=ref(),mask_id=r.mask_id}).geometry,g)
    local top=call('create_mask',{photo_id=ref(),mask_type='radial',geometry={center_x=.5,center_y=0,width=.2,height=.1,angle=0,feather=50}})
    geometryNear(top.geometry,{type='radial',center_x=.5,center_y=0,width=.2,height=.1,angle=0,feather=50})
    local tx,tyy=corner(0,-1);local cm=lastMask(p);assert(near((cm.Left+cm.Right)/2,tx/4000) and near((cm.Top+cm.Bottom)/2,tyy/3000))
end)
test('round displayed radial masks stay round on 3:2 photos and type may be omitted',function()
    for _,o in ipairs({'AB','DA'}) do
        reset();local p=active.photosById[1];p.raw.width=4500;p.raw.orientation=o
        local wide=o=='AB';local g={center_x=.5,center_y=.5,width=wide and .4 or .6,height=wide and .6 or .4,angle=0,feather=50}
        local r=call('create_mask',{photo_id=ref(),mask_type='radial',geometry=g})
        local n=call('get_mask_settings',{photo_id=ref(),mask_id=r.mask_id,space='native'}).geometry
        assert(near(n.width*4500,n.height*3000,1e-3),J.encode(n))
        g.type='radial';geometryNear(r.geometry,g)
    end
    rejects(function()call('create_mask',{photo_id=ref(),mask_type='linear',geometry={center_x=.5,center_y=.5,width=.2,height=.2,angle=0,feather=10}})end,'INVALID_ARGUMENT')
    rejects(function()call('create_mask',{photo_id=ref(),mask_type='linear',geometry={type='radial',center_x=.5,center_y=.5,width=.2,height=.2,angle=0,feather=10}})end,'INVALID_ARGUMENT')
end)
test('perspective transforms mark displayed geometry approximate',function()
    local p=active.photosById[1];p.settings.PerspectiveUpright=1
    local r=call('create_mask',{photo_id=ref(),mask_type='linear',geometry={center_x=.5,center_y=.2,angle=0,feather=.2}})
    assert(r.geometry_approximate==true and call('list_masks',{photo_id=ref()}).geometry_approximate==true)
end)
test('AI components combine into an existing mask',function()
    local saved=controller.getAllMasks;local extra={}
    controller.getAllMasks=function()local rows=saved();for _,row in ipairs(rows)do for _,t in ipairs(extra[row.ID] or {})do row.Tools[#row.Tools+1]=t end end;return rows end
    controller.intersectWithCurrentMask=function(kind,sub)assert(kind=='aiSelection');local id=selectedMask;extra[id]=extra[id] or {};extra[id][#extra[id]+1]={ID='x',Type=kind,Subtype=sub}end
    local ok,e=pcall(function()
        local base=call('create_mask',{photo_id=ref(),mask_type='subject'})
        local r=call('create_mask',{photo_id=ref(),mask_type='sky',mask_id=base.mask_id,operation='intersect'})
        assert(r.mask_id==base.mask_id and #r.mask.tools==2 and r.operation=='intersect' and #call('list_masks',{photo_id=ref()}).masks==1)
        rejects(function()call('create_mask',{photo_id=ref(),mask_type='sky',mask_id=base.mask_id,operation='add'})end,'UNSUPPORTED_FEATURE')
        rejects(function()call('create_mask',{photo_id=ref(),mask_type='sky',operation='add'})end,'INVALID_ARGUMENT')
        rejects(function()call('create_mask',{photo_id=ref(),mask_type='radial',mask_id=base.mask_id,operation='add',geometry=radialGeometry()})end,'INVALID_ARGUMENT')
    end)
    controller.getAllMasks=saved;controller.intersectWithCurrentMask=nil
    assert(ok,e)
end)
test('adding an AI component survives a transient mask list and keeps every mask',function()
    local saved=controller.getAllMasks;local extra,blank={},0
    controller.getAllMasks=function()
        if blank>0 then blank=blank-1;return {} end
        local rows=saved();for _,row in ipairs(rows)do for _,t in ipairs(extra[row.ID] or {})do row.Tools[#row.Tools+1]=t end end;return rows end
    local pending
    controller.subtractFromCurrentMask=function(kind,sub)local id=selectedMask;blank=3;pending=function()extra[id]=extra[id] or {};extra[id][#extra[id]+1]={ID='s',Type=kind,Subtype=sub}end end
    local ok,e=pcall(function()
        local A=call('create_mask',{photo_id=ref(),mask_type='sky'})
        local B=call('create_mask',{photo_id=ref(),mask_type='subject'})
        -- Detection finishes after the controller list was briefly empty.
        local base=saved;saved=function()if blank==0 and pending then pending();pending=nil end;return base()end
        local r=call('create_mask',{photo_id=ref(),mask_type='subject',mask_id=A.mask_id,operation='subtract'})
        assert(r.mask_id==A.mask_id and #r.mask.tools==2,J.encode(r))
        local list=call('list_masks',{photo_id=ref()}).masks;assert(#list==2)
        -- Detection never adds: failure reports counts and removes nothing.
        controller.subtractFromCurrentMask=function()end
        local ok2,err=pcall(call,'create_mask',{photo_id=ref(),mask_type='sky',mask_id=B.mask_id,operation='subtract'})
        assert(not ok2 and tostring(err):find('MASK_CREATION_UNCONFIRMED',1,true) and tostring(err):find('masks before 2, after 2',1,true),tostring(err))
        assert(#call('list_masks',{photo_id=ref()}).masks==2)
        saved=base
    end)
    controller.getAllMasks=saved;controller.subtractFromCurrentMask=nil
    assert(ok,e)
end)
local function withVersion(major,minor,fn)
    local v=App.versionTable;App.versionTable=function()return {major=major,minor=minor}end
    local ok,e=pcall(fn);App.versionTable=v;assert(ok,e)
end
local EXPECT={people={'aiSelection','people'}}
test('people masks use the documented createNewMask type and can be combined',function()
    for t,want in pairs(EXPECT) do
        local r=call('create_mask',{photo_id=ref(),mask_type=t})
        local tool=r.mask.tools[1];assert(r.mask_id and tool.Type==want[1] and tool.Subtype==want[2],J.encode(r))
    end
    local base=call('create_mask',{photo_id=ref(),mask_type='subject'})
    local sub;controller.subtractFromCurrentMask=function(kind,subtype)sub={kind,subtype}end
    local saved=controller.getAllMasks
    controller.getAllMasks=function()local rows=saved();for _,row in ipairs(rows)do if row.ID==base.mask_id and sub then row.Tools[2]={ID='x',Type=sub[1],Subtype=sub[2]} end end;return rows end
    local ok,e=pcall(call,'create_mask',{photo_id=ref(),mask_type='people',mask_id=base.mask_id,operation='subtract'})
    controller.getAllMasks=saved;controller.subtractFromCurrentMask=nil
    assert(ok,e);assert(sub[1]=='aiSelection' and sub[2]=='people')
end)
test('people without people and people on old Lightroom fail without success',function()
    createEmpty=true
    local ok,e=pcall(call,'create_mask',{photo_id=ref(),mask_type='people'})
    assert(not ok and tostring(e):find('found no people',1,true),tostring(e))
    ok,e=pcall(call,'create_mask',{photo_id=ref(),mask_type='sky'})
    assert(not ok and tostring(e):find('did not produce a mask',1,true),tostring(e))
    createEmpty=false
    withVersion(11,4,function()
        local ok,e=pcall(call,'create_mask',{photo_id=ref(3),mask_type='people'})
        assert(not ok and tostring(e):find('UNSUPPORTED_FEATURE',1,true) and active.target~=active.photosById[3],tostring(e))
    end)
    rejects(function()call('create_mask',{photo_id=ref(),mask_type='people',geometry=radialGeometry()})end,'INVALID_ARGUMENT')
    rejects(function()call('create_mask',{photo_id=ref(),mask_type='radial',geometry=radialGeometry(),mask_id='m',operation='add'})end,'INVALID_ARGUMENT')
end)
test('lens blur writes, confirms the saved settings and reports only changes',function()withVersion(13,3,function()
    local read=call('set_lens_blur',{photo_id=ref()})
    assert(read.lens_blur.active==false and read.lens_blur.amount==50 and read.changed==nil and #active.photosById[1].snapshots==0,J.encode(read))
    -- Lens Blur never used: Lightroom reports no values; the state still says off.
    local g=controller.getValue;controller.getValue=function(k)if k:match('^LensBlur') then return nil end;return g(k)end
    local bare=call('set_lens_blur',{photo_id=ref()});controller.getValue=g
    assert(bare.lens_blur and bare.lens_blur.active==false,J.encode(bare))
    local r=call('set_lens_blur',{photo_id=ref(),amount=70,focal_range={near=10,far=40},bokeh='Ring',cat_eye=20})
    assert(r.lens_blur.active==true and r.lens_blur.amount==nil and r.changed.amount==70 and r.changed.active==true and r.changed.bokeh=='Ring' and r.changed.focal_range.near==10 and r.changed.focal_range.far==40,J.encode(r))
    assert(r.changed.highlights_boost==nil and r.snapshot_name)
    local saved=active.photosById[1].settings.LensBlur;assert(saved.Active==true and saved.BlurAmount==70 and saved.FocalRange=='-70 10 40 120',J.encode(saved))
    local same=call('set_lens_blur',{photo_id=ref(),amount=70});assert(next(same.changed)==nil and same.lens_blur.active==true,J.encode(same))
    local off=call('set_lens_blur',{photo_id=ref(),active=false});assert(off.changed.active==false and off.lens_blur.active==false and active.photosById[1].settings.LensBlur.Active==false,J.encode(off))
end)end)
test('lens blur rejects old Lightroom, old process versions, bad ranges and unsaved values',function()
    withVersion(13,2,function()rejects(function()call('set_lens_blur',{photo_id=ref(),amount=10})end,'UNSUPPORTED_FEATURE')end)
    withVersion(14,0,function()
        local p=active.photosById[1];p.processVersion='Version 2'
        rejects(function()call('set_lens_blur',{photo_id=ref(),amount=10})end,'UNSUPPORTED_PROCESS_VERSION')
        p.processVersion=nil
        local range=controller.getRange;controller.getRange=function(k)if k=='LensBlurAmount' then return 0,60 end;return range(k)end
        rejects(function()call('set_lens_blur',{photo_id=ref(),amount=70})end,'INVALID_ARGUMENT');controller.getRange=range
        rejects(function()call('set_lens_blur',{photo_id=ref(),amount=10,active=false})end,'INVALID_ARGUMENT')
        rejects(function()call('set_lens_blur',{photo_id=ref(),focal_range={near=50,far=10}})end,'INVALID_ARGUMENT')
        assert(p.settings.LensBlur==nil and #p.snapshots==0)
        -- Lightroom ignores the request (no depth support): never reported as success.
        p.blurIgnores=true
        rejects(function()call('set_lens_blur',{photo_id=ref(),amount=10})end,'LENS_BLUR_UNCONFIRMED')
        p.blurIgnores=nil;p.blur=nil
        rejects(function()call('set_lens_blur',{photo_id=ref(),expected_settings={Exposure2012=3},amount=10})end,'STALE_EDIT')
        local old=controller.setLensBlurBokeh;controller.setLensBlurBokeh=nil
        rejects(function()call('set_lens_blur',{photo_id=ref(),bokeh='Ring'})end,'UNSUPPORTED_FEATURE');controller.setLensBlurBokeh=old
    end)
end)
test('AI denoise applies, changes amount, keeps equal amounts and fails honestly',function()
    rejects(function()call('apply_denoise',{photo_id=ref(),amount=40})end,'UNSUPPORTED_FEATURE')
    withVersion(15,0,function()
        local p=active.photosById[1]
        local r=call('apply_denoise',{photo_id=ref(),amount=40})
        assert(r.changed.amount==40 and r.previous_amount==nil and r.denoise==nil and r.snapshot_name and p.settings.FilterList.Filters[1].Name=='Enhance',J.encode(r))
        local same=call('apply_denoise',{photo_id=ref(),amount=40});assert(next(same.changed or {})==nil and #p.snapshots==1,J.encode(same))
        local more=call('apply_denoise',{photo_id=ref(),amount=60});assert(more.changed.amount==60 and more.previous_amount==40,J.encode(more))
        local q=active.photosById[3];q.enhance={denoiseEnabled=false}
        rejects(function()call('apply_denoise',{photo_id=ref(3),amount=40})end,'DENOISE_UNAVAILABLE')
        q.enhance=nil;q.enhanceIgnores=true
        rejects(function()call('apply_denoise',{photo_id=ref(3),amount=40})end,'DENOISE_UNCONFIRMED')
        assert(q.settings.FilterList==nil)
        local _,res=X.prepare('apply_denoise',args({photo_id=ref(),amount=10}));assert(res.ui)
    end)
end)
print(string.format('\nLua SDK-model tests: %d passed',passed))

