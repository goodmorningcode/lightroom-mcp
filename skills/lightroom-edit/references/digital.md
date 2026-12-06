# Digital method (default)

How to edit digital photographs (RAW files) through the Lightroom MCP tools.

Film scans are covered in [film.md](film.md).

**Presets are not the method here.** Don't apply third-party presets to digital RAWs by default. The recurring moves of well-made presets are turned into slider ranges by scene (sections 3 and 4). Use a preset or a built-in look (`apply_look`) only when the person asks for one.

**Status:** rows in section 4 marked *field-tested* were used and checked visually; the rest are starting points to verify.

---

## 1. Philosophy: scene-aware, not one-recipe

There is no universal "film = warm + faded + grain" recipe. Many retain deep blacks, cool ambient light, or relatively clean texture. The strongest common algorithm:

> **Preserve the scene's convincing light, simplify competing colours, and make the intended subject or gesture easy to read.**

Which means, per photo:

- Choose the intended mood first, in ordinary language ("quiet cool evening with warm windows").
- Establish exposure and white balance for the scene. Don't force every histogram into the same range, and don't neutralize intended coloured light (blue hour, practical lamps, golden sun).
- Shape the important tones first, then the palette, then texture and series consistency last.
- Darkness can be intentional. Shadows often remain genuinely dark in strong work; recovering every shadow weakens the geometry.
- Separate **technical correction**, **creative rendering** and **delivery review**, allowing iteration between them.
- **Respect existing edits.** If the photographer already edited a photo (profile/look, curves, masks, crop), leave it unless they ask. If they only made a technical fix (exposure, straightening), keep it and add tone on top.

---

## 2. Editing algorithm

### A. Diagnose and preserve

1. Resolve exact catalog/photo references. Read metadata, current Develop state and a useful-size preview. For a sequence, inspect a contact sheet first, then representative full previews.
2. Classify **subject, lighting, dynamic range, dominant colours, camera/file type, and intended delivery**. State the desired mood.
3. Preserve a recoverable baseline. A safety snapshot before an edit follows the plugin preference (off by default); `create_snapshot` makes one explicitly and `apply_snapshot` restores it. Record existing masks, crop, geometry and profile before changing anything.
4. Establish initial crop/straightening, plausible exposure and WB. Correct unwanted casts while retaining intended coloured light.

### B. Tone, then palette

5. Pick the situation row in section 4 and start from the **restrained** end of each range.
6. Shape broad tone: a deliberate black anchor where appropriate, believable highlights, a clear midtone subject. Read back the settings and inspect a fresh preview **next to the baseline**. Restrained doesn't mean invisible: if the difference can't be seen at preview size, the edit isn't doing its job. Push toward the stronger end of the range.
   - **Shadows + fights Blacks −.** Lifting shadows on a frame whose dark areas are its anchor (black train skirts, dark coats, tree trunks) cancels the black-point move. Use Shadows 0 there, and lift shadows only where shadow detail matters (faces, interiors).
   - **Bright frames often need less exposure, not just less Highlights.** A sunlit colour frame that looks washed gets its density back from Exposure −0.1…−0.3 together with Highlights −30 or more.
7. Only then touch colour, and only to solve something specific: a garish cyan sky, a distracting saturated object, a skin cast. Reduce distracting colours selectively, not by global desaturation.
   - **Tone moves change colour too.** Lower exposure, more contrast and deeper blacks all make colours denser and more saturated. After a strong tone pass, check the colour against section 5 ("one or two colours lead, others support") and usually take Saturation *down* a little. Never add Vibrance or darken a hue's luminance on top of a tone pass that already densified it. That combination makes yellow and orange shout.

### C. Local attention, texture, verification

8. Use local masks for two jobs: fixing identified problems (a face too dark, colour spill, a bright distracting background), and **shaping light** so the photo has a direction and a lead. Never fix a small region with global WB/exposure.
   - **Slight gradients make a flat frame interesting.** A linear gradient of −0.2…−0.3 EV from the top holds the sky/roofline, one from the bottom anchors the base, and a side gradient makes one half recede so one colour or subject leads. Keep each gradient to one or two sliders (Exposure plus Highlights or Shadows), and keep it subtle enough that it reads as light, not as an effect.
   - **Darken with exposure, not saturation.** A saturation cut inside a gradient stacks with any global hue cut and turns colours muddy (orange goes salmon at −12). Stay within 0…−5 there.
   - **AI background mask** (−0.3…−0.4 EV, Highlights −30, Saturation −20…−25) quiets a bright or busy gap behind the subject.
   - Example recipe (brightly painted vehicles in sun): top linear −0.3 EV / Highlights −25 (centre y 0.12, angle 0, feather 0.3); right-side linear −0.3 EV / Saturation −4 (centre x 0.78, angle 90, feather 0.45); bottom linear −0.2 EV / Shadows −10 (centre y 0.9, angle 180, feather 0.2); AI background −0.35 EV / Highlights −30 / Saturation −25.
9. Add grain, softness or vignette **last**, and only when the look calls for it. Judge both at a detail view and at delivery size.
10. Compare fresh previews against the baseline and the intent, using the review guideline in section 5. Judge the sequence together without erasing differences in light.
11. Stop when the mood and checks are satisfied. If **two corrective passes** don't resolve a problem, go back to the tone step instead of piling up compensations.

---

## 3. What well-made presets do

Based on the settings of 57 look presets from three makers, plus 16 single-purpose tools (fade, contrast). No preset is labelled for overcast light or for portraits.

### Moves nearly every preset makes

| Move | How common | Typical value | What it does |
|---|---|---|---|
| Negative Clarity | 55/57; never positive | −10 to −20 | Softens midtone edges; the main "not-digital" cue |
| Highlights pulled | 45/57 | −20 to −30; much lower in bright-daylight presets | Keeps skies and whites from going hard |
| White point of the curve rolled off | 53/57 | output 235–241 | Creamy, unclipped whites |
| Black point lifted (fade) | 34/57 | output 8–16 | Matte shadows; the "film" cue |
| Vibrance up, Saturation flat or down | 46/57 Vibrance > 0 | Vibrance +10…+40, Saturation 0…−20 | Lifts muted colours without overcooking strong ones |
| Grain | 43/57 | 15 default, 25 "film", 50 "old film" | Texture; costs detail at small sizes |
| Post-crop vignette | 0/57 | — | Not part of any look |
| Dehaze | 4/57 | ±5 | Almost never used |

### Signature colour moves

- **Purple/Magenta saturation −40 or lower** (17/57). Removes neon accents from clothing and signage.
- **Aqua hue +30…+40** (31/57) turns cyan skies and water blue. Bright-daylight presets also cut **Blue saturation −10…−65**.
- **Muted greens**: Green saturation −10…−32 (16/57), Green luminance down to −56 in one set.
- **Teal-orange via calibration**: Blue primary −50/−50 with Red primary +20/+20. It's very strong on skies and skin.
- **Skin, two schools.** Warm/bright skin: Orange saturation +20…+50 and/or Orange luminance +10…+53. Muted film skin: Orange saturation −11…−30, Orange luminance −5…−19.
- **Film split tone**: shadows cool (221–245°, saturation 5–14), highlights warm (37–62°, saturation 8–20).

### What the presets don't tell us

- **Flat light.** Every "low contrast" preset *removes* contrast (Contrast −20…−38 plus a faded curve). The only contrast-adding evidence is a parametric curve: Parametric Shadows/Darks/Lights/Highlights −5/−10/+10/+5 (+1) or −5/−20/+20/+10 (+2).
- **Noise.** No preset adds noise reduction, not even the night ones.

### Risky moves to never copy

- **Hard-coded exposure and WB**: some presets write Exposure +0.35…+1.19 and a Custom WB of about 5200 K. That overwrites the photo's own correction and is wrong for tungsten or blue hour.
- **Whites −100** with colour-grade Shadow Luminance −100. Greys every white.
- **Whites from −87 to +49 and Blacks from −42 to +26.** These clip or crush depending on the file.
- **Extreme HSL**: Purple/Magenta saturation −100, Aqua saturation +73, Blue saturation −65.

---

## 4. Starting settings by situation

Ranges run from **restrained** (our default) to **stronger** (only when the mood asks for it). Unlisted sliders stay at 0. WB stays As Shot unless there's an unwanted cast. Saturation and Vibrance stay at 0 unless the row says otherwise.

| Situation | Tone | Colour | Texture / finish | Watch |
|---|---|---|---|---|
| **Sunny snow** *(field-tested)* | Contrast +6, Highlights −18…−22, Shadows +6…+10, Blacks −3…−4, Whites −5 if snow is near clipping | — | — | Snow texture; keep long shadows dark |
| **Bright sun, street / graphic colour** *(field-tested)* | Exposure −0.1…−0.2, Contrast +10…+12, Highlights −30…−40, Whites −10, Blacks −10…−12, **Shadows 0** | Saturation −5…−10, and the loudest hues another −5…−10 (Orange/Red/Yellow on painted metal); Vibrance 0; Aqua hue +10…+30 only if the sky is cyan | Clarity 0…−10 | Tonal density without louder colour; let black parts frame the colour |
| **Overcast / flat city** *(field-tested)* | Exposure 0…+0.15, Contrast +6…+12, Highlights −10…−20, Blacks −4…−8, Whites +4…+8; optionally Parametric Darks −5…−10, Lights +5…+10 | Vibrance 0…+10 | Dehaze 0…+6 only for real haze | Don't fade flat light further; keep the subject separated |
| **Overcast daylight with people** *(field-tested)* | Contrast +6, Highlights −15…−20, Shadows +8, Blacks −4 | — | Texture −8 | Faces readable without flattening the scene |
| **Natural-light portrait** *(field-tested)* | Contrast +4…+8, Highlights −12…−20, Shadows +6…+12, Blacks −3…−5 | Orange saturation −5…+10 / Orange luminance 0…+10 only to fix skin | Texture −5…−10; Clarity 0…−10, never positive on faces | Skin variation under the real light; eyes sharp |
| **Indoor available light / tungsten** | Exposure 0…+0.3, Highlights −10…−15, Shadows +8…+12, Blacks −3 | Keep the room's warmth; correct only a muddy cast (Temp −100…−300 K) | Texture −8 on faces; Luminance NR 10…20 at high ISO | Skin not orange; whites intentionally warm, not dirty |
| **Architecture, bright sky** *(field-tested)* | Contrast +6…+10, Highlights −18…−25, Shadows +6, Blacks −4…−6 | — | Dehaze 0…+4 | Straight verticals; sky gradient; stone colour |
| **Dark practical colour** (coloured glass, neon, interiors) *(field-tested)* | Exposure 0…+0.1, Contrast +4, Highlights −10, Shadows +10, Blacks −3 | — | — | Keep it dark; don't neutralize the coloured light |
| **Night / blue hour** | Expose for light sources; Highlights −20…−50, Whites −10…−40, Shadows 0…+20, Blacks 0…−10 | Keep the blue ambient light; no daylight WB | Luminance NR 10…30, which no preset adds | Lamps may clip; faces readable |
| **Graphic B&W** | Contrast +15…+40, Highlights −15…−40, Whites +10…+40, Blacks −10…−25 | B&W mix: Orange/Red/Yellow +15…+30 to lift skin | Clarity 0…−10; Grain 10…25 only for delivery size | Separation of skin, clothes and background |
| **"Film look"** (only on request) | Point curve black→8…16, white→235…241; Highlights −15…−30 | Purple/Magenta saturation −20…−40; Green saturation −10…−20 | Clarity −10…−20; Grain 15…25 | Optional film split tone (section 3) through the Color Grading keys |

Rows not field-tested are hypotheses built from the preset patterns, scaled down to our restrained default. Promote a row to *field-tested* once it has been used on a set and checked visually.

---

## 5. Review

### General Guideline

Limited dominant colours; selective rather than indiscriminate saturation; intentional brightness hierarchy; warm subjects/light separated from cooler surroundings; attention to series mood. Many images feel soft without becoming flat. Shadows often remain genuinely dark.


### Further principles

- Work with intention, keep natural variation in skin, make local adjustments subtle, use a calibrated display and take breaks for visual judgment. Review skin first, and don't force all skin to one hue.
- For client work keep the grade adaptable; for personal work commit to the grade earlier. The photographer's own edits still take precedence.
- Exposure, white balance and camera calibration are the reasons the same preset looks different on different photos. That's why exposure and WB are set per photo instead of inherited.

### Review questions

Use these as review questions, not as a score:

- Does the image communicate the intended mood and time of day?
- Is the subject or gesture readable without flattening the environment?
- Are skin variations credible under the actual lighting, rather than uniformly orange or magenta?
- Are white/neutral objects intentionally warm or cool, rather than accidentally dirty?
- Is clipping acceptable for the content? A specular lamp and a wedding dress are different cases.
- Are important dark details retained, while nonessential shadows can stay dark?
- Do one or two colours lead, with others supporting rather than competing?
- Do grain, sharpening and softness still work at delivery size?
- Does the series feel related without forcing daylight, interiors and night into identical brightness?

---

## 6. Tooling notes

- `set_develop_settings` writes Basic, HSL, point and parametric curves, Color Grading (`ColorGrade*`, `SplitToning*`), the B&W mix, Calibration, crop/geometry, detail and effects. It does **not** write `Look`/profile or Point Color. Reading a field through `get_develop_preset` is not proof it can be written.
- Snapshots: `create_snapshot`, `list_snapshots`, `apply_snapshot`. Don't feed a full settings object back to the setter to restore; restore the snapshot and read back.
- Mask operations use Lightroom's Develop UI and run one at a time. Avoid concurrent writes to the same photo; check the result before retrying.
- Mask geometry is in the photo as displayed (after orientation and crop): x 0 left to 1 right, y 0 top to 1 bottom. Linear angle 0 = strongest at the top, fading downward; 90 = strongest at the right; 180 = strongest at the bottom; −90 = strongest at the left.
- Mask local ranges: Exposure ±4 EV; most other sliders ±100; Amount 0…200.
- `get_develop_settings` returns a short summary plus the values that are not neutral. Use it to check which photos are already edited.
- `analyze_photos` groups similar photos and names one representative per group: edit the representative, then give the same settings to the rest of the group.
- Contact sheets are for composition and sequence review only. Larger previews are needed to judge skin colour, focus and grain.
- Readback success is not visual success: always inspect a preview after settings changes.

---

## 7. Validation still to do

Before promoting the untested rows in section 4, try them on real sets: the restrained end first, then the stronger end on the same photo, from the same baseline, with a short recorded reason for the preference. The most valuable first tests:

1. **Overcast contrast**: plain Contrast/Blacks/Whites versus the parametric-curve version (Darks −10, Lights +10) on the same flat frame.
2. **Night**: how much Luminance NR files need at ISO 3200+ before faces go plastic.
3. **Indoor tungsten skin**: As Shot versus a −200 K correction on a portrait.
