---
schema: "codex-work-plan/v1"
created_at: "2026-12-27T17:16:07+01:00"
timezone: "Europe/Amsterdam"
status: "completed"
baseline_commit: "96bb5c23c9e7aae5e594cfb4ec3a58eaef47b1aa"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-27-170102-inferred-graphics.md"]
---

# graphics-inference

## Purpose

Implement first inspectable graphics plan per SPEC §9.9/D32, starting from 96bb5c23c.

## Approach and alternatives

Analyse actual Briev AST with explicit draw bindings and identity-resolved standard imports. Keep graphics separate from executable compute lowering. Reject unsupported constructs. A guessed stage based on spelling or a second grammar would fail alias and rebinding tests.


## Scope and documentation

src/graphics, CLI, std/graphics.bv, examples, tests and graphics architecture. Inspect only, without backend emission.

## Verification

- Exercise CLI and positive/negative library fixtures, check docs, quick, excluded conformance, IR and required repository gates. External logs under abv-graphics/inference.

## Results and evidence

Inspection supports straight-line functions, scalar and vector payloads, typed products, explicit bindings and diagnostics. Eight focused CLI tests passed in development. DeepSeek Flash challenged inference, proposed test cases and suggested shape rules. Integration retained strict arithmetic without implicit Int promotion. Final evidence and reviews live outside the tree under /scratch/briev-builds/abv-graphics/inference. Run the evidence runner quick tier, cargo test --test graphics_plan and complementary conformance_sweep. No changes to backend emission or device indexing.

## Change history

- 2026-12-27T17:16:07+01:00 — Plan created before implementation.

- 2026-12-27T17:25:46+01:00 — Ordinary check rejected the graphics imports and matrix expressions. Add unbound graphics checking for selective graphics imports and validate the standard primitive wrappers explicitly. Do not register stage-only operations as universal CPU intrinsics. No changes to conformance selection.

- 2026-12-27T17:28:36+01:00 — Linked actual examples and distinguished logical variability from physical execution. The profile assumes one triangle draw and colour result. Remaining stages include structural payloads, target capabilities and shader generation.
