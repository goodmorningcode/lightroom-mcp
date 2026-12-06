# Edit a coherent photographic sequence

A sequence should share a visual language, not identical sliders. Preserve differences in weather, location, light and narrative pace. Do not resequence, rate, label, discard or export photographs as an incidental part of grading. Those actions need their own scope.

## See the scope without delaying the first decision

Freeze exact catalog-scoped references once and pass them to every sheet/write. Reuse preferences, current metadata, baseline settings and successful readback. Fetch only missing state with `get_develop_settings(photo_ids)`, up to 100 photos per call; inspect omitted/failed rows and retry only those reads. Full metadata is not a prerequisite for a visual grade.

Start a small native contact-sheet page when it improves time to the first useful view; inspect ready images as disjoint pages complete. Cover the frozen scope before broadly transferring an untested treatment. Do not assume an early sample represents every photo. At most two independent evidence calls may overlap; finish a photo's pending evidence before writing it. Keep page membership fixed for matching after sheets. Open larger views only where skin, focus, texture, transitions or another material decision requires detail.

Group by visible transfer compatibility: lighting, existing processing, camera/profile response and important exceptions. Capture time can suggest candidates when already available, but is not proof of matching light. The helper's 45-second consecutive-gap heuristic is optional, needs aligned clocks and does not replace visual judgment. A group does not need its own preset or saved recipe.

## Establish character on representative photographs

Choose an anchor that clearly expresses the intended sequence and a frame likely to expose a transfer failure: a face, white garment, difficult lighting or a different camera response. Keep their starting images/settings. For larger batches, task-held before sheets supplement limited persistent comparison sessions; do not claim every frame has its own session. Evidence is not recovery.

Choose one coherent treatment from the brief and scene evidence. Stabilize each representative's exposure/WB and major tonal relationships before judging shared selective color. A profile or substantial WB change can invalidate earlier palette decisions; see [the color workflow](color-workflow.md) when needed. Protect the visual features that give each frame meaning. Compare representatives where a real decision or enabled/requested review requires it. A settings match does not establish visual transfer. If transfer cannot be assessed, prefer conservative per-image supported corrections or report the limit rather than asserting uniform success.

A requested look and exact group authorize work on that group. Honor “show me first” before touching further validation/batch frames. Do not add approval gates for already-authorized work.

## Transfer once; correct exceptions together

Share selected tone/color/texture decisions only where they work. Leave exposure, WB, geometry, masks and capture-dependent detail individual unless deliberately included and validated. Use an explicit supported key subset, a validated exact preset or heterogeneous `set_develop_settings(edits)`. Never omit copy keys merely to save effort; full copies can replace unrelated work.

Combine independently decided per-photo adjustments, inspect every outcome and exclude successfully completed representatives. Batch chunking is not atomic rollback. Handle missing/failed/uncertain outcomes separately; reconcile before retrying and never replay an unresolved write as pending work.

When after evidence informs a correction or review is enabled/requested, inspect matching sheets with the same membership. Check for outliers in skin, white objects, sky/foliage, contrast and texture; open detail only where needed. Gather the visible corrections in one pass and submit them together. Do not repeatedly reopen satisfactory frames or require individual user approval for them. Maintain intentional sequence variation rather than equalizing histograms or averaging every frame toward the anchor.

Stop when the requested character is coherent and available evidence reveals no material regression. Extra work needs an identified problem. Final review follows preferences; equivalent after evidence already serves it. A sheet does not certify every frame's fine detail or publication readiness. Preserve successful cells, retry missing pixels after useful work, and disclose freshness limits. Do not use exports as an unrequested preview fallback.

## Optional saved-artifact helpers

The bundled `scripts/batch.py` is standard-library JSON processing. It does not connect to Lightroom or choose edits.

| Need | Command |
| --- | --- |
| Compact context from current full metadata | `python3 scripts/batch.py prepare --scope scope.json --metadata metadata.json --output cache/` |
| Frozen contact-sheet jobs | `python3 scripts/batch.py evidence --scope scope.json --kind sheets --first-page-size 4 --page-size 12 --output before-jobs.json` |
| Expand an already-decided recipe | `python3 scripts/batch.py plan --context cache/ID/state.json --recipe recipe.json --output plan.json` |
| Verify requested and unexpected setting changes | `python3 scripts/batch.py verify --context cache/ID/state.json --plan plan.json --result receipt.json --output verified.json` |

These paths are relative to the skill directory. See `--help` for options. Scope is `{"catalog_id":"CATALOG","photos":[{"photo_ref":"CATALOG:123"}]}`. The prepared context maps short IDs to those exact references and stores full observations separately. Recipe form:

```json
{
  "context_id": "ID returned by prepare",
  "targets": ["p001", "p002"],
  "base": {"GrainAmount": 12},
  "groups": [{"members": ["p002"], "settings": {"Saturation": -4}}],
  "overrides": {"p001": {"GrainAmount": 0}}
}
```

Values are format examples, not recommended edits. Merge order is base → group → per-photo override; values are absolute and explicit zeros remain meaningful. The connected schema validates supported controls. `--completed verified.json` excludes matching completed work and refuses unresolved attempted targets. Refresh observations after human/external work; a saved context has no automatic freshness guarantee.
