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
    local changed=c:getTargetPhoto()~=p or #c:getTargetPhotos()~=1 or View.getCurrentModuleName()~='develop'
    if c:getTargetPhoto()~=p then
        -- Selecting a photo outside the active source can silently clear selection.
        local folder=c:getFolderByPath(Path.parent(p:getRawMetadata('path')))
        U.check(folder,'PHOTO_SOURCE_UNAVAILABLE','Open this photo in Lightroom before using local editing tools')
        c:setActiveSources({folder})
    end
    if c:getTargetPhoto()~=p or #c:getTargetPhotos()~=1 then c:setSelectedPhotos(p,{p}) end
    if View.getCurrentModuleName()~='develop' then View.switchToModule('develop') end
    -- Allow Camera Raw to activate the newly selected photo before controller calls.
    if changed then Tasks.sleep(.2) end
    self.guard()
    return self
end
return Context
