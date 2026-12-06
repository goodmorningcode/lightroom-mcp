# Edit a sequence

A sequence shares a visual language, not identical sliders. Keep differences in weather, place, light and pace. Rating, labelling, resequencing and export are not part of grading.

## 1. Survey once

1. Freeze the exact photo IDs and pass them to every call.
2. `get_develop_settings(photo_ids)` (summary by default): note which photos already have edits and leave creative edits alone unless asked.
3. `analyze_photos(photo_ids, include: ["exposure","sharpness","duplicates","scenes"])`: scenes and edit groups with a representative (`rep`), members (`m`), exposure offsets (`o`), clipping verdicts and near-duplicates sharpest first. Up to 200 photos per call.
4. A small contact sheet when a visual overview helps; open larger previews only where skin, focus or texture decides something.

Groups are a starting point. Split a group if a member is visibly in different light, a different camera response or a key exception (a face, a white garment).

## 2. Edit each representative while looking at it

Edit the representative of each edit group with the chosen method ([digital](digital.md) or [film](film.md)), using `capture_edit_baseline` and comparison as for a single photo. In a larger set, also check one frame likely to expose a transfer failure. Settle exposure and white balance per representative before judging shared colour.

## 3. Transfer to the group in one call

Give the representative's settings to the rest of its group as one `edits` item: `photo_ids` lists the members, `settings` holds the representative's tone, colour and texture values, and `exposure_offsets` copies `o` from `analyze_photos` (each offset is added to that member's Exposure; members without one get the same value). Several groups go in one `set_develop_settings` call, one item each. Keep white balance, crop, geometry and masks individual unless deliberately shared. `copy_develop_settings` with an explicit key list works when no per-photo exposure change is needed; never omit the key list, since a full copy replaces crop, transform and masks.

Exclude photos already finished. Inspect every per-photo outcome; handle failed or uncertain ones separately and reconcile before retrying.

## 4. Check and correct exceptions together

Look at the group on a contact sheet with the same membership. Check skin, white objects, sky and foliage, contrast and texture for outliers. Collect the corrections and submit them in one `edits` call; a nudge such as "a little warmer" or "half a stop brighter" is simplest as a `relative: true` item (values are added to each photo's current ones). Keep intended variation; do not average every frame toward the representative. Stop when the set is coherent and no outlier remains. A sheet does not prove fine detail or print readiness.
