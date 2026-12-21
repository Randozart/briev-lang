---
schema: "codex-work-plan/v1"
created_at: "2026-12-21T15:56:54+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "595267cbd928fdf52521c971acb6df6158638d21"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-21-151239-sixteen-checked-compiler-lanes.md"]
---

# checked-consumers-and-feedback

## Purpose

Delegate 16 parallel assignments on 595267cbd. Move validated HIR decisions to consumers and identify measured performance changes.

## Approach and alternatives

Tool-free DeepSeek Flash implementation drafts and independent reviews during frozen full gate. Integrate validated changes after pushing parent. Reject stale, guessed or divergent results. Separate timed experiments from concurrent builds.

- Avoid speculative optimization. Require clean complete before and after tables and IR experiments before production speed changes. Baseline 168 programs, 7 concrete route gaps and 1344 deferred cases. Prior runtime 25 wins of 42 at d6333372d is historical only.

## Scope and documentation

Width and representation routes, specialization, checked consumers, aggregate ABI, frontend work, dependencies, scheduling, interpreter, receiver and lifetime proofs, liveness, loops, C gaps, version tracking and GPU transfers. Update relevant contracts and bug records. Preserve rationale and prior controls.

## Verification

- Force failures, inspect emitted IR, run focused controls, build, quick, complementary conformance, Praetor delta, docs and full before pushing. Device correctness before any GPU optimization. Keep private logs outside repo.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-21T15:56:54+01:00 — Plan created before implementation.

## 2026-12-21 17:00 CET — Integration results

The parent needed a stricter width budget, from 131 to 129. The corrected
parent passed 5,498 workspace tests and was pushed as `76f03102f`.

Sixteen parallel DeepSeek assignments plus focused follow-ups produced
the candidate changes. The first targeted run reproduced two failures
in 47 tests. Substitution preserved a stale route and distinct compilers
produced identical fixture keys. After fixing both, a new shadowing
control exposed a shared AST and HIR error. The reduced program passed
`brievc check` with `[beginprogram][true]`. The two analyses agreed on
the wrong answer. Preserve the veto for both affected collection bases.
See [backend contracts](../architecture/backend-contracts.md) and
[bug records](../../BUGS.md).

On the integrated tree, 70 focused tests, 4,812 quick tests, the separate
conformance sweep and six opt-in prepared GPU tests passed. The build
warning inventory was unchanged. Praetor still reports 2,145 source
diagnostics, down from 2,146. Full verification remains due before push.

The fresh release compiler reproduced all 168 prior Tier 1 LLVM file hashes.
Of 17,627 casts, 14,581 had nonempty routes and 1,695 had empty routes.
There were no unknown operand types. All 1,344 generic deferrals stayed
separate from seven concrete gaps. Graph diagnostics identified three
integer-width cases, two Data to Int64 cases and two aggregate to Data
cases. No new conversion was inferred.

The warm discovery comparison used `76f03102f`, the same binaries and
inventory from each of 39 suites, and one warmup per policy. The original
five listings took 1.628, 1.578 and 1.619 seconds. Two package listings
took 0.751, 0.716 and 0.770 seconds. Each selected the same 4,794 tests.
Execution policy stayed fixed. These measurements cover discovery alone.
The debug interpreter probe ran four cases of 6,144 iterations each.
Cloning a 32-field value cost more than looking up its last field in
this probe. Repeat on optimized builds before changing lookup policy.

The [historical runtime table](../../benchmarks/results/2026-12-21-checked-compiler-baseline.md)
is the source for the following proposals. Compiler throughput and runtime
comparisons still need clean runs. Retain the current device policy,
alias barriers and type-wide veto pending binding-specific proofs.

## Runtime experiments still to run

Baseline observations are from `d6333372d` on 2026-12-21, one paired sample set, Briev/C ratio > 1. Repeat interleaved trials before treating any of these 17 losses as regressions. No proposed result below is a measurement. Each experiment emits LLVM IR, checks the named shape, then compares outputs and interleaved times at the harness bounds. Reject a hypothesis if the predicted IR difference is absent, the repeated difference is within run variation, or a control changes behavior or failure attribution.

| Falsifiable hypothesis | Baseline losses (ratio) | Generated IR experiment | Rejection control |
| --- | --- | --- | --- |
| Loop-invariant checked operands and bounds are re-tested in hot scalar loops. | `bit_clear` 1.7253, `fannkuch_redux` 1.0124, `mandelbrot` 1.0880, `interval_step` 1.0023, `pid_control` 1.0148, `matrix_pipeline` 1.0754, `sweep_sparse` 1.0247 | Emit IR for minimized mask, index and control loops with invariant inputs defined outside, inspect repeated checks, reloads, masks and lifetime barriers. | Include one variant with loop-dependent possible overflow or trap and one genuinely mutable alias. Reject if those require retained guards or if removing repeated checks changes observable failure. |
| Idiomatic forms block specialization already available to symmetric forms. | `nbody_sqrt_idio` 1.2192, `queue_drain_idio` 3.8197, `hash_ops_idio` 2.7367 | Generate semantics-equivalent paired IR from symmetric and idiomatic loop or container shapes, inspect loop, check and copy structure and run both through the same harness. | Symmetric member of the pair and a deliberately required check or copy. Reject if emitted structures match or if improvement depends on deleting semantics. |
| Host-visible device observation disables residency and forces copies or waits. | `nbody_newton_accel` 13.7602 | Emit IR for a kernel-only loop, a loop with one host read after a device write, and one with a host read before, inspect transfer, launch and completion sequence. | Read-after-write variant and concurrent completion case must retain reconciliation. Reject if no extra transfers or waits appear or unsafe removal breaks the control. |
| Nonescaping allocation and lifetime facts are not reused in arena bump loops. | `arena_bump` 7.5023 | Emit IR for straight-line bump allocation with a local nonescaping address and a returned-address variant, inspect allocation, reclamation and alias barriers. | Escaping return plus early-exit retained memory. Reject if both forms lose allocation or barriers or if the nonescaping form changes behavior. |
| Conservative ordering around single-producer/single-consumer ring accesses is stronger than required. | `spsc_ring` 2.2004 | Emit IR for two-thread ring operations and a serialized control, inspect ordering and completion edges. | Stress an overwrite and completion case. Reject if IR has no removable excess edge or if the weakened control fails. |
| Collection capacity and bounds invalidation is shared across same-type siblings. | `ring_buffer` 1.0919, `hash_ops` 1.0984 | Emit IR for two same-type collections where only one grows or aliases, inspect independent guards and length reloads. | Mutate through an alias or call visible to both. Reject if the stable collection still needs a caller-visible reload or removal breaks the control. |
| Small workloads pay retained dynamic callable or copy work at boundaries. | `recommender` 1.0883, `ws_frame` 1.0939 | Emit IR for local-helper and callback/exported-helper call graphs, inspect retained callees and boundary copies. | Callback/export and failure path remain observable. Reject if extra calls or copies are absent or controls are also pruned. |
