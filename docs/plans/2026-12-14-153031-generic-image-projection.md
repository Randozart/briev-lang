---
schema: "codex-work-plan/v1"
created_at: "2026-12-14T15:30:31+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "e478e5e77b4d8ad450ccb53b85c40d80d7a9a864"
supersedes: []
superseded_by: []
related: []
---

# generic-image-projection

## Purpose

Eliminate generic literal out-of-bounds read uncovered by #196 differential.

## Approach and alternatives

At af39c08d3 both AST/HIR write byte 8 of 16 and read byte 16. Recover the applied type at construction, not global storage; preserve direct layout and existing ABI. Record rationale and BUGS. Review prior d47e97859 and removal 4e17c1e7a.

- Leaving construction unchanged and guessing offsets during projection loses instance provenance.

## Scope and documentation

Typed generic literal lowering and behavioral differential, no canonical layout or ABI change.

## Verification

- Require 7/7 standalone at O0/O2/O3 and normal link, both modes, check bounds and unrelated benchmark outputs, then project gates.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-14T15:30:31+01:00 — Plan created before implementation.
- 2026-12-14 16:28 CET — Combined with #245/#247. Build, conformance, 4,226 library tests and 179 quick integrations passed. ABV passed serially after two failures under contention. Praetor still reports complexity debt. Three matched-stdlib binaries unchanged (ws_frame, fsm_dispatch, ring_buffer_runtime). Full validation remains separate.
