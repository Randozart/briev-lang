---
schema: "codex-work-plan/v1"
created_at: "2026-12-26T16:49:12+01:00"
timezone: "Europe/Amsterdam"
status: "in-progress"
baseline_commit: "31efbc0b0aeb61f394cb17589a041e91ae8d3082"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-26-155304-native-readiness-and-proof-roadmap.md"]
---

# auxv-range-failure-triage

## Purpose

Record a valid discriminator for the native auxv failure seen by the full gate.

## Approach and alternatives

Compare the initialized two-slot control with the real stdlib auxv fixture. Preserve the existing failure until the proof or lowering that causes it is identified.

- Attribute both outputs to Load# range facts based on a one-slot reproducer. Reject that inference because the second read lies outside its allocation.

## Root cause (2026-12-26T17:31:33+01:00)

Confirmed with the workspace debug compiler at safe `-O0`: `auxv_gate` traps at
the `unwrap_err` branch and both `BRIEV_HIR_EMIT=0` and `BRIEV_HIR_EMIT=1`
produce byte-identical IR missing the `value < 0` guard. The defect is in
`src/hir/fact_layer.rs::visit_foreach_stmt`: the loop body is visited once
against pre-header value facts, then joined afterwards. A loop-carried scalar
initialized to `0` and assigned later in the body therefore reads as constant
`0` before its assignment on every static pass, so `when value < 0` is proved
false and elided even though later iterations carry a negative value. The same
stale pre-header fact reaches `Load#` consumers in `auxv_value`.

## Planned fix (2026-12-26T17:31:33+01:00)

1. Prove the defect with a minimal no-raw-memory loop-carried scalar control
   and a guard-elision regression test: a body read before a later assignment
   must not see the pre-header constant range.
2. Before visiting a `foreach` body, conservatively qualify every outer typed
   binding name that the body can assign as a loop-carried generation, using
   scoped `HirValueKey` resolution. Stable outer locals and fresh body-local
   producers keep their existing facts. Use the existing loop-join generation
   helper so range, alias and ownership defeat terms stay consistent.
3. Verify the minimal control, guard-elision unit tests, and the original
   `auxv_gate`/`measurement_primitives` regression. Retain the full-gate
   obligation in `BUGS.md`.

## Scope and documentation

Read-only execution and documentation evidence for the existing measurement_primitives failure.

## Verification

- Check reproduction results, affected file links and diff.

## Results and evidence

The workspace debug compiler built both cases. The report's minimal
control allocated only eight bytes and loaded eight bytes at offset eight.
After allocating 16 bytes and writing −1 to both slots, native execution
printed `neg` and `-1`. The unmodified auxv fixture still exited with
SIGILL (132). The valid contrast is now recorded in the [bug ledger](../../BUGS.md).
[Full-gate fixture](../../tests/fixtures/load/auxv_gate.bv)

Trace the failing fixture through the guard proof, emitted comparison
and branch, and linked call chain. Hold the allocated bytes and the
ABI constant while changing one suspected proof consumer at a time.
An unchanged result when the suspected consumer is disabled would
refute that attribution. A successful fix must pass the original
fixture, the initialized control, and cases where the upper-bit value
must remain negative. Retain the full-gate obligation.

## Change history

- 2026-12-26T16:49:12+01:00 — Plan created before implementation.
- 2026-12-26T17:31:33+01:00 — Recorded foreach pre-header fact defect and
  scoped loop-carried qualification plan before source edits.

## 2026-12-26T17:34:35+01:00 — Transfer-based loop header qualification

Discover carried bindings with one scratch body transfer using the same scope and effects as the authoritative HIR walk. This covers nested writes, shadowing, releases and escape paths without maintaining a second statement classifier. Preserve the preheader for iterator evaluation and zero-trip exit. Materialize header joins before reading the authoritative body and discard scratch facts. Discover only while collecting published value facts. Nested transfers in the scratch walk never fork again. The cost is one scratch visit per containing loop, which is linear for fixed depth and can grow with nesting. Measure full-pipeline analysis before and after if comparable binaries are available. Falsify the repair with a read-before-update guard, a shadowed binding, and the original safe auxv fixture. Prove unaffected invariant and fresh local guards still elide.

## Candidate verification

- The original `measurement_primitives` suite and the explicitly safe auxv
  fixture passed. The scalar repro printed 17 at bound 1 and 42 at bound 2
  after the repair. The original build printed 17 at both bounds.
- All 16 HIR fact-layer and four range guard unit tests passed. The nested
  loop identity test checks the unchanged iterator preheader, the carried
  read's header version, the same-name shadow, and the zero-trip exit join.
- Three alternating debug compiler runs per workload measured median
  `facts` phase time of 317.4 → 310.2 ms for auxv and 302.2 → 287.6 ms
  for nbody accel. Before used the existing workspace debug compiler that
  reproduced the defect, after used this worktree's debug compiler. The
  small sample ranges overlap and the machine was building concurrently.
  This check detected no material cost on those inputs. It does not bound
  the extra work for deeply nested loops or prove a speedup.
