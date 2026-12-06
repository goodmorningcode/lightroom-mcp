# Recovery and API details

Use the connected tool schemas and returned `edit_preferences`. Automatic snapshots, conflict checks and final visual review default off; explicit supported overrides still apply. Reuse known state and successful readback instead of repeating discovery. These are execution constraints, not an aesthetic recipe.

## Photo identity and evidence

`lightroom_status` supplies catalog identity/preferences. `get_selected_photos` returns no photos without an explicit target; its `query_id` freezes membership, order and active target for five-minute paging. Retain the returned exact references for the task. An expired query requires re-establishing scope, not adopting a different selection. Older servers may expose filmstrip rows without a target; require `has_target_photo` before treating those as selection.

Native previews and contact sheets return MCP image content. CLI `call` instead returns JSON with base64 image data; that is an output format, not a broken preview. Default `auto` uses bounded filesystem/SDK previews without export rendering. `fast` and `auto` report freshness as unverified. Legacy `fresh` returns `FRESH_PREVIEW_UNAVAILABLE`; it does not trigger an export.

| Tool | Use |
| --- | --- |
| `capture_edit_baseline` | Capture the starting image and full observed settings/preferences together; retain its `comparison_id` across revisions. |
| `compare_photo_edit` | Render Current beside stored Initial and Previous accepted. Use when it informs another decision or the requested review. |
| `accept_edit_comparison` | Save an inspected candidate as the previous reference using its exact `candidate_id` and `expected_accepted_id`. It never applies/restores an edit or grants human approval. |
| `get_develop_settings(photo_ids)` | Fetch missing current state in bulk, at most 100 references. Check omitted/failed rows and retry only those reads. |

Initial stays fixed, including edits that existed before the task. New comparisons replace an unaccepted candidate; conflicting acceptance fails. Repeating the same successful acceptance is safe. Evidence survives reconnects for 24 hours after capture, with at most 32 simultaneous baselines. When unavailable, retain task-held before images/settings and disclose that they are not persistent comparison sessions. Never reset/reapply edits or capture a later appearance to manufacture the original before image.

A settings readback proves observed values, not rendered quality. A preview timestamp does not prove it includes the latest write. On missing previews, inspect the receipt, do other useful work, then retry only missing images/cells once. Preserve successful evidence. If still unavailable, hand visual review to the human; never move selection, repeat edits or recreate masks to obtain pixels. With final review off, do not add an extra final preview merely for sign-off. An intermediate comparison must answer a real unresolved visual question, not disguise a disabled final review. With review enabled or explicitly requested, reuse equivalent evidence from after the last write or inspect one final comparison. The client preference does not make pixels verified fresh. When pixels are unavailable or appear inconsistent with readback, do not compensate with additional edits based on that suspect image; report the limitation.

An exact absolute setting can use a direct write; a relative adjustment needs the current value. This path can confirm application, not photographic quality. A new autonomous visual grade needs an inspectable starting image: without it, preserve the photograph and resolve the missing evidence rather than inventing a treatment from metadata. Useful existing evidence can be reused within its known scope and freshness limits.

## Recovery

Omit `snapshot` to follow preference. `create_snapshot` adds a Lightroom recovery point, but there is no general snapshot-restore or virtual-copy creation API. Comparison evidence also cannot restore state.

For a narrow typed change, retain original values and the last verified values of the changed keys. On “go back”, read current state and restore only those keys with `set_develop_settings`, using the last verified values as `expected_settings`. Reconcile intervening changes instead of overwriting them. A supported partial rollback can reduce an observed regression; accepting an earlier comparison cannot perform that rollback. This requires the original values to exist and be accepted by the setter; it cannot remove new keys or arbitrary nested/profile/mask state. Keep original baseline and previous adjustment state distinct.

A full Develop read is not a valid typed setter payload. `copy_develop_settings(source_id, target_ids, settings)` copies an explicit supported subset; omitting `settings` copies full nested state and can replace geometry/local work. Full-copy recovery needs a suitable preserved source and verification, including removal of nested state added after the baseline. Do not promise exact restoration without that evidence. For broad alternative trials, use an existing verified copy of the same source or Lightroom's snapshot UI through an available UI tool with known state.

Optimistic preconditions help detect conflicts but cannot exclude a manual edit racing the call. Preserve human work, reread after intervention and inspect outcomes before claiming restoration. After a timeout, reconcile the reported operation receipt/job and current state before another write. Some operations use receipts rather than export jobs. Never release an orphan claim while Lightroom is active or automatically replay an unknown outcome.

## Presets and supported controls

The setter/checkpoint accepts the current typed global allowlist. It does not accept arbitrary Look/profile objects, calibration primaries, Color Grading wheels, Point Color structures or mask structures. HSL and supported master/RGB point curves remain available; they are not exact replacements for all those controls. See [the color workflow](color-workflow.md) for task-appropriate choices. Resolve actual preset UUID/scope for preset-defined state; do not invent setter keys or an Amount control. `get_develop_preset(include_settings: false)` supplies compact field effects; use full settings only when needed. Field presence and `availability: not_checked` do not prove a dependency works. [Preset guidance](passes-and-presets.md) covers explicit zeros, dependencies, recovery and transfer.

Same-photo dependencies remain sequential. Batch copies need explicit keys when preserving unrelated state. Different decided corrections can use `set_develop_settings(edits)`; inspect every outcome. The single `expected_settings` on a preset/copy call applies to every target, whereas heterogeneous edits can carry individual preconditions. Chunking is not atomic rollback. See [batch guidance](batch-execution.md) for optional execution helpers.

## Requested local work

General grading preserves local corrections. Use masks/cleanup only within requested local scope, including indirect preset/full-copy effects. A requested local result, such as brightening a face without changing its surroundings, establishes relevant local scope; the user need not name a mask tool. A generic “make it look good” does not authorize cleanup, reshaping or unrelated local work. The tools share Lightroom's Develop UI and serialize across clients. Complete related settings/geometry before a decision preview; new gradients are neutral until an effect is applied. Local SDK ranges differ from global sliders. Use actual schemas and returned preconditions, and inspect coverage/strength when useful pixels are available. AI detection may find no region.

For positioned gradients, `create_mask` accepts `radial` or `linear` with explicit geometry. Coordinates are normalized uncropped native-image coordinates, before orientation/crop/perspective. Map a preview into that space; do not guess an unresolved transform. Radials use center, full width/height, clockwise angle and feather percentage. Linears use center, clockwise full-to-zero direction and feather transition length in image-height units; `angle:90` fades downward. For revisions, pass current geometry from `get_mask_settings` as `expected_geometry` to `set_mask_geometry`, preserving other masks/settings.

Cleanup tools manage existing corrections. Drawing new cleanup strokes and applying red-eye/pet-eye corrections still requires manual interaction. Report remaining local work accurately. Export only within the requested scope and destination.
