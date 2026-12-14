---
schema: "codex-work-plan/v1"
created_at: "2026-12-14T15:48:00+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "e478e5e77b4d8ad450ccb53b85c40d80d7a9a864"
supersedes: []
superseded_by: []
related: []
---

# native-string-integration

## Purpose

Verify #245 and #247 against native and interpreter failures from af39c08d3.

## Approach and alternatives

Test both branches together with native repairs, inspect identity lifetime and LLVM emission.

- Duplicating existing work risks losing regression coverage.

## Scope and documentation

Isolated integration of reviewed string PRs. Preserve bug history and rationale. Review projection semantics against spec.

## Verification

- Run affected interpreter, projections, learn examples and literal tests, build, quick, conformance, Praetor and full before publishing.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-14T15:48:00+01:00 — Plan created before implementation.
- 2026-12-14 16:28 CET — Combined with #245/#247. Build, conformance, 4,226 library tests and 179 quick integrations passed. ABV passed serially after two failures under contention. Praetor still reports complexity debt. Three matched-stdlib binaries unchanged (ws_frame, fsm_dispatch, ring_buffer_runtime). Full validation remains separate.
