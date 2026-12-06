# Changelog

## Unreleased

- [62 tools](docs/TOOLS.md) (was 54): `list_folders`, `create_virtual_copy`, `apply_auto_adjustments` (Auto tone and white balance without changing the selection), `apply_look`, `list_snapshots`, `apply_snapshot`, `delete_snapshot` and `analyze_photos`.
- `set_develop_settings` adds 43 typed keys: Color Grading wheels, B&W mix, Calibration, defringe/chromatic aberration, lens vignetting and profile scales, perspective offsets and post-crop vignette highlight contrast.
- `search_photos` filters by camera, lens, ISO, focal length, aperture, shutter, minimum rating, flag, colour label, edited, file type, virtual copy, folder (optionally with subfolders), collection ID and free text.
- `list_folders` shows the folder tree; `create_virtual_copy` makes virtual copies and restores the selection.
- `list_collections` returns IDs and can include smart-collection rules; `create_collection` can create a collection set.
- `analyze_photos` measures exposure, focus (whole frame and sharpest region, ranked within the call), near-duplicates and scene/edit groups (capture time, camera, colour and layout, EV100 with per-photo exposure offsets) for up to 200 photos from Lightroom preview pixels, without returning images. Compact output by default; `detail` gives full numbers.
- `apply_look` applies one of ten built-in looks (clean soft, muted film, warm bright, cool cinematic, soft pastel, flat light contrast, matte fade, moody dark, graphic and grainy black and white) to one photo or up to 1000 in one call, scaled by `amount` (0 removes it, up to 150). Looks only change point and parametric curves, HSL, Color Grading, Calibration, presence, grain and vignette, never exposure, white balance or basic tone.
- Writing `ConvertToGrayscale` (looks, `set_develop_settings`, `copy_develop_settings`) on a raw file writes Adobe Monochrome or Adobe Color in the same step when the profile disagrees, so black and white really renders in black and white (verified for raw files); a profile that already matches, or one the caller supplies, is kept. A result is only `applied` when the profile agrees. Photos left with the flag set but a colour profile are repaired by the next write.
- `apply_look` with an `amount` other than 100 no longer reports a readback mismatch on photos left black and white; a mismatch names the differing keys.
- Copying all settings from a photo whose profile carries an older version stamp no longer reports `uncertain`: Lightroom restamps the profile version on write, and the readback now ignores that stamp only.
- The two black and white looks set Split Toning and Color Grading midtone/global saturation to 0, so a tint left by an earlier colour look or edit no longer colours the monochrome result.
- Photo IDs that are not photos in the catalog are rejected with `PHOTO_NOT_FOUND` by every tool.
- `changed` no longer lists keys Lightroom stopped reporting as `null`.
- Masks and cleanup tools wait for Lightroom to finish switching to Develop and selecting the photo before changing anything, so the first call after other work no longer fails with `DEVELOP_CONTEXT_CHANGED`.
- `list_develop_presets` without arguments reads only folder names and counts; preset lookups reuse a short-lived index.
- Develop writes appear as named "Lightroom MCP: ..." steps in Lightroom's History panel.
- Single-photo Develop writes without snapshots save one fewer progress file.
- Mask geometry is now given and returned in displayed coordinates (after rotation and crop, 0..1 from the top-left of the photo as previewed); linear `angle` 0 is strongest at the top, fading downward. `space: "native"` keeps the old uncropped native form. `geometry.type` is optional, `list_masks` returns radial/linear geometry, and results flag `geometry_approximate` when perspective/Upright is active.
- `create_mask` can add, subtract or intersect a subject, sky or background component on an existing mask (`mask_id` + `operation`). A briefly incomplete mask list during detection is no longer reported as a failure; a timeout reports the mask count before and after.
- Shorter mask tool descriptions.
- Much smaller results. Catalog IDs are 8 hex characters (they change if the catalog file moves); photo references are Lightroom's local number (`4127`), and `<catalog_id>:<n>`, paths and file names still work as input. Develop writes return `state`, `updated` and grouped `results` with the changed keys and values (37 identical writes: 314 KB to 0.3 KB); operation IDs, snapshots and timings appear only when a write is not clean or with `detail: true`. `get_develop_settings` returns a summary of non-neutral settings by default, `keys` for chosen ones and `detail: true` for everything (one photo: 8 KB to 0.35 KB; 80 photos: 676 KB to 9.5 KB). Photo lists return reference, file name and only non-default rating/flag/label/virtual-copy facts, with optional `fields` and the shared folder once (50 rows: 20 KB to 2.4 KB). Previews and contact sheets drop diagnostics unless a cell failed or `detail: true` (24 cells: 9 KB to 1.3 KB). Nulls, empty lists and false values are omitted. Sheets and query IDs last 60 minutes, and later sheet pages keep the first page's size.
- `set_develop_settings` edits take a group: one `edits` item with `photo_ids` gives the same settings to every listed photo, and `exposure_offsets` adds per-photo stops (the `o` values from `analyze_photos`) so a representative's edit transfers to its group in one call. `relative: true` adds values to the current ones, clamped to each key's range. Each photo is read once before writing. Unknown keys and out-of-range values name the key, its range and the nearest known key.
- `apply_photo_decisions` items take `photo_ids` for the same rating or flag on many photos; the dry-run plan is shown grouped by change.
- `list_develop_presets` returns folders with counts first; `folder` or `query` returns that folder's presets or name matches, paged (the full list for about 700 presets was 133 KB).
- Previews, comparison images and baselines are never larger than the requested `size`; Lightroom's larger thumbnail levels are resized before they reach the assistant.
- Tool definitions are 64% smaller (117 KB to 42 KB): the Develop key list appears once as a compact key-and-range text, validation-only schema details and output schemas are no longer sent, shorter descriptions. Validation is unchanged.

## 1.0.0

First public release.

- [54 tools](docs/TOOLS.md) for an AI assistant to work in Lightroom Classic: find and inspect photos, edit Develop settings and curves, presets, masks and cleanup spots, ratings, labels, keywords, metadata, collections, import and export.
- Runs on macOS (Apple Silicon and Intel) and Windows (64-bit) with Lightroom Classic 14 or newer.
- One-command setup: `npx -y @arc-photo/lightroom-mcp@latest` installs the Lightroom plugin and starts itself; also available as a Claude Desktop extension (`.mcpb`) and as a ZIP with a double-click installer.
- Updates itself: a newer version replaces an older idle background helper automatically.
- Batch edits for up to 1000 photos per call, contact sheets and before/after comparisons from Lightroom's existing previews.
- Exports run as tracked jobs that can be listed, retried and cancelled.
- Local only: no account, no upload, no network port; file access limited to folders you allow.
- `stop`, `restart` and `doctor` commands for the background helper.
