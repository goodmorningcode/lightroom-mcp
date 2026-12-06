---
name: lightroom-edit
description: Edit and color grade Lightroom Classic photographs with editorial judgment, from precise revisions to expressive looks and coherent stories. Use for "make these look good", "edit naturally", "make it more dramatic", "less orange", "keep the contrast but soften the texture" or "give these a film look", not ratings or culling alone.
---

# Edit photos with editorial judgment

Deliver one considered result from the brief, preferences, approved references and existing work. Let subject, light and atmosphere guide open requests; choose a treatment rather than a style questionnaire. Faithful, neutral and expressive are different valid intentions. Preserve intentional character; professional editing need not be restrained.

## Observe → decide → edit → assess → finish

1. **Resolve once.** Reuse catalog/preferences and exact references. Otherwise use `lightroom_status`, `target_photo_ref` for “this”, or explicit selection for “these”; page with `query_id` and freeze membership. No target is not filmstrip permission. For visual grading, `capture_edit_baseline` returns image, settings, preferences and comparison ID together. Reuse it; Initial stays fixed. Without an inspectable starting image, do not invent a new visual grade. Exact supplied adjustments can bypass images unless review is enabled/requested; relative changes need current values.
2. **Choose a direction.** Identify the feeling, qualities to preserve and few changes with a material benefit. Keep a successful existing foundation; leaving the image unchanged is valid. For a new grade, use the color order below without compulsory passes.
3. **Make the useful changes together.** Combine already-decided global controls in one `set_develop_settings` call; retain previous values and reuse returned readback. Inspect a major foundation/WB/exposure change before choosing further color work when necessary; do not guess dependent decisions to save a call.
4. **Assess selectively.** Use `compare_photo_edit` when pixels answer a real decision. Compare Initial and Previous accepted for intent, attention, light, color, detail and lost character. Accept only a successful inspected candidate; acceptance saves evidence, not undo or human approval. Correct a demonstrated cause instead of accumulating compensations. Aim for one coherent adjustment and, when useful, one targeted correction: a planning target, not a hard limit or a required second pass.
5. **Finish.** Stop when the brief is met and available evidence shows no material regression. With final review enabled/requested, inspect one final comparison or reuse equivalent evidence after the last write. With it off, finish after readback without an extra final image. Distinguish settings applied from visually assessed results; disclose missing or freshness-unverified evidence.

## Color decisions in a useful order

Keep the current rendering, or choose a needed profile/preset foundation early → settle exposure and WB together → shape broad tones, using a curve only when useful → refine specific hue/saturation/luminance relationships → add intentional tonal color only if needed and supported → finish authorized local work, texture and sequence consistency. Skip satisfactory stages. Revisit the foundation when it causes downstream problems. [Color workflow](references/color-workflow.md) explains tools, exceptions and current API limits.

## Quality and control

Make the subject, gesture or atmosphere readable without requiring it to be brightest. Preserve useful shadows, meaningful highlights, natural skin variation and convincing colored light. Strong color and softness can be intentional; halos, muddy whites or accidental loss of important detail are regressions. Reduce uncertain changes, not the strength of an explicit style request. Research informs choices, not universal recipes.

For a series, inspect frozen-scope sheets and transfer-challenging representatives. Share character, not identical exposure/WB. Batch decided corrections and inspect every outcome; use [batch guidance](references/batch-execution.md) when needed.

Honor “show me first”; otherwise finish authorized work without repeated approvals. Ask only about consequential ambiguity. Preserve scope and unrelated choices on follow-ups. Follow `edit_preferences`; omit `snapshot` to follow policy. General grading preserves geometry/local corrections; masks, cleanup, ratings, labels and exports need corresponding scope. Serialize same-photo dependencies. Reconcile uncertain writes; never replay edits to repair previews. Evidence is not recovery; snapshots have no general restore API.

Optional depth: [photographic judgment and anonymous examples](references/techniques.md), [presets and reusable looks](references/passes-and-presets.md), [recovery and API limits](references/execution.md).
