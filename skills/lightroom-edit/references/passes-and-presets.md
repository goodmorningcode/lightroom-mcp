# Presets, references and reusable treatments

Presets are optional mechanisms, not a required stage or a substitute for judgment. Use this reference for a requested preset, reference matching, alternative foundation or reusable sequence treatment. An existing edit can already be the best foundation. For ordinary global revisions, work directly.

## Choose one direction, not a catalogue of options

Take the brief and visible photograph seriously. Preserve light, identity and existing decisions that work. Translate an approved reference into relationships: subject/background brightness, highlight shape, density, palette, texture and degree of stylization. Do not copy another scene's exposure/WB, lighting, skin values or presumed slider recipe. If the reference depends on different light or capture conditions, take the useful relationships without promising a reproduction.

When the request is open, choose one plausible treatment from the scene and established preferences. Do not browse hundreds of presets or render alternatives merely to appear thorough. Inspect a small relevant shortlist only if it can change the decision; compare alternatives only when the uncertainty is consequential and recovery is available. A narrow “less orange” revision is not permission to audition another foundation.

Describe character anonymously in terms of light, color, tone and finish. Exact installed preset names/UUIDs may still be reported when necessary to identify an operation; do not rename stored identifiers or imply their author created the resulting photograph.

## Inspect before applying

Resolve the exact UUID and scope; names can collide. `get_develop_preset(include_settings: false)` returns compact effects and dependency fields. Read full settings only when needed, and reuse unchanged inventory during the task. Refresh after a known change or failed identity resolution.

| Inspect | Implication |
| --- | --- |
| Specified and omitted fields | Explicit zero writes a value; omitted fields can inherit earlier edits. |
| Exposure, WB, curves and process state | A foundation can replace corrections or coupled curve settings. Preserve the intended technical state, not an assumed order of sliders. |
| Profile/Look and calibration | Installed assets and camera compatibility may matter; `availability: not_checked` is not proof they work. |
| Masks, geometry, vignette and detail | A preset can exceed grading scope or undo local/geometry work indirectly. Inspect the full payload when compact coverage leaves this uncertain. |

Field coverage is not a visual quality prediction. Check which presets are actually installed or invent a universal Amount control. Strong preset values are not automatically wrong, and small values do not guarantee a subtle render.

## Apply and refine with evidence

Keep Initial and the state needed by the agreed recovery route. `capture_edit_baseline` records evidence, not undo; snapshots have no general restore API. A full Develop read cannot be replayed through the typed setter. Read [recovery limits](execution.md) before a trial that changes arbitrary profiles, geometry or nested state. Compare candidates from equivalent recoverable baselines or verified existing copies, never by stacking competing foundations.

Apply an intended broad foundation before fine individual corrections; a rough exposure/WB adjustment can come first when it is needed to judge that foundation. Use [the color workflow](color-workflow.md) for the subsequent decisions, not as a compulsory panel sequence. Then solve the photograph's actual remaining problems in a combined write where possible. Recheck exposure/WB if the preset replaced them. Do not follow every preset with the same highlight, shadow or grain correction. If the result needs repeated compensations, reduce or replace the problematic foundation through a verified recovery route; do not accumulate an unrelated second look over it.

“Apply this preset” to exact photos authorizes that application, not additional creative refinement. “Edit these using this preset” authorizes appropriate refinement within the grading scope. If a preset's side effects conflict with explicit exclusions, do not apply it silently; use supported scoped adjustments or resolve that material conflict. Honor “show me first” before additional target writes. Existing authorization does not need repeating.

Use settings readback and relevant visual evidence. Where comparisons are available, preserve the best inspected reference and stop when the brief is satisfied without a material regression. A saved reference is not saved Develop state. Final review follows preferences; avoid duplicate image cycles.

## Save only when reuse helps

Choose shared settings deliberately. Exposure, WB, geometry, local corrections and scene-dependent detail normally remain individual. Include them only when intended and validated. Preserve explicit zeros and coupled controls; a shared recipe is not simply every nonzero or changed key.

`create_develop_preset(photo_id, preset_name, settings)` captures explicit supported keys into a new named version. Keep its UUID/scope and reuse returned settings when `settings_verified: true`; otherwise inspect that exact UUID without recreating it. Use technique/light names, not claims to reproduce another editor's signature.

The typed setter/checkpoint cannot capture arbitrary Look/profile objects, calibration primaries, grading wheels or masks. A required original preset plus supported overrides is an ordered recipe, not native inheritance or a guaranteed standalone export. Validate on a representative and a transfer-challenging authorized frame; inspect excluded settings and record per-image correction separately.

Reuse a base across compatible photographs; add a variant only for a recurring difference. Base, variant and individual overrides are absolute values, not additive layers or a universal strength percentage. Exclude completed frames instead of reapplying the chain. Keep concise purpose, included/excluded keys, dependencies, tested conditions and exceptions.

Export only when requested. It copies an available backing file with its existing format; it does not guarantee XMP or installation elsewhere. Plugin checkpoints are hidden in the Develop panel. Follow [batch guidance](batch-execution.md) for exact membership and per-photo outcomes.
