# Match a reference

Use the rendered picture. A screenshot or pasted image is enough. For a catalog reference, use `get_photo_preview`. Treat the reference as a visual goal and choose settings for the target's own light.

“Colour grade”, “look” and “tones” mean global tone and colour. “The edit” can include visible local work. Honour a global-only or no-masks request. Preserve the target’s crop, geometry and retouching. Begin from a clean baseline when the person asks for a fresh version.

## Read the light and mood

Capture the target with `capture_edit_baseline`. View both pictures at a similar size and describe the reference in one sentence that you could check against the edit. Identify what draws the eye, where the picture gets its contrast, and which colours carry the feeling.

Compare like with like. Look at lit and shaded parts of a face, rock face or neutral surface before comparing frame averages. A larger area of sky changes the average even when the subjects match. Notice what comes from the source light and composition. Broad daylight can take on the colour relationships of a reference shot in a narrow shaft of sun while retaining broader patches of light.

## Match tone before colour

1. **Place the subject in the tonal range.** Fit exposure to the target, then decide what should stay dark and which bright surfaces should retain texture. Judge overall contrast and contrast within the subject separately. Keep deep shadows when they anchor the picture. Lift only the detail that matters. Check a genuinely dark object before lifting the black point. A raised black point, open shadows and muted colours each produce a different kind of softness.
2. **Shape the transition into highlights.** Compare an actual bright surface, such as a cloud or fabric, across its lit edge. Use Highlights, Whites or the upper part of the curve to hold texture and soften the transition where the reference calls for it. If the tone change is substantial, inspect it before choosing the palette. A denser grade often makes colour feel stronger on its own.
3. **Build the palette around one or two colours.** Fit white balance to the light and preserve deliberate casts. Compare the hue, brightness and saturation of the meaningful colours separately. Use HSL when a colour range needs to change and Color Grading or RGB curves when warmth or coolness varies with tone. Warm rock or grass can need amber through the brighter midtones while shaded rock stays blue-green. Check whether the warmth reaches the surfaces that carry the picture and whether the sky still reads naturally. Check the actual grass for muddy yellow-green before pushing the hue further.
4. **Finish selectively.** Judge grain, edge detail and haze at comparable magnification. Add them only when the visible match improves. For a whole-edit match, place any local adjustments on the target where its light calls for them.

Start with restrained moves and push them when the difference still reads clearly at viewing size. Combine settings whose effects can be judged together in one `set_develop_settings` call. For a series, use the [batch workflow](batch-execution.md) for shared treatment and fit exposure and white balance per photo.

## Measure when it can settle a decision

With the active `catalog_id`, `analyze_photos` with `photo_ids` and `include: ["color"]` measures catalogue previews. The same call accepts up to five reference JPEGs in allowed folders through `files`. For a pasted image, compare by eye. The colour readout summarises the whole frame at up to 256 px on the long edge.

- `t` gives luma percentiles 1, 5, 25, 50, 75, 95 and 99 on a 0–255 scale. Use them to check the tonal range when the pictures contain comparable areas.
- `c` gives mean chroma. `n` gives dark, middle and light near-neutrals as `[share %, a, b]`. Positive a leans magenta and negative a green. Positive b leans yellow and negative b blue.
- `h` gives red/pink, orange, yellow, green, cyan, blue and purple groups as `[share %, L, chroma, hue°]`. Compare shared colours and check the actual objects in the preview. Orange can include skin, brick and wood together.

Oklab lightness, chroma and a/b values use a ×100 scale. A group under 1% appears as `0`. Use the pictures themselves for subject contrast, highlight transitions, grain and local light.

## Check the edit

Follow review preferences. When a comparison is useful, look at the current image beside the reference and baseline. Check the subject first, then the shadow depth, highlight detail and dominant colours. Correct the largest remaining mismatch. If repeated colour or texture changes leave the picture with the wrong weight, revisit the tone. Describe the result in terms of visible light and colour and mention any material remaining difference.
