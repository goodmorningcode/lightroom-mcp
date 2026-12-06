# Photographic judgment and anonymous examples

Use this reference when a photographic decision needs depth, not as a checklist for every image. Preset definitions establish writes; finished images suggest visual relationships, not exact sliders or capture methods. The examples are adaptable possibilities to validate against the photograph and brief. Describe techniques without naming creators or claiming to reproduce their work.

For tool choice and a practical decision order, consult [the color workflow](color-workflow.md) only when needed.

## The editorial standard

Make a photograph more purposeful, not merely more processed. Decide what holds attention, what the light contributes and what the image adds to a sequence. A quiet frame can stay quiet; a graphic frame can become bold. Existing darkness, motion, colored light or softness may carry meaning. Technical correction serves that meaning rather than erasing it.

User direction takes precedence over a generic house look. In an open brief, favor a coherent, believable interpretation of the actual scene and established preferences. Do not use that default to weaken a clearly requested expressive grade. When taste is uncertain, avoid speculative high-impact changes and make a useful lower-risk decision instead of asking a long series of questions.

For factual/documentary work, preserve material scene information and the user's editorial standard. For a constructed fashion or conceptual brief, deliberate stylization may be appropriate. A general grade does not authorize removing objects, reshaping people, replacing skies or changing meaningful content. Cropping, geometry and local corrections still require their corresponding scope.

## Five questions that catch regressions

| Question | Look for | Do not impose |
| --- | --- | --- |
| Does the treatment serve the brief and attention? | A readable gesture, subject, light pattern or intended atmosphere; fewer accidental distractions | The subject must always be the brightest object; every image must be dramatic |
| Does the light have convincing structure? | Useful separation of near/far and light/shadow; important highlight detail; deliberate black anchors | A full-width histogram, recovered detail in every shadow, or matching day/night brightness |
| Do the colors relate intentionally? | Plausible skin variation under the light; supporting surroundings; useful accents; materials consistent with the brief | One skin hue or brightness for everyone; every neutral surface numerically neutral |
| Does the finish hold up? | No newly introduced halos, banding, brittle edges, muddy whites or unnecessary loss of texture; grain suited to the viewing scale | Maximum sharpness, pore removal, automatic grain or perfectly clean shadows |
| Does the sequence belong together? | Compatible color relationships, contrast character and texture; intentional changes of pace and light | Identical sliders, identical brightness or one treatment forced over incompatible scenes |

A deliberate departure is not a failure. Distinguish an intentional silhouette from accidentally lost facial detail, a specular lamp from clipped fabric, and genuine motion from sharpening damage. These questions guide visual judgment; they are not an objective beauty score or a numerical optimizer. Readback cannot answer them. Cached or SDK previews can lag edits, so state what the evidence actually supports.

## Shape attention through light

Start with the large tonal relationships. Judge the subject's position within the scene rather than maximizing exposure or recovering everything. Preserve enough dark structure to keep depth. Preserve important highlights without turning bright surfaces gray. Flat light may benefit from midtone separation; hard light may already provide it.

Use global controls for global problems. Do not over-brighten an entire night scene to rescue one face or shift the whole white balance to correct a small patch of foliage spill. When local work is explicitly authorized and supported, make it subtle enough to remain consistent with the light, and inspect the mask's boundaries. Otherwise preserve the convincing global grade and report the remaining local issue.

Do not add recovery, Dehaze or clarity simply because those controls are available. Haze can communicate distance. Deliberately compressed tones can communicate softness. What matters is whether important relationships survive.

## Color: accuracy, plausibility and expression

Faithfulness is not neutral white balance: cool dusk and warm rooms can remain different. Color accuracy requires a suitable reference and delivery context; a web preview cannot certify product or print color. Do not invent a neutral object or neutralize colored illumination without evidence.

Respect different skin tones, undertones and natural local variation. Do not lighten darker skin toward a common target, smooth away identity, or force every face into a single orange band. Check whether global HSL changes intended for walls, foliage or clothing also damage skin. Under colored light, retain its influence while avoiding accidental channel clipping or a cast unrelated to the scene.

Build a palette through relationships. One or two accents can organize a graphic image, but a richly colored scene need not be reduced to two hues. Hue, saturation and luminance are different decisions; lowering blue saturation is not the same as darkening a sky. Camera calibration and profile transforms are different again, and may not be exposed by the connected typed setter.

For an expressive brief, increase or reshape color deliberately. Strong color is not automatically oversaturation. Judge whether separation, important detail and the agreed meaning remain intact. Do not use generic warm highlights/cool shadows as an automatic definition of cinematic color.

## Texture and finish

Separate large tonal contrast from microcontrast and fine texture. Softer local contrast can coexist with clear shape and natural surface detail. “Softer, keep the contrast” should not flatten the whole tone curve; “less grain, same color” should not replace the foundation.

Judge skin, fabric, edges, noise and grain at a useful detail view when those decisions matter, then at the intended output size when known. Do not acquire large previews for a change that does not depend on detail. Avoid claiming a small contact sheet establishes focus, final sharpening or print readiness. Do not export solely to satisfy a routine review unless export is authorized.

Grain, faded endpoints, vignette and softness are optional aesthetic devices. Grain names based on ISO do not require matching the capture ISO. Natural-light softness need not include grain; flash character need not include fade. Inspect presets for hidden masks or geometry effects before using a finishing treatment.

## Example-led choices, not named looks

| Photograph / brief | A useful direction | Main failure to catch |
| --- | --- | --- |
| Hard-sun street with a yellow accent and deep doorway | Keep the shadow geometry and a strong accent; separate important midtones without lifting the entire doorway | Lost gesture, dull skin from HSL changes, unnecessary shadow recovery |
| Cool evening landscape with warm windows | Preserve cool distance and the warm/cool relationship; make only the needed foreground separation | Daylight-like exposure, neutralized dusk, excessive Dehaze |
| Environmental portrait under foliage | Preserve the available-light feeling and natural skin variation; adjust spill locally only when authorized | Global magenta correction, pale/flat skin, plastic texture |
| Direct-flash party portrait | Keep abrupt falloff, lively color and the dark setting; control important bright skin detail | Automatic fade/grain, gray highlights, an unnaturally bright background |
| Bright coast with white fabric | Make midtones luminous while retaining meaningful white texture; keep skin, sea and sky distinct | Dirty whites, implausible cyan water, fixed daylight WB overriding actual light |
| Quiet overcast travel diary | Build enough midtone structure and selective color to keep intimacy and weather | Fading already-flat light or forcing every frame warm |
| Graphic, high-color fashion brief | Let strong contrast and a deliberate palette carry the idea; preserve required garment detail and stated color constraints | Treating boldness as an error, or destroying required material detail |
| Interior or product with an accuracy requirement | Preserve designed light ratios and material relationships; use supplied references for color decisions | Unsupported accuracy claims, global warming, optical presets undoing geometry |
| Monochrome story explicitly requested | Separate skin, clothes and environment tonally; choose clean or textured rendering to suit rhythm | Treating desaturation alone as a finished grade, plugged faces/clothing |

These examples illustrate techniques, not prescribed recipes. They need not become menu options or classifications in the conversation.

## Preset mechanisms

| Mechanism | Transferable lesson |
| --- | --- |
| Exposure/WB fields may be specified or omitted | Zero is a write; omission can inherit the current edit. Re-establish intended exposure/WB after an authorized foundation that overwrites them. |
| Profile/Look-based color | The transform may live outside ordinary sliders. Verify the installed dependency and inspect the render; do not synthesize a proprietary profile from a few values. |
| Softer Clarity with retained Texture | Soft microcontrast does not require loss of all fine detail or large-scale tonal separation. |
| Brighter midtones with compressed upper tones | A luminous rendering can still have controlled highlights; extreme compression can also make whites gray. |
| Shaped curves and selective palette | Faded endpoints, HSL and calibration create different effects. Do not stack them indiscriminately or infer behavior from a preset name. |
| Finishing masks and optical fields | Softness, vignettes or lens character may alter nested corrections and geometry, not just a single global slider. |

Apply one useful foundation only when it helps; the existing edit can be that foundation. Keep experiments comparable and recoverable. Judge the result, not preset prestige, changed-slider counts or the size of the before/after difference.
