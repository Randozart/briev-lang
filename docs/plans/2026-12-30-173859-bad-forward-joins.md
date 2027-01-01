---
schema: "codex-work-plan/v1"
created_at: "2026-12-30T17:38:59+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "a8e4f44d33e667cb6c3b4c77e57d7ac7ed435f28"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-30-165233-bad-placement-lifetimes.md"]
---

# bad-forward-joins

## Purpose

CORE-04b/c forward scalar script branches and explicit reconciliation at joins

## Approach and alternatives

Lower compare-and-branch to existing portable operations. Track definitions and incoming placements per local label. Merge paths with virtual temporaries and restore common or explicitly resolved rules. Avoid path duplication and implicit flag dependencies. Defer loops until fixed point analysis.

Use shared virtual destinations before each branch and fallthrough, then restore pin groups after the label. Conservative live intervals can cause spills but avoid path duplication. Refuse back edges and branches across scope boundaries.

## Scope and documentation

Entry parser, placement state, scalar reference, grammar checks, SPEC section 20, dialect guide, Learn and roadmap.

## Verification

- Exercise diamonds, fallthrough, dead values, missing writes, swaps, calls, and invalid edges on three CPUs. Reject incorrect values or acceptance of undefined reads. Run focused, quick, IR, matrix, web, hygiene and diagnostic comparisons.

## Results and evidence

Private stage8 evidence. Baseline a8e4f44d3 had 5126 passing quick tests. DeepSeek Flash proposed parser checks and challenged live intervals with swaps and dead values.

## Change history

- 2026-12-30T17:38:59+01:00 — Plan created before implementation.

- 2026-12-30T17:45:00+01:00 — Implemented direct 64-bit compare branches and bounded forward joins. Shared virtuals may add spills. Scope-crossing edges and loops remain deferred. Focused 21 tests passed including independent signed and unsigned relations, both paths of swaps and calls. Final stage8 evidence via run, kernel, gates.sh, end, grammar, comparative Praetor and hygiene.
