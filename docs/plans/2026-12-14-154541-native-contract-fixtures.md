---
schema: "codex-work-plan/v1"
created_at: "2026-12-14T15:45:41+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "e478e5e77b4d8ad450ccb53b85c40d80d7a9a864"
supersedes: []
superseded_by: []
related: []
---

# native-contract-fixtures

## Purpose

Resolve two failures in the 4950-test integration run at af39c08d3.

## Approach and alternatives

Require the frontend rejection at 64 and PTX rejection of variable shifts. Check success and count on the actual unwrapped payload.

- Adding Count to Result would incorrectly change its public contract.

## Scope and documentation

PTX shift diagnostics and tier2 Result list fixture only. Preserve rationale comments. No language or architecture changes.

## Verification

- Run both test binaries, check output 2, inspect boundary errors, quick and conformance.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-14T15:45:41+01:00 — Plan created before implementation.
- 2026-12-14 16:28 CET — Combined with #245/#247. Build, conformance, 4,226 library tests and 179 quick integrations passed. ABV passed serially after two failures under contention. Praetor still reports complexity debt. Three matched-stdlib binaries unchanged (ws_frame, fsm_dispatch, ring_buffer_runtime). Full validation remains separate.
