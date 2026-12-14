---
schema: "codex-work-plan/v1"
created_at: "2026-12-14T15:20:49+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "e478e5e77b4d8ad450ccb53b85c40d80d7a9a864"
supersedes: []
superseded_by: []
related: []
---

# enum-initializer-lifetimes

## Purpose

Fix #231 silent corruption without changing representation semantics.

## Approach and alternatives

At e478e5e77 both emitters return 1 and 10 instead of 37 and 42. Isolate nested initializer destinations in shared lowering. Preserve proof-owned local slots and direct return forwarding. Update bug ledger and rationale; no syntax change.

- Type equality fails the same-type pair; blanket heap boxing loses direct returns.

## Scope and documentation

Correctness fix, not an optimization. Compare ws_frame output and generated code against matching pre-change compiler; reject unaccounted hot-path regressions.

## Verification

- Exercise error, escape, forwarding and sibling controls in AST/HIR, compare before/after optimized code, run build, quick, conformance, Praetor. Full gate separately blocked by thread_pin.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-14T15:20:49+01:00 — Plan created before implementation.
- 2026-12-14 — Extended to sibling arguments (10 vs 42) and nested inline payload (0 vs 23). Both modes passed after isolating inputs. Before extracting the destination helper, ws_frame, fsm_dispatch (BOUND=1000000) and ring_buffer_runtime (BOUND=10000000) produced byte-identical executables against the pre-change release build. Recheck final compiler independently of the exit change.
- 2026-12-14 16:28 CET — Combined with #245/#247. Build, conformance, 4,226 library tests and 179 quick integrations passed. ABV passed serially after two failures under contention. Praetor still reports complexity debt. Three matched-stdlib binaries unchanged (ws_frame, fsm_dispatch, ring_buffer_runtime). Full validation remains separate.
