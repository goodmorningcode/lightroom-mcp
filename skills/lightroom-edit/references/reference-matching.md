# Match a reference

Work from the rendered picture. A pasted image, screenshot or viewable file is enough. For a catalog reference, use `get_photo_preview`. If the image is unavailable, ask for a viewable copy. Choose settings for the target from what you can see in the two pictures.

“Match the colour grade”, “look”, “colours” or “tones” means global tone and colour. “Match the edit” also includes visible local treatment where it suits the target. Preserve its crop, geometry and retouching.

## Read the pictures together

Capture the target with `capture_edit_baseline`, or one representative per edit group. View both frames at a similar size, and see where the eye lands in each. How do light and colour hold it there? Describe the intended result in a checkable sentence, such as “a warm, luminous face against a cool, quiet room.” Compare corresponding areas. A larger area of sky can brighten the frame average even when the faces already match.

Work from the largest meaningful difference, using the cues that matter to the picture.

- **Tone and contrast.** Separate the picture-wide range from contrast within the subject. A dark room and bright catchlights can surround a gently modelled face. Find a genuinely dark area and the tones above it. A raised black floor, open shadow detail and a muted palette are different things, even when all are called fade.
- **Highlights.** Follow a bright textured surface into the light. Check whether detail gradually softens into a highlight or ends abruptly. A white specular glint alone does not establish harsh roll-off.
- **Colour.** Name the dominant colours and compare each one's hue, chroma and lightness independently, including in shade. Read skin and plausible neutral surfaces in light and shadow for casts. A warm highlight and cool shadow need a different treatment from a whole-frame white-balance shift. For monochrome, compare how subjects and colours separate as greys.
- **Detail and local light.** At comparable magnification, distinguish grain in an even midtone from edge sharpness and fine texture. A small screenshot may not resolve these. Observe where glow, haze or local light starts and ends. Look for halos near bright edges, a veil across the room or a gradual darkening toward the corners.

### Use measurements when they help settle a decision

With the active `catalog_id`, call `analyze_photos` with `photo_ids` and `include: ["color"]` for catalog previews. The same call accepts up to five reference JPEGs in allowed folders through `files`. For a pasted-only reference, compare by eye. The colour readout summarises the whole frame at up to 256 pixels on the long edge.

| Field in `col` | What it measures | How to use it |
| --- | --- | --- |
| `t` | Luma percentiles 1, 5, 25, 50, 75, 95 and 99 on a 0–255 scale | Check darks, midtones and highlights against comparable objects. A large area of sky can shift these numbers. |
| `c` | Mean chroma | Check an impression of overall colour intensity when both frames contain similar colours. |
| `n` | Dark, midtone and light near-neutrals, each as `[share %, a, b]`. Positive a leans magenta, negative a green, positive b yellow and negative b blue. | Locate a possible cast, then check a plausible neutral in the relevant light. |
| `h` | Red/pink, orange, yellow, green, cyan, blue and purple, each as `[share %, L, chroma, hue°]` | Compare lightness, intensity and hue for colours that matter in both frames. The orange group can include skin, brick and wood together. |

Oklab lightness, chroma and a/b values use a ×100 scale. A group under 1% of the frame appears as `0`. Use the pictures themselves for subject contrast, highlight transitions, grain, edge detail and local light.

## Fit and check the target

Set exposure and white balance for the target's light, then shape broad tone with Basic controls or a curve. Use HSL for a colour-range difference, Color Grading for a cast that varies by tone, and local adjustments only when a whole-edit match calls for them. For example, if both faces have similar brightness but the target's room competes with the subject, preserve face exposure and identify what draws the eye. If green walls are too vivid, reduce green saturation. If only a bright patch needs attention and the request covers local work, adjust that patch. If dark percentiles suggest a lifted floor, inspect an actual dark object first. A brighter room may explain the number without requiring faded blacks.

Apply the decided global changes together with `set_develop_settings`. For a series, use the [batch workflow](batch-execution.md) for the shared treatment, fitting exposure and white balance to each photo and placing any needed local work on the appropriate area.

Follow the review preferences. When comparison is enabled or requested, view the edited target beside the reference at a similar size. Check the subject first, then the shadow floor, highlights and dominant colours. Correct the largest visible mismatch and stop when the treatment reads consistently across the scenes. Describe the result as a visual match and mention a material remaining difference, such as harder light on the target's face.
