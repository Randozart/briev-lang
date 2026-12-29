---
schema: "codex-work-plan/v1"
created_at: "2026-12-29T19:20:04+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "231da34bbb1bcce0e4a87a47afa450272ecfdcd9"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-29-190315-graphics-expression-reuse.md"]
---

# integrate-graphics-reuse

## Purpose

Reconcile 231da34bb with main 4b7fc77be before local fast-forward.

## Approach and alternatives

Resolve only the competing bug ledger insertions by keeping both. Validate in scratch and fast-forward only if main stays available and unrelated edits are preserved.

- Avoid overwriting concurrent changes. Retain the tested branch if main advances again.

## Scope and documentation

Integration only. Keep both sets of documentation, HIR changes and graphics contracts.

## Verification

- Run build, quick, complementary sweep, area tests, WebGL replay, Hall checks, Praetor, matrix and determinism, source-bound evidence in ../g52merge. Compare diagnostics to the graphics branch.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-29T19:20:04+01:00 — Plan created before implementation.
