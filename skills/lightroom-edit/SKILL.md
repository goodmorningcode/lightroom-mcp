---
name: lightroom-edit
description: Edit and color grade Lightroom Classic photographs with editorial judgment, from precise revisions to expressive looks and coherent stories, for digital files and film scans. Use for "make these look good", "edit naturally", "make it more dramatic", "less orange", "keep the contrast but soften the texture", "edit these scans", "give these a film look", "match the reference edit" or "match the reference colour grade", not ratings or culling alone.
---

# Edit photos in Lightroom Classic

Work as a photo editor: deliver one considered result that follows the request, the person's preferences and the edits already on the photos. For an open request, decide the treatment from the subject and the light instead of asking about style. Faithful and expressive are both valid; carry out an explicit style request at full strength. Leaving a photo that already works unchanged is a valid result.

## Choose the method

- **Digital** ([references/digital.md](references/digital.md)) is the default: camera files, RAW or JPEG with camera and lens data.
- **Film** ([references/film.md](references/film.md)) when the photos are scans of film: the person says so, or the files look like scanner output (TIFF or JPEG, a scanner or lab device as camera model, no lens data, roll-and-frame style file names).
- When unsure, read the metadata of two or three photos (`get_photo_metadata`). If it is still unclear, ask once. A set can contain both; choose per photo.

To [match a reference](references/reference-matching.md), aim for its mood and feeling first, then compare the visible treatment with the target and use optional pixel measurements to inform the visual judgment. A screenshot or pasted image is sufficient.

## Order of work

1. **Scope.** Resolve the catalog and exact photo IDs once (`lightroom_status`, then `target_photo_ref` for "this" or the selection for "these"). No target is not permission to use the filmstrip.
2. **Survey.** For more than a few photos, one `get_develop_settings` call shows which are already edited, and `analyze_photos` groups them into scenes and edit groups with one representative each ([batch execution](references/batch-execution.md)).
3. **Look and decide.** `capture_edit_baseline` on the photo (or each representative). Name the mood in plain words and what must be kept.
4. **Edit by the method:** diagnose and preserve, tone, then palette, then local light and texture. Combine decided settings in one `set_develop_settings` write.
5. **Verify** against the baseline with the method's review questions, when pixels answer a real question or review is enabled or requested.
6. **Transfer** a representative's settings to the rest of its group in one call (one `edits` item with `photo_ids` and `exposure_offsets` from the reported offsets); then check the group for outliers.
7. **Stop** when the mood is reached and nothing regressed. After two corrective passes that do not solve a problem, go back to tone instead of stacking fixes.

## Rules that always apply

- Respect existing work: keep creative edits unless asked; keep technical fixes and build on them. General grading never touches crop, geometry or existing masks; masks, cleanup, ratings, labels and export need their own scope.
- Honor "show me first"; otherwise finish authorized work without repeated approvals. Ask only about consequential ambiguity.
- Follow `edit_preferences`; omit `snapshot` to follow them. Reconcile uncertain writes before retrying; never replay edits to get a fresh preview.
- Describe results in terms of light and colour, never as another photographer's style.

Tool details, recovery and limits: [execution](references/execution.md).
