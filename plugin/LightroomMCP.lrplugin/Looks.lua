-- Built-in looks: style layers applied in one guarded Develop write (apply_look).
-- A look never touches exposure, white balance, basic tone, crop/geometry, lens,
-- detail, masks or profile: those belong to the per-photo correction underneath.
-- scripts/generate_contracts.py reads the id/name/description line of each look
-- to build the apply_look enum and description, so keep that line on one line.
--
-- Amount (0..150, default 100):
--   * Strength keys (sliders, parametric curve regions, HSL, saturations, luminances, grain amount, vignette
--     amount, calibration, GrayMixer) are interpolated linearly from neutral:
--     neutral + (look - neutral) * amount / 100, rounded to a whole number and
--     clamped to the key's range in develop.json.
--   * Shape keys (Color Grading/Split Toning hues, blending, grain size/frequency,
--     vignette midpoint/feather/roundness/style, ConvertToGrayscale) are not
--     strengths: interpolating a hue would sweep through unrelated colours. They take
--     the look value for any amount > 0 and their neutral value at amount 0.
--   * Tone curves: each point (x, y) becomes (x, x + (y - x) * amount / 100), i.e.
--     interpolation against the identity curve at the same x. Curve rule: every look
--     curve is x,y pairs with strictly increasing x, x=0 first and x=255 last, and
--     non-decreasing y. Results are rounded, clamped to 0..255 and, above 100%,
--     forced non-decreasing. Amount 0 writes the identity curve {0,0,255,255}.
-- Amount 0 therefore writes neutral values for exactly the look's keys (removes it).
local J=require 'JSON'
local U=require 'Util'
local L={}

L.LOOKS={
    -- Pattern: clean finish; rolled-off whites, barely lifted blacks, softer midtone edges, vibrance over saturation, neon accents calmed, cyan skies nudged blue.
    {id='clean-soft',name='Clean Soft',description='Clean colour, soft creamy highlights',settings={
        ToneCurvePV2012={0,4, 64,64, 128,129, 192,192, 255,241},
        ParametricDarks=-5, ParametricLights=5,
        HueAdjustmentAqua=15,
        SaturationAdjustmentPurple=-15, SaturationAdjustmentMagenta=-15,
        Vibrance=12, Clarity2012=-8,
    }},
    -- Pattern: film split tone with muted film skin; cool shadows, warm highlights; rolled whites; lifted blacks; deeper darks; muted greens; film grain.
    {id='film-muted',name='Muted Film',description='Muted film colour, cool shadows, grain',settings={
        ToneCurvePV2012={0,12, 64,66, 128,128, 192,190, 255,238},
        ParametricDarks=-10, ParametricLights=5,
        HueAdjustmentAqua=20,
        SaturationAdjustmentOrange=-12, SaturationAdjustmentRed=-6, SaturationAdjustmentGreen=-15,
        SaturationAdjustmentBlue=-10, SaturationAdjustmentPurple=-25, SaturationAdjustmentMagenta=-25,
        LuminanceAdjustmentOrange=-5, LuminanceAdjustmentGreen=-10,
        SplitToningShadowHue=228, SplitToningShadowSaturation=10,
        SplitToningHighlightHue=50, SplitToningHighlightSaturation=12, ColorGradeBlending=60,
        Vibrance=10, Saturation=-8, Clarity2012=-15,
        GrainAmount=25, GrainSize=25, GrainFrequency=50,
    }},
    -- Pattern: warm bright skin; orange lifted in brightness and gently in saturation; warm highlight tone; rolled whites; cyan skies to blue; eased blue; fine grain.
    {id='warm-bright',name='Warm Bright',description='Warm glowing skin, bright golden light',settings={
        ToneCurvePV2012={0,6, 64,68, 128,134, 192,198, 255,240},
        HueAdjustmentAqua=20, HueAdjustmentYellow=-5,
        SaturationAdjustmentOrange=12, SaturationAdjustmentBlue=-15,
        SaturationAdjustmentPurple=-20, SaturationAdjustmentMagenta=-20,
        LuminanceAdjustmentOrange=12, LuminanceAdjustmentYellow=6,
        ColorGradeMidtoneHue=42, ColorGradeMidtoneSat=5,
        SplitToningHighlightHue=48, SplitToningHighlightSaturation=15, SplitToningBalance=10,
        Vibrance=20, Saturation=-5, Clarity2012=-10,
        GrainAmount=15, GrainSize=25, GrainFrequency=50,
    }},
    -- Pattern: cool ambient against warm light; strong cool shadows, warm highlights; greens toward teal and muted; deeper darks; rolled whites; neon calmed.
    {id='cool-cinematic',name='Cool Cinematic',description='Cool shadows, warm highlights, teal greens',settings={
        ToneCurvePV2012={0,8, 64,60, 128,126, 192,194, 255,238},
        ParametricDarks=-10, ParametricLights=5,
        HueAdjustmentGreen=10, HueAdjustmentAqua=25,
        SaturationAdjustmentGreen=-20, SaturationAdjustmentBlue=-8,
        SaturationAdjustmentPurple=-30, SaturationAdjustmentMagenta=-30,
        LuminanceAdjustmentGreen=-10,
        SplitToningShadowHue=225, SplitToningShadowSaturation=14,
        SplitToningHighlightHue=40, SplitToningHighlightSaturation=12, SplitToningBalance=-10, ColorGradeBlending=55,
        Vibrance=10, Saturation=-8, Clarity2012=-10,
        GrainAmount=15, GrainSize=25, GrainFrequency=50,
    }},
    -- Pattern: airy pastel; lifted blacks and raised mids, rolled whites; lighter muted greens and blues; faint cool shadows and warm highlights; soft edges.
    {id='soft-pastel',name='Soft Pastel',description='Airy, light, gentle pastel colour',settings={
        ToneCurvePV2012={0,16, 64,78, 128,138, 192,198, 255,240},
        HueAdjustmentAqua=15,
        SaturationAdjustmentGreen=-15, SaturationAdjustmentBlue=-12,
        SaturationAdjustmentPurple=-20, SaturationAdjustmentMagenta=-20,
        LuminanceAdjustmentOrange=6, LuminanceAdjustmentGreen=10, LuminanceAdjustmentBlue=10,
        SplitToningShadowHue=232, SplitToningShadowSaturation=6,
        SplitToningHighlightHue=55, SplitToningHighlightSaturation=8,
        Vibrance=10, Saturation=-12, Clarity2012=-15,
        GrainAmount=10, GrainSize=25, GrainFrequency=50,
    }},
    -- Pattern: contrast for flat light, built on the parametric regions (darker darks, brighter lights) with rolled whites; vibrance lift; no fade.
    {id='flat-light-contrast',name='Flat Light Contrast',description='Depth and contrast for flat light',settings={
        ToneCurvePV2012={0,0, 64,62, 128,128, 192,194, 255,242},
        ParametricShadows=-5, ParametricDarks=-15, ParametricLights=15, ParametricHighlights=5,
        HueAdjustmentAqua=15,
        SaturationAdjustmentPurple=-15, SaturationAdjustmentMagenta=-15,
        Vibrance=15, Saturation=-5, Clarity2012=-5,
    }},
    -- Pattern: matte fade; strongly lifted blacks, rolled whites; muted colour with neon removed; faint split tone; soft edges; grain.
    {id='matte-fade',name='Matte Fade',description='Lifted blacks, muted faded tones',settings={
        ToneCurvePV2012={0,16, 64,72, 128,128, 192,188, 255,236},
        ParametricDarks=-5,
        SaturationAdjustmentGreen=-15, SaturationAdjustmentBlue=-10,
        SaturationAdjustmentPurple=-25, SaturationAdjustmentMagenta=-25,
        SplitToningShadowHue=235, SplitToningShadowSaturation=8,
        SplitToningHighlightHue=55, SplitToningHighlightSaturation=8,
        Vibrance=10, Saturation=-15, Clarity2012=-15,
        GrainAmount=20, GrainSize=25, GrainFrequency=50,
    }},
    -- Pattern: dark atmosphere; shadows kept genuinely dark, mids lowered, small lift in the lights; dark muted greens and blues; cool shadows; rolled whites.
    {id='moody-dark',name='Moody Dark',description='Dark mids, cool shadows, muted greens',settings={
        ToneCurvePV2012={0,4, 64,52, 128,118, 192,186, 255,238},
        ParametricDarks=-15, ParametricLights=5,
        HueAdjustmentAqua=20,
        SaturationAdjustmentGreen=-25, SaturationAdjustmentBlue=-15,
        SaturationAdjustmentPurple=-25, SaturationAdjustmentMagenta=-25,
        LuminanceAdjustmentGreen=-20, LuminanceAdjustmentBlue=-10,
        SplitToningShadowHue=230, SplitToningShadowSaturation=12,
        SplitToningHighlightHue=45, SplitToningHighlightSaturation=8,
        Vibrance=10, Saturation=-10, Clarity2012=-10,
        GrainAmount=15, GrainSize=25, GrainFrequency=50,
    }},
    -- Pattern: graphic black and white; skin lifted through the orange/red/yellow mix, darker skies and foliage; firm curve with deeper darks and brighter lights; slightly soft edges; fine grain.
    {id='graphic-bw',name='Graphic Black and White',description='Graphic monochrome, bright skin',settings={
        ConvertToGrayscale=true,
        GrayMixerRed=15, GrayMixerOrange=25, GrayMixerYellow=15, GrayMixerGreen=-10,
        GrayMixerAqua=-10, GrayMixerBlue=-15, GrayMixerPurple=0, GrayMixerMagenta=5,
        ToneCurvePV2012={0,4, 64,56, 128,128, 192,200, 255,245},
        ParametricDarks=-10, ParametricLights=10,
        Clarity2012=-5, GrainAmount=10, GrainSize=25, GrainFrequency=50,
        -- Neutral monochrome: a tint left by an earlier colour look or edit is removed.
        SplitToningShadowSaturation=0, SplitToningHighlightSaturation=0, ColorGradeMidtoneSat=0, ColorGradeGlobalSat=0,
    }},
    -- Pattern: rough graphic black and white; skin lifted, very dark skies and foliage; strong parametric contrast with slightly lifted blacks; heavier coarse grain; light vignette.
    {id='grainy-bw',name='Grainy Black and White',description='Gritty high-contrast monochrome, heavy grain',settings={
        ConvertToGrayscale=true,
        GrayMixerRed=20, GrayMixerOrange=30, GrayMixerYellow=20, GrayMixerGreen=-15,
        GrayMixerAqua=-15, GrayMixerBlue=-30, GrayMixerPurple=0, GrayMixerMagenta=0,
        ToneCurvePV2012={0,8, 64,52, 128,128, 192,204, 255,244},
        ParametricShadows=-5, ParametricDarks=-20, ParametricLights=20, ParametricHighlights=10,
        Clarity2012=-5,
        GrainAmount=35, GrainSize=30, GrainFrequency=55,
        PostCropVignetteAmount=-8, PostCropVignetteMidpoint=45, PostCropVignetteFeather=60, PostCropVignetteStyle=1,
        -- Neutral monochrome: a tint left by an earlier colour look or edit is removed.
        SplitToningShadowSaturation=0, SplitToningHighlightSaturation=0, ColorGradeMidtoneSat=0, ColorGradeGlobalSat=0,
    }},
}
L.BY_ID={};for _,look in ipairs(L.LOOKS) do L.BY_ID[look.id]=look end

-- Neutral (Lightroom default) values; anything not listed is neutral at 0.
local NEUTRAL={ColorGradeBlending=50,GrainSize=25,GrainFrequency=50,PostCropVignetteMidpoint=50,
    PostCropVignetteFeather=50,PostCropVignetteRoundness=0,PostCropVignetteStyle=1,ConvertToGrayscale=false}
-- Shape keys: applied as-is when amount > 0 (see header).
local SHAPE={ColorGradeBlending=true,GrainSize=true,GrainFrequency=true,PostCropVignetteMidpoint=true,
    PostCropVignetteFeather=true,PostCropVignetteRoundness=true,PostCropVignetteStyle=true,ConvertToGrayscale=true}
local function shape(key)return SHAPE[key] or key:match('^ColorGrade%a*Hue$') or key:match('^SplitToning%a*Hue$') end
L.isShape=shape
L.neutral=function(key)if key:match('^ToneCurvePV2012') then return {0,0,255,255} end;if NEUTRAL[key]~=nil then return NEUTRAL[key] end;return 0 end

local ranges
local function range(key)
    if not ranges then
        local schema=J.decode(U.read(import('LrPathUtils').child(_PLUGIN.path,'develop.json')))
        ranges=schema.properties
    end
    local r=ranges[key];U.check(r,'INVALID_LOOK','Look uses unknown Develop key '..key)
    return r.minimum,r.maximum
end
local function round(v)return v>=0 and math.floor(v+.5) or -math.floor(-v+.5) end
local function clamp(v,lo,hi)if lo and v<lo then return lo end;if hi and v>hi then return hi end;return v end
local function curve(points,t)
    if t==0 then return J.array({0,0,255,255}) end
    local out=J.array();local previous=0
    for i=1,#points,2 do
        local x,y=points[i],points[i+1]
        local v=math.max(previous,clamp(round(x+(y-x)*t),0,255));previous=v
        out[#out+1]=x;out[#out+1]=v
    end
    return out
end
-- Concrete Develop settings for a look at an amount (0..150).
function L.settings(id,amount)
    local look=L.BY_ID[id];U.check(look,'UNKNOWN_LOOK','No built-in look '..tostring(id))
    amount=amount or 100;U.check(type(amount)=='number' and amount>=0 and amount<=150,'INVALID_ARGUMENT','amount must be 0..150')
    local t=amount/100;local out={}
    for key,value in pairs(look.settings) do
        if key:match('^ToneCurvePV2012') then out[key]=curve(value,t)
        elseif type(value)=='boolean' then out[key]=t>0 and value or L.neutral(key)
        else
            local lo,hi=range(key);local neutral=L.neutral(key)
            local v=shape(key) and (t>0 and value or neutral) or neutral+(value-neutral)*t
            out[key]=clamp(round(v),lo,hi)
        end
    end
    -- A colour look is a colour treatment: applied (amount > 0) to a black and
    -- white photo it switches the photo back to colour. Removing it (amount 0)
    -- leaves the treatment alone.
    if out.ConvertToGrayscale==nil and t>0 then out.ConvertToGrayscale=false end
    return out
end
function L.historyName(id,amount)return 'Lightroom MCP: look '..L.BY_ID[id].name..' '..tostring(amount)..'%' end
function L.apply(a,ctx)
    local C=require 'Catalog';local D=require 'Develop';local V=require 'Validate'
    local amount=a.amount or 100
    local settings=L.settings(a.look,amount);local history=L.historyName(a.look,amount)
    local c=C.active(a);local batch=C.resolveMany(c,a.photo_ids or {a.photo_id},{allow_partial=a.allow_partial})
    local result=D.guarded(c,batch.photos,a,function(current)V.edit(current,settings);return U.sdk(settings)end,
        function(photo,value,current)D.write(photo,value,history,current)end,ctx)
    result.look={id=a.look,name=L.BY_ID[a.look].name,amount=amount}
    result.history_name=history
    return D.mapped(result,batch)
end
return L
