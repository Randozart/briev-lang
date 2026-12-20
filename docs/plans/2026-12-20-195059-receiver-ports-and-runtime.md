---
schema: "codex-work-plan/v1"
created_at: "2026-12-20T19:50:59+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "518dae65c66128053caa25a47caacf1e57fb9cd3"
supersedes: []
superseded_by: []
related: []
---

# receiver-ports-and-runtime

## Purpose

Fix global method dispatch and #334, audit checked HIR and measure arena, queue and ring at 518dae65c.

## Approach and alternatives

Compare ordinary and projected receivers, trace port derivation and use paired actual IR controls. Reject name matching and any output difference or compilation latency regression.

- No alternative selected yet; record any material tradeoff before implementation.

## Scope and documentation

Identify affected files, contracts and documentation before implementation.

## Verification

- Test original failures and controls, IR, release latency, quick, conformance and full gates. Run device checks for kernel changes. Preserve existing comments and update BUGS and architecture.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-20T19:50:59+01:00 — Plan created before implementation.

## 19:51 CET — scope before edits

Related plan [compiler latency](2026-12-20-182741-compiler-latency-and-followups.md)
contains the 44-row candidate baseline for 518dae65c. Check the actual
runner projection before changing scheduling. Prefer a single source of
receiver type information to duplicated AST/HIR dispatch. Preserve ABI and
all existing accessors. Update the accelerator inventory, diagnostic records
and tests with any change. Measure generated IR against C with equal output,
retaining observable operations and excluding claims based on short timings.

## 20:07 CET — controlled IR experiments

DeepSeek V4.1 Flash via OpenCode Go supplied the queue and ring experiments,
reviewed arena frame obligations and proposed the compiler changes. Three
initial requests timed out and were retried with narrower excerpts. Local
checks rejected a receiver-type fallback and identified the lost declaration,
field elimination and accelerator partition failures independently.

Generated each benchmark from 518dae65c with BOUND=50000000 and --llvm.
Compared the original module, scratch variant and matching C (queue_drain_sym
for queue) in rotating order, nine samples at BOUND=50000001. Mean child
user CPU seconds from getrusage. Briev used the AGENTS Clang -O3 -flto
-march=native -ffast-math section-GC link with briev_rt.c. C used -O3
-march=native -ffp-contract=off. Output and exit matched at 5, 16385,
5000001 and 50000001. These are provisional diagnostic experiments only.
The full-suite baseline remains in the related plan above.

| Experiment | Before | Trial | C |
|---|---:|---:|---:|
| queue_drain_idio, omit transient length changes | 0.177377 | 0.033471 | 0.054769 |
| arena_bump, force helper inlining | 0.498299 | 0.456337 | 0.047355 |
| arena_bump, inline and remove both empty frames | 0.504813 | 0.308486 | 0.047838 |
| spsc_ring, replace print remainder with induction counter | 0.164828 | 0.161658 | 0.070513 |

Queue retained the positive-length trap and wrote the replacement at the
old length minus one. The linked hot loop lost the length store. Next prove
that the intermediate length and discarded read cannot be observed, payload
and length do not alias, and both operations preserve the allocation. Include
escaping, volatile, trapping, atomic and intervening-call counterexamples.
The symmetric C fixture counts iterations only. Output equality here cannot
prove general queue semantics.

The arena trial suppressed frame enter, transfer and leave in the allocation
helper and enter/leave in its tail-recursive caller. The linked loop no longer
calls the helper. Require an ownership proof that neither the helper nor
transitive callees add records and no pending transfer crosses a backedge.
Removing a frame by inspection would be unsafe in general. No scratch
transformation was installed in the compiler. Ring lost the periodic
multiply in the linked loop with little timing benefit. Keep atomics intact
and investigate allocation and result handling separately.

## 20:49 CET — verification

The receiver failed in release with an empty type and in debug with
HIR/AST reclamation drift. Both paths now return 7. The original #334
kernel at Rubedo dfca8f6 produced zero input flags even in standalone mode.
After the fix the two compiler paths produce byte-identical validated SPIR-V
and all three uploads plus the output read. Both reduced hosts passed on
Vulkan. A synthetic 10240-output GPU check with 320 by 16 iterations
returned the expected 4800 for every element. This does not qualify Rubedo
model inference. The original host also needs Byte for the upload, a single
entry, println! and explicit termination. A scratch build removing the
unused gguf import and making those changes linked. No Rubedo files changed.

Quick 20261220T191616Z-4774abba7994, four-worker conformance and full
workspace checks passed (5416 active, 22 skipped in full). Praetor still
reports directory-wide diagnostics in analysis, HIR and SPIR-V. Tests pass
Praetor. Two alternating release build --llvm sweeps of the 46 standalone
benchmarks took 14.832 → 14.766 and 16.668 → 16.658 seconds. All 92 raw
modules matched. Local logs and synthetic device inputs are under
target/receiver-518dae65c. No runtime optimization landed in this batch.
