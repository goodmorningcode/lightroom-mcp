---
name: lightroom-editorial-review
description: Review, rate, cull, shortlist and pick photographs in Lightroom Classic through Lightroom MCP using the user's editorial preferences. Use for "pick the best photos", "rate these" or "make a photo story", not Develop edits alone.
---

# Pick and rate photos

Judge emotion, gesture, light, atmosphere and narrative contribution alongside technical quality. Quiet supporting photographs can matter as much as dramatic frames. Intentional darkness, color, grain or blur are not automatic defects. Describe visible qualities without photographer or preset-author labels.

## Review

1. Reuse the known catalog, exact scope and preferences. Otherwise resolve `target_photo_ref` for “this” or explicit selection for “these”, paging with `query_id`. Keep those references for contact sheets and subsequent work; no target means no implicit filmstrip scope. Follow-ups retain scope unless redirected.
2. Follow the request, then established preferences or optional `references/user-preferences.md`. “Pick the best” preserves stars unless rating was requested. A story can include lower-rated supporting frames. Never invent star/flag/label/collection mappings. [Editorial guidance](references/editorial-policy.md) offers a proposed scale when none is known.
3. Inspect native contact sheets, enlarging finalists and uncertain details where useful. A missing preview is unresolved, not a low rating. Record each exact reference, proposed decision, visible reason and uncertainty. Preserve existing markers outside the requested changes.

## Apply the reviewed decisions

Prepare `apply_photo_decisions(dry_run: true)` and show one concrete proposal, including any requested label replacement or organization. A plan hash binds its contents; it does not prove approval. Apply an already-approved unchanged plan without asking again. Otherwise obtain the review required by the tool contract. Use `catalog_id`, `job_id`, `plan_hash` and `dry_run: false`, omitting `decisions` and `allow_partial`; do not bypass this through direct setters.

Inspect `get_job` and every outcome. Finish approved labels/collections only for confirmed results; those operations are outside the plan hash. Reconcile uncertain receipts/current state before retrying, preserving completed work. [Organization guidance](references/editorial-policy.md#organization-and-partial-results) covers conflicts.

Report verified counts and unresolved cases. No rating or flag deletes a photo. Continue already-requested editing or export on the accepted exact subset without asking for the same authorization again.
