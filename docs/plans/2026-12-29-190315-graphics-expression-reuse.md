---
schema: "codex-work-plan/v1"
created_at: "2026-12-29T19:03:15+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "e61a45fa46e9ebbb38d7a8a2bcf47228b1072022"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-29-133617-graphics-hardening.md"]
---

# graphics-expression-reuse

## Purpose

G5.2. Reuse an already computed pure shader value only where its definition dominates the use. Base e61a45fa4.

## Approach and alternatives

Use the same lexical regions as WebGL emission after validation and folding. Match typed operations, ordered operands, exact Float32 bits and stage use. Keep SSA aliases and source maps. Explain reuse and document the proof in graphics architecture and source comments.

- A global expression table leaks across siblings. Hoisting speculates work. Keep both out of scope and retain --graphics-opt off.

## Scope and documentation

Shared graphics plan and WebGL projection, CLI and browser tests and graphics architecture. Baseline runtime table in ../g5/candidate.log for the identical e61a45fa4 release hash. New results in ../g52. No driver speed claim.

## Verification

- Reject if a sibling escapes, a stage changes, unknown code is speculated, bindings differ or pixels disagree. Run graphics_plan, both renderer modes and draw, release and debug, quick, complementary sweep, Praetor, determinism, matrix, runtime harness and verified-development against e61a45fa4.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-29T19:03:15+01:00 — Plan created before implementation.
