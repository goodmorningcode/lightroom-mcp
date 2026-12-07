local App=import 'LrApplication'
local View=import 'LrApplicationView'
local Controller=import 'LrDevelopController'
local Tasks=import 'LrTasks'
local Path=import 'LrPathUtils'
local C=require 'Catalog'
local D=require 'Develop'
local U=require 'Util'
local Context={}
local unpack=unpack or table.unpack
function Context.supported(names)
    for _,name in ipairs(names) do if type(Controller[name])~='function' then return false end end
    return true
end
-- Poll test about every 0.1 s for up to seconds; no sleep after the last check.
function Context.waitFor(test,seconds,ctx)
    local checks=math.floor(seconds*10)
    for i=0,checks do
        if ctx then ctx.check_cancel() end
        if test() then return true end
        if i<checks then Tasks.sleep(.1) end
    end
    return false
end
function Context.open(a,names,ctx)
    U.check(Context.supported(names),'UNSUPPORTED_FEATURE','This Lightroom version does not expose the required Develop APIs')
    local c=C.active(a);local p=C.resolve(c,a.photo_id)
    local self={photo=p,catalog=c,photo_ref=C.ref(c,p)}
    function self.guard()
        U.check(App.activeCatalog()==c,'CATALOG_CHANGED','Catalog changed during Develop operation')
        U.check(c:getTargetPhoto()==p and #c:getTargetPhotos()==1 and View.getCurrentModuleName()=='develop',
            'DEVELOP_CONTEXT_CHANGED','Photo selection or module changed; inspect the result before retrying')
        if ctx then ctx.check_cancel() end
    end
    function self.call(name,...)
        self.guard();local result={Controller[name](...)};self.guard();return unpack(result)
    end
    function self.snapshot()
        self.guard()
        if require('EditPreferences').snapshot(a) then self.snapshot_name=D.snapshot({catalog_id=a.catalog_id,photo_id=self.photo_ref,name='Before Lightroom MCP local edit'}).name end
        self.guard()
    end
    local function holds()
        return c:getTargetPhoto()==p and #(c:getTargetPhotos() or {})==1 and View.getCurrentModuleName()=='develop'
    end
    local function request()
        if c:getTargetPhoto()~=p or #(c:getTargetPhotos() or {})~=1 then c:setSelectedPhotos(p,{p}) end
        if View.getCurrentModuleName()~='develop' then View.switchToModule('develop') end
    end
    -- Before anything is written: Lightroom may ignore a selection or module request
    -- while the previous one is still loading (first switch into Develop, virtual
    -- copies, a background Lightroom). Repeat the request every quarter second
    -- until the context holds for five consecutive checks; only a change after
    -- work has started is DEVELOP_CONTEXT_CHANGED.
    function self.settle()
        local stable=0
        for attempt=0,160 do
            if ctx then ctx.check_cancel() end
            if holds() then stable=stable+1;if stable>=5 then return end
            else stable=0;if attempt%5==0 then request() end end
            Tasks.sleep(.05)
        end
        U.fail('DEVELOP_CONTEXT_UNAVAILABLE','Lightroom did not show this photo alone in Develop; nothing was changed. Select it and retry')
    end
    -- A navigation call made before any write (goToMasking, goToRemove): the
    -- context is allowed to settle again afterwards.
    function self.enter(name,...)
        local result={Controller[name](...)}
        if not holds() then self.settle() end
        self.guard();return unpack(result)
    end
    if c:getTargetPhoto()~=p then
        -- Selecting a photo outside the active source can silently clear selection.
        local folder=c:getFolderByPath(Path.parent(p:getRawMetadata('path')))
        U.check(folder,'PHOTO_SOURCE_UNAVAILABLE','Open this photo in Lightroom before using local editing tools')
        c:setActiveSources({folder})
    end
    if not holds() then request();self.settle() end
    self.guard()
    return self
end
return Context
