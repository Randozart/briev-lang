---
schema: "codex-work-plan/v1"
created_at: "2026-12-21T21:03:24+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "b913d4f37f5fef5822d84557237387be18edd1ba"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-21-201115-checked-feedback-batch-five.md"]
---

# checked-feedback-batch-six

## Purpose

Reduce repeated Cargo and compiler work while strengthening checked HIR and measuring representative workloads at b913d4f37.

## Approach and alternatives

Review sixteen independent DeepSeek proposals. Prioritize a fresh shared conformance driver, independent HIR checks and matched experiments. Keep fallback checks fail closed. Reject reuse on incomplete dependencies, algorithm recognition and type-wide layout assumptions. Preserve rationale and update test and architecture contracts.

- No alternative selected yet; record any material tradeoff before implementation.

## Scope and documentation

Identify affected files, contracts and documentation before implementation.

## Verification

- Record clean release runtime baseline before performance changes. Compare same-workload outputs, routes, coverage and worker ordering. Reject optimization if measured work or outputs differ or no gain. Run quick, complementary conformance, full, device checks when affected, Praetor delta and offline links. Prior full 1016s, 444 sources, 46 repeated smoke observations.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-21T21:03:24+01:00 — Plan created before implementation.

## 2026-12-21 22:03 CET — implementation and evidence

Sixteen DeepSeek briefs and focused follow-ups informed the review. The
accepted work affects counted-loop emission, the typed cast graph, HIR
audit and conformance driver. See [backend contracts](../architecture/backend-contracts.md),
[compiler defects](../../BUGS.md) and the [complete runtime comparison](../../benchmarks/results/2026-12-21-counted-loops.md).

- The parent produced invalid PHIs after a branching initializer. Correcting
  only the predecessor in the generated IR passed LLVM verification but
  produced 0 where the C control produced 7, 132 and 12500037500007.
  Another parent probe printed 0,1,2,2,3. Preserve declarations and restore
  the post-prefix state at the split. Both HIR settings passed the output
  tests. Both release variants passed opt verification and matched C through
  50 million iterations.
- Keep the existing callable index for the release audit. A second index
  can disagree about shadowed declarations. Removing the live leaf of
  caller → middle → callee trips the independent walk. The borrowed view
  rejects concurrent mutation while retaining the owned snapshot API.
- The release audit saw all 168 Tier 1 programs and 17,627 casts. Routed
  casts rose from 14,581 to 14,583. Empty paths stayed at 1,698 and
  unresolved operands at zero. Of 1,346 missing routes, 1,344 await generic
  substitution. The two remaining aggregate conversions need representation
  evidence. Only arena_folded_loop changed IR. Both modules verified and
  printed 499500. The candidate removes a repeated arena allocation path.
- A dynamic strict bound proved for x. At x + 1 the verifier correctly
  reported the declaration as unproven under its parameter-dependent
  counterexample policy. The first proposed test incorrectly required a
  universal violation.
- Retain one locked Cargo driver resolution per process. Reject cross-test
  reuse on incomplete fixture dependencies and changes to worker defaults.
  The two-worker sweep passed on 444 sources in 189.296 s with concurrent
  builds and 106.337 s alone. Prior two-worker observations were 120.765
  and 222.765 s. Machine load and cache state varied. A controlled repeat
  with no reduction would refute a wall-time improvement.
- Quick passed 4,830 tests and the complementary sweep passed. The 26
  wasm32 controls passed. The compiler doctest caught an LLVM illustration
  being parsed as Rust. Marking its language fixed the run. Praetor still
  reports 2,144 source diagnostics as on the parent. The versioned loop
  emitter remains above limits, with cyclomatic complexity 30 → 29 and
  cognitive complexity 47 → 46. Build warning counts were unchanged.
- Single-run C comparisons favored Briev on 22 then 26 of 42 timed rows.
  Repeat interval_step with the locked baseline before attributing its
  crossover to a compiler change. No throughput optimization is claimed.

### Local Rubedo baseline

Parent compiler b913d4f37 and Rubedo 50d7cb376, Q18 at temperature zero,
A4Q off then on, same executable. CPU and mixed output passed the nine-token
and 225 finite-sum gate. First step was 43.199 s CPU and 52.434 s profiled
mixed, with subsequent 0.130 and 0.104 tokens/s respectively. Nsight
reported one standalone kernel and 511 graph launches, 616 host-to-device
copies (4,287,955,096 bytes), 512 device-to-host copies (503,316,480 bytes)
and 1,640 stream synchronizations (6.765 s of API time). Graph execution
totaled 5.192 s. Timings overlap and instrumentation affects the comparison.
Measure uninstrumented end-to-end execution and isolate repeated transfers
before changing residency. This is a parent baseline only.

## 2026-12-21 22:38 CET — follow-up validation

The first full run passed 5,557 and failed the test that assumed Data to
Int64 had no route. The replacement keeps that program and corrupts its
new single step to an empty path. A separate Bool to Int64 case still
injects an empty path where none exists. Both rejection diagnostics and
all 21 negative tests passed.

The unprofiled release candidate again passed the local Rubedo gate
(nine matching tokens, 225 finite sums). CPU and mixed first steps took
60.231 and 65.800 seconds, followed by 0.097 and 0.103 tokens/s. Wall
times were 143.27 and 144.46 seconds. The CUDA path still synchronized
1,640 times. Generated host LLVM and accelerator C and object files
matched the parent byte for byte. Linked text differed at equal length.
The separate runs do not establish a compiler performance change.

## 2026-12-21 22:49 CET — final gate

The repeat full gate passed 5,559 tests in 1,032.915 seconds, with 23
skipped. The prior 1,016-second run remains faster overall. The two
slowest suites were Tier 1 daily smoke (293 s) and conformance (259 s).
Offline link checking reported 32 successes, three exclusions and no
errors. All four remote checks passed on the parent commit.
