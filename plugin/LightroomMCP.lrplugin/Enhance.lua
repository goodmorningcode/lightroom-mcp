-- Lens Blur and AI Denoise. Neither is a plain Develop key that
-- applyDevelopSettings can create: both are driven through LrDevelopController
-- on the photo active in Develop, then confirmed in the saved settings.
local J=require 'JSON'
local U=require 'Util'
local Context=require 'DevelopContext'
local App=import 'LrApplication'
local Tasks=import 'LrTasks'
local E={}
local BLUR={'getProcessVersion','getValue','getRange','setValue','getSelectedLensBlurBokeh','setLensBlurBokeh','stopTracking'}
local DENOISE={'getEnhancePanelState','setEnhance','changeDenoiseAmount'}
-- Request key, controller parameter, key inside getDevelopSettings().LensBlur.
local SLIDERS={{'amount','LensBlurAmount','BlurAmount'},{'cat_eye','LensBlurCatEye','CatEyeAmount'},{'highlights_boost','LensBlurHighlightsBoost','HighlightsBoost'}}
local function atLeast(major,minor)
    local v=App.versionTable() or {};local a,b=tonumber(v.major) or 0,tonumber(v.minor) or 0
    return a>major or (a==major and b>=minor)
end
function E.lensBlurSupported()return atLeast(13,3) and Context.supported(BLUR)end
function E.denoiseSupported()return atLeast(15,0) and Context.supported(DENOISE)end
local function waitFor(test,seconds,ctx)
    for _=0,seconds*10 do
        if ctx then ctx.check_cancel() end
        if test() then return true end
        Tasks.sleep(.1)
    end
    return false
end
local function finite(v)return type(v)=='number' and v==v and math.abs(v)<math.huge end
local function close(a,b)return finite(a) and finite(b) and math.abs(a-b)<=.001 end
-- Lightroom stores the focal range as four numbers; the inner two are near and far.
local function focal(text)
    if type(text)~='string' then return nil end
    local p={};for token in text:gmatch('%S+') do p[#p+1]=tonumber(token) end
    if #p~=4 or not finite(p[2]) or not finite(p[3]) then return nil end
    return {near=p[2],far=p[3]}
end
local function stored(s)local v=s.photo:getDevelopSettings().LensBlur;return type(v)=='table' and v or {} end
local function blurState(s)
    local out={active=s.call('getValue','LensBlurActive')==true}
    for _,k in ipairs(SLIDERS) do local v=s.call('getValue',k[2]);if finite(v) then out[k[1]]=v end end
    out.focal_range=focal(s.call('getValue','LensBlurFocalRange'))
    out.bokeh=s.call('getSelectedLensBlurBokeh')
    return out
end
local function blurChanged(before,after)
    local out={}
    for k,v in pairs(after) do if not U.equal(before[k],v) then out[k]=U.clone(v) end end
    return out
end
function E.lensBlur(a,ctx)
    U.check(atLeast(13,3),'UNSUPPORTED_FEATURE','Lens Blur needs Lightroom Classic 13.3 or later')
    local s=Context.open(a,BLUR,ctx)
    local pv=s.call('getProcessVersion');local n=type(pv)=='string' and tonumber(pv:match('^Version (%d+)$'))
    U.check(n and n>=3,'UNSUPPORTED_PROCESS_VERSION','Lens Blur needs Process Version 3 or later; this photo uses '..tostring(pv))
    local before=blurState(s)
    local wants=a.amount~=nil or a.cat_eye~=nil or a.highlights_boost~=nil or a.focal_range~=nil or a.bokeh~=nil
    if not wants and a.active==nil then return {photo_ref=s.photo_ref,lens_blur=before,changed={}} end
    U.check(not (wants and a.active==false),'INVALID_ARGUMENT','active=false cannot be combined with Lens Blur values')
    local function range(param,value,label)
        local ok,lo,hi=Tasks.pcall(s.call,'getRange',param)
        U.check(ok and finite(lo) and finite(hi),'SETTING_UNAVAILABLE','Lightroom reported no range for '..label..'; nothing was written')
        U.check(value>=lo and value<=hi,'INVALID_ARGUMENT',label..' is outside the Lightroom range '..lo..'..'..hi..'; nothing was written')
    end
    for _,k in ipairs(SLIDERS) do if a[k[1]]~=nil then range(k[2],a[k[1]],k[1]) end end
    if a.focal_range then
        U.check(a.focal_range.near<=a.focal_range.far,'INVALID_ARGUMENT','focal_range.near must not exceed far')
    end
    U.expect(s.photo:getDevelopSettings(),a.expected_settings)
    s.snapshot();U.expect(s.photo:getDevelopSettings(),a.expected_settings)
    local function setActive(on)
        if before.active==on and stored(s).Active==on then return end
        s.call('setValue','LensBlurActive',on)
        -- Turning Lens Blur on computes depth first; this can take seconds.
        U.check(waitFor(function()return s.call('getValue','LensBlurActive')==on end,20,ctx),'LENS_BLUR_UNCONFIRMED',
            'Lightroom did not change Lens Blur state; this photo may not support it. Inspect before retrying')
    end
    if wants or a.active==true then setActive(true) end
    for _,k in ipairs(SLIDERS) do if a[k[1]]~=nil then s.call('setValue',k[2],a[k[1]]) end end
    local near,far
    if a.focal_range then
        near,far=a.focal_range.near,a.focal_range.far
        s.call('setValue','LensBlurFocalRange',string.format('%.10g %.10g %.10g %.10g',near-80,near,far,far+80))
    end
    if a.bokeh then s.call('setLensBlurBokeh',a.bokeh) end
    if a.active==false then setActive(false) end
    -- Commit the controller's tracking state so the catalog holds the values.
    s.call('stopTracking',false)
    local ok=waitFor(function()
        local saved,on=stored(s),a.active~=false
        if saved.Active~=on then return false end
        for _,k in ipairs(SLIDERS) do if a[k[1]]~=nil and not close(saved[k[3]],a[k[1]]) then return false end end
        if near then local f=focal(saved.FocalRange);if not (f and close(f.near,near) and close(f.far,far)) then return false end end
        return a.bokeh==nil or s.call('getSelectedLensBlurBokeh')==a.bokeh
    end,10,ctx)
    U.check(ok,'LENS_BLUR_READBACK_MISMATCH','Lightroom did not save every Lens Blur value; inspect the photo before retrying')
    local after=blurState(s)
    return {photo_ref=s.photo_ref,lens_blur=after,changed=blurChanged(before,after),snapshot_name=s.snapshot_name or J.null}
end
-- Lightroom keeps Denoise as an "Enhance" filter in FilterList; its compressed
-- settings change whenever Denoise is applied or its amount changes.
local function enhanceDigest(photo)
    local list=photo:getDevelopSettings().FilterList
    local filters=type(list)=='table' and list.Filters
    if type(filters)~='table' then return nil end
    local digest
    for _,f in ipairs(filters) do if type(f)=='table' and f.Name=='Enhance' then digest=tostring(f.CompressedSettings or '') end end
    return digest
end
function E.denoise(a,ctx)
    U.check(atLeast(15,0),'UNSUPPORTED_FEATURE','AI Denoise needs Lightroom Classic 15 or later')
    local s=Context.open(a,DENOISE,ctx)
    local panel
    -- The Enhance panel describes the previous photo until the new one has loaded.
    waitFor(function()panel=s.call('getEnhancePanelState');return type(panel)=='table' and panel.denoiseEnabled==true end,8,ctx)
    U.check(type(panel)=='table','DENOISE_UNAVAILABLE','Lightroom did not report the Denoise panel state')
    U.check(panel.denoiseEnabled==true,'DENOISE_UNAVAILABLE','Denoise is not available for this photo')
    local digest=enhanceDigest(s.photo);local has=digest~=nil and panel.denoiseState==true
    if has and panel.denoiseAmount==a.amount then return {photo_ref=s.photo_ref,denoise={amount=a.amount},changed={}} end
    U.expect(s.photo:getDevelopSettings(),a.expected_settings)
    s.snapshot();U.expect(s.photo:getDevelopSettings(),a.expected_settings)
    if has then s.call('changeDenoiseAmount',a.amount) else s.call('setEnhance','denoise',true,a.amount) end
    U.check(waitFor(function()
        local now=s.call('getEnhancePanelState');return type(now)=='table' and now.denoiseState==true and now.denoiseAmount==a.amount
    end,2,ctx),'DENOISE_UNCONFIRMED','The Denoise panel did not show the new amount; inspect the photo before retrying')
    U.check(waitFor(function()local now=enhanceDigest(s.photo);return now~=nil and now~=digest end,5,ctx),'DENOISE_UNCONFIRMED',
        'Lightroom did not save Denoise; it can drop a change while still computing. Retry once the Activity Center is idle')
    return {photo_ref=s.photo_ref,denoise={amount=a.amount,previous_amount=has and panel.denoiseAmount or J.null},changed={amount=a.amount},snapshot_name=s.snapshot_name or J.null}
end
return E
