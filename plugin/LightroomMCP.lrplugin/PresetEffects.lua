-- Definition facts only: presence is not proof of successful application or aesthetics.
local J=require 'JSON'
local E={}
local function family(key)
    if key=='Exposure' or key=='Exposure2012' then return 'exposure' end
    if key=='WhiteBalance' or key=='Temperature' or key=='Tint' or key:match('^IncrementalTemperature') or key:match('^IncrementalTint') then return 'white_balance' end
    if key=='Look' or key:match('^CameraProfile') or key:match('^Profile') then return 'profile' end
    if key:match('^ToneCurve') or key:match('^Parametric') then return 'curves' end
    if key=='ProcessVersion' then return 'process_version' end
    if key:match('^RedPrimary') or key:match('^GreenPrimary') or key:match('^BluePrimary') or key=='ShadowTint'
        or key=='RedHue' or key=='RedSaturation' or key=='GreenHue' or key=='GreenSaturation' or key=='BlueHue' or key=='BlueSaturation' then return 'calibration' end
    if key:match('^ColorGrade') or key:match('^SplitToning') then return 'color_grading' end
    if key:match('^GrayMixer') or key=='ConvertToGrayscale' or key=='EnableGrayscaleMix' then return 'black_white_mix' end
    if key:match('^Mask') or key:match('^Correction') or key:match('^Local') or key:match('^PaintBased') or key:match('^GradientBased') or key:match('^CircularGradientBased') then return 'local_corrections' end
    if key:match('^Crop') or key:match('^Perspective') or key:match('^Upright') or key:match('^Lens') or key:match('^AutoLateralCA') or key:match('^Defringe') or key=='VignetteAmount' or key=='VignetteMidpoint' or key=='StraightenAngle' then return 'geometry_optics' end
    if key:match('^Grain') or key:match('^PostCropVignette') or key:match('^Clarity') or key=='Texture' or key:match('^Sharpen') or key:match('^LuminanceNoise') or key:match('^ColorNoise') then return 'texture_detail' end
    return 'other'
end
function E.summarize(settings)
    local families={};local zero=J.array();local dependencies=J.array();local count=0
    for key,value in pairs(settings) do
        local group=family(key);families[group]=families[group] or J.array();table.insert(families[group],key);count=count+1
        if type(value)=='number' and value==0 then zero[#zero+1]=key end
        if group=='profile' or key=='LensProfileName' or key=='LensProfileFilename' or key=='LensProfileDigest' then dependencies[#dependencies+1]=key end
    end
    for _,keys in pairs(families) do table.sort(keys) end
    table.sort(zero);table.sort(dependencies)
    return {setting_count=count,families=families,explicit_zero_fields=zero,
        dependencies={fields=dependencies,availability='not_checked'},
        semantics='Top-level fields present in the definition only. Unlisted fields are omitted, not resets. Nested profile/local state may have additional effects; application and dependency compatibility are not verified.'}
end
return E
