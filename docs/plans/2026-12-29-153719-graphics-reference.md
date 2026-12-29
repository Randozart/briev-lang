---
schema: "codex-work-plan/v1"
created_at: "2026-12-29T15:37:19+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "ec9c5c5ff1e1cfeb563a28243636b5d4ddff697f"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-29-133617-graphics-hardening.md"]
---

# graphics-reference

## Purpose

Reconcile G0 with d66075193 and freeze G1 reference behaviour before changing shader lowering.

## Approach and alternatives

Preserve both BUGS entries, group signal decoding and trigger emission by responsibility, pair ordinary Briev decisions with compiler-produced straight-line WebGL controls and current negative fixtures.

- A shader-only oracle could reproduce the same bug. Native execution and explicit pixel expectations catch polarity errors independently.

## Scope and documentation

Browser shim and graphics tests, no language change. Keep main edits intact.

## Verification

- Quick and conformance, native and both WebGL modes, Hall, warning comparisons, deterministic IR and matrix. Fail on missing samples, stale predicate or colour mismatch. Logs in private G1 scratch.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-29T15:37:19+01:00 — Plan created before implementation.
