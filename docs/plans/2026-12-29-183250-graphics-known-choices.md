---
schema: "codex-work-plan/v1"
created_at: "2026-12-29T18:32:50+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "dafcb6b4e85587f12b5da82e65356c9fbef8d9da"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-29-133617-graphics-hardening.md"]
---

# graphics-known-choices

## Purpose

G5.1. Remove provably redundant graphics arms on dafcb6b4e and reconcile committed main 6ac1080e9.

## Approach and alternatives

Validate original draw first. Fold proven Boolean and safe literal comparisons, retain ids and selected lexical regions, recompute liveness. Preserve interface and provide reference mode. Explain decisions and document the proof in graphics architecture and source comments.

- Keep unknown and unsafe cases. Avoid algebraic rewrites and changes to raster, precision and input contracts.

## Scope and documentation

Graphics plan, WebGL builder, explain, fixtures, architecture and tests. Preserve both bug logs during integration. External baseline and candidate runtime tables in ../g5. No GPU timing claim.

## Verification

- Falsified by changed pixels, bindings, diagnostic bypass or retained dead arithmetic. Run runtime harness before and after, graphics_plan, WebGL modes, quick, complementary sweep, build, determinism, matrix, Praetor and verified-development. Compare against G4 and main.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-29T18:32:50+01:00 — Plan created before implementation.
