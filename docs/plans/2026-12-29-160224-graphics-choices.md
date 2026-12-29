---
schema: "codex-work-plan/v1"
created_at: "2026-12-29T16:02:24+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "fc15173b68bfd17c7e4c63eecf34f598c9c12c33"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-29-133617-graphics-hardening.md"]
---

# graphics-choices

## Purpose

G2. Type and execute ordinary guarded returns and ordered match expressions in pure graphics helpers.

## Approach and alternatives

Represent a typed join with two contiguous lexical regions in the existing plan. Include predicate in rate and liveness. Project conservative structured GLSL now to exercise the semantics end to end.

- An eager mix can evaluate invalid or expensive work in an unselected arm. Avoid new syntax and preserve straight-line order.

## Scope and documentation

Graphics checker, logical plan, WebGL, SPEC 9.9 and architecture. No new effect, derivative, stage, transfer or integer ABI. G3 and G4 still need broader qualification.

## Verification

- Keep G1 controls. Compare branch draws in both renderer modes and native reference, inspect emitted scope, refusal paths and call traces, run quick, complementary sweep, build, determinism, Praetor and final evidence. A polarity or scope failure disproves equivalence.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-29T16:02:24+01:00 — Plan created before implementation.
