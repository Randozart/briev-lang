---
schema: "codex-work-plan/v1"
created_at: "2026-12-27T17:47:48+01:00"
timezone: "Europe/Amsterdam"
status: "completed"
baseline_commit: "24c2c32ba3f60a0affdaaece43cdedb049814f6e"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-27-171607-graphics-inference.md"]
---

# graphics-interface

## Purpose

Integrate verified graphics inference with local main and derive a typed vertex/fragment interface for triangle draws.

## Approach and alternatives

Preserve unrelated edits and reconcile append-only logs via Git. Replace display-only transfers with typed data shared by producers and consumers. Allocate live inputs deterministically, checking matrix spans and WebGL2 limitations. Reject unsupported semantics rather than approximating. Counterexamples include mismatched locations, suppressed coverage, and hidden target reordering.


## Scope and documentation

src/graphics, tests/graphics_plan.rs and graphics architecture. No shader emission. Logs outside repository under abv-graphics/inference/next.

## Verification

- Compare preserved patches, run merge build, quick gate, conformance, graphics CLI tests, determinism, source checks and docs. Keep target-independent plans working.

## Results and evidence

Phase −1B committed as 24c2c32ba and merged locally at 71020af98. Preserved and compared overlapping BUGS and run register additions. Merge build and 5043 quick checks passed. The new surface fixture and all 14 CLI test groups passed in development. DeepSeek Flash supplied independent design and test proposals. Kept typed links and live allocation, omitting redundant sorting of the ordered graph. External final validation under /scratch/briev-builds/abv-graphics/inference/next includes build, quick, complementary conformance, graphics_plan, clippy comparison and IR determinism.

## Change history

- 2026-12-27T17:47:48+01:00 — Plan created before implementation.

- 2026-12-27T17:53:13+01:00 — One link owns both stage endpoints. Validate live transfers against a conservative WebGL2 profile. Actual GPU linking, uniform budgets and execution remain for the emitter and host.
