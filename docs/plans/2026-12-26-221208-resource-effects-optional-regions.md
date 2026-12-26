---
schema: "codex-work-plan/v1"
created_at: "2026-12-26T22:12:08+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "86bbb520c3d1cc28f43b05590fea03dfa6bf4f20"
supersedes: []
superseded_by: []
related: []
---

# resource-effects-optional-regions

## Purpose

Avoid expensive array-region traversal in consumers that only need base resource effects.

## Approach and alternatives

Separate base propagation from affine region attachment. Pointer safety and parallel-loop analysis can use the base effects. Preserve allocation, parameter writes, observability and name-level effects across both paths. Keep full region analysis for concurrency and thread placement.

- No alternative selected yet; record any material tradeoff before implementation.

## Scope and documentation

Identify affected files, contracts and documentation before implementation.

## Verification

- Compare base and full resource effects excluding optional regions. Exercise pointer safety, parallel loop and concurrency controls. Count actual region invocations and retry AssemBLOCK with the workaround removed. Compare matching release builds.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-26T22:12:08+01:00 — Plan created before implementation.

## Callers and falsification

The longer AssemBLOCK probe reached three region traversals and timed out
at 900 seconds. Pointer safety reads parameter write sets and the
parallel-loop pass reads named state accesses and observability.
Neither queries affine ranges. Keep region attachment explicit and
compare all remaining fields with a populated full map. An exact or
fallback concurrency decision that changes with this refactor falsifies
the implementation. The intended compiler improvement is fewer affine
passes. This makes no prediction about generated program throughput.
The resource effects tests pin the separation of base effects from
region attachment. The local briev-guard-region cache retains the
baseline and application logs.

The focused analysis suite passed 1,082 tests with two ignored. The new
control exercises transitive pointer writes, global state access, arena
requirements and observability, and compares these fields before and
after attaching affine regions. The complementary conformance sweep
and the release build passed. Full region summaries remain available
to concurrency and thread placement.
