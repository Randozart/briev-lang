---
schema: "codex-work-plan/v1"
created_at: "2026-12-20T13:37:40+01:00"
timezone: "Europe/Amsterdam"
status: "in_progress"
baseline_commit: "907ba7a014b3700176db7ca9bdea7939de8d68c0"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-20-133544-compiler-feedback-research.md", "docs/plans/2026-12-19-115418-pr311-native-test-cache.md"]
---

# Reduce compilation and test time

## Purpose

Reduce edit-to-verified-result time for Briev developers and compiler contributors.

## Approach and alternatives

Measure scheduling and optimized checked builds before expanding artifact or semantic reuse.

- A compiler daemon could amortize startup but adds mutable state and isolation risk before phase costs are known.

## Scope and documentation

First test infrastructure, then compiler latency. Preserve the SPEC, the HIR path, observable behavior and every verifier.

## Verification

- Require matched inputs, failure controls, all repository gates and repeatable end-to-end improvements.

## Results and evidence

The first decision below includes the isolated results. Whole-gate comparison and implementation remain open.

## Change history

- 2026-12-20T13:37:40+01:00 — Plan created before implementation.

## Baseline and success criteria

The [research report](../reports/2026-12-20-compiler-feedback.md) gives input sets, measurements, limitations and the schedule experiment. This is the next compiler engineering priority. These are exploratory targets, never skip thresholds.

| Workflow | Reference | Goal |
| --- | ---: | ---: |
| Warm quick, including shell setup | about 11 min | under 2 min |
| Full execution, build measured separately | 21m 08s | under 6 min |
| Small normal release LLVM build | 473 ms | under 100 ms |
| Unchanged release native fixture | 22 ms | preserve or improve |
| Application edit | unknown | scale with affected dependencies |

Keep a separate build-plus-execution total. Include the complementary conformance run in the developer workflow. Report time waiting on Cargo locks. A faster isolated test that slows the complete workflow fails.

## Order of work

1. **Bound concurrent work.** Measure the existing quick runner unchanged, then vary only tier-one worker count. Next vary benchmark workers and nextest weights together within the measured CPU and memory budget. Compare 1, 2 and 4 workers. Keep unique per-process and per-fixture scratch paths, deterministic diagnostics, all failures, Cargo fallback and concurrent-run isolation. Count every selected case once. Confirm two deliberately failing fixtures retain both names. Reject added parallelism if memory pressure, timeouts, missing results or tail latency outweigh the wall-time gain.
2. **Measure an optimized checked compiler.** Compare Cargo's test defaults with modest optimization and reduced debug information, retaining debug assertions, overflow checks and HIR verification. Account for compilation of the compiler itself. Test a clean build, unchanged rerun, one Rust body edit, one Briev edit and a test-only edit. Keep the release pin check until a separately justified replacement preserves freshness and release coverage. Demonstrate rejection of stale binaries, synthetic HIR drift and an invalid program alongside valid outputs. Reject if a debug-only failure disappears or rebuild cost cancels execution savings.
3. **Deduplicate builds.** Count identical smoke build requests and measure the cost of hashing and locking. Share only successful immutable build artifacts within a gate first. Reuse the [native runner contract](../architecture/test-runner.md) where applicable. Key compiler and toolchain identity, input bytes, unresolved search candidates, flags, target, sanitizer, runtime, external headers and libraries, configuration, working directory and compile-time reads. Incomplete evidence must force a rebuild. Exercise simultaneous readers, interrupted publication, corruption, missing imports, environment edits and a changed golden. Run every executable, interpreter block and diagnostic test. Never reuse timing or test verdicts.
4. **Profile normal applications.** Measure startup, plugin loading, prelude processing, import resolution, typing, proof, HIR, emission, validation and native linking separately. Compare a tiny source, multi-module project and generated workload. Use no-stdlib only as a control. If prelude work dominates, try immutable parsed inputs before resolved dependency reuse. Reject the hypothesis if downstream processing dominates or lookup costs erase the gain. Track the report's no-stdlib print defect independently.
5. **Assess Rust build reuse.** Use Cargo timings for cold, warm and edited worktrees. Compare local incremental builds with sccache for eligible dependencies in separate target directories. Check embedded paths and generated files across two checkouts. Include cache size, cleanup, misses and final link cost. No global setting changes without measured benefit.
6. **Design incremental HIR only after profiling.** Record dependencies for typed interfaces, macros, compile-time queries, target metadata, layout constraints, contracts, alias and lifetime facts and proofs. Propagate invalidation only when recomputed facts differ. Never impose a canonical layout. Compare clean versus incremental diagnostics, emitted IR and observed results through body-only, interface, contract and target edits. Disable reuse on incomplete evidence. Require a separate architecture decision before persisting semantic records.

Independent DeepSeek reviews can cover scheduling, profile correctness and dependency tracking in parallel. Serialize timing experiments on the same host. Review each change independently and retain only measured wins.

## Measurement and landing rules

- For each intervention use the same host, toolchain, fixture inventory, flags and cache state. Alternate order for at least three pairs, reporting median, range, CPU time, peak memory and slowest cases. Hold unrelated builds off the host. Include failed and interrupted runs separately. Preserve nextest discovery, exact IDs, skips, positive floors, explicit solver tests and failure attribution.
- The initial study changes no executable code. Before implementation capture the complete current-commit runtime table after a clean release build and the repository runtime harness, then repeat after changes. Record every row, bounds, flags, correctness and any unavailable results in a linked dated results file. The [December 14 table](../../benchmarks/results/2026-12-14-strict-native-runtime.md) is historical only. For codegen work first test the hypothesis on actual generated IR, verify linked output at matching geometry and follow the locked A/B protocol. No runtime speed claim follows from compiler timings.
- Run the repository quick gate, complementary conformance selection, cargo build, Praetor on changed source directories and full workspace gate for the final candidate. Apply Kani, determinism and device checks where relevant. Recheck the 21 pins and all standalone benchmarks. Disprove any new gate with a forced failure and record it in the commit. Keep logs outside source and remove disposable builds.
- Keep existing rationale comments about scratch isolation, freshness and gate accounting. Update the runner architecture and contributor guidance alongside behavioral changes. Document any semantic cache boundary in architecture before enabling it. This plan changes no syntax or language contract.
- Roll back an unsuccessful experiment by leaving the current production path in place. Record the result, including negative findings, in a dated amendment. Close each stage only after source-bound verification and a reviewed comparison.

## First decision

Start with bounded scheduling because it can be tested using the current compiler. The optimized checked profile remains the leading candidate for reducing CPU work across all suites. The initial comparison below determines whether parallel benchmark compilation warrants a whole-gate trial.

### 2026-12-20 13:38 +01:00 · Europe/Amsterdam

**Advance to the whole-gate trial.** On the same debug binary at 907ba7a01, four concurrent compilations finished the standalone sweep in 36.999s versus 96.345s serially (2.60×). Child CPU time rose from 157.253s to 196.436s (25%). All 46 raw IR hashes matched. This increases the risk of contention with other suites. Do not select four workers as a default from this result.

An external Python thread pool ran the [sweep's compiler command](../../tests/benchmark_compile.rs) once per source per setting with private output directories. Split the harness order into halves of 23. The first half ran serial then parallel (47.243s and 18.176s), the second parallel then serial (18.823s and 49.102s). Compared SHA-256 of each emitted file and required 46 successful pairs. This exploratory run measured compilation only. No compiler or runner was rebuilt or changed. DeepSeek V4.1 Flash independently recommended repeated gate-level comparisons and retaining fixture-level failure attribution.

Per-program durations below are elapsed seconds including scheduling delays. Concurrent times overlap. Only batch wall times above measure throughput.

| Program | One worker | Four workers | Raw IR equal |
| --- | ---: | ---: | --- |
| iir_filter | 1.495 | 2.149 | Yes |
| precompute_sum | 1.905 | 2.814 | Yes |
| const_heavy | 2.083 | 3.459 | Yes |
| async_counters_idio | 1.925 | 3.041 | Yes |
| ring_buffer | 2.194 | 3.179 | Yes |
| float_math | 2.119 | 2.791 | Yes |
| float_math_nonzero | 2.041 | 3.545 | Yes |
| sparse_dispatch | 2.162 | 2.912 | Yes |
| print_loop | 1.94 | 2.508 | Yes |
| nbody_newton | 2.502 | 3.509 | Yes |
| nbody_newton_accel | 2.293 | 3.372 | Yes |
| nbody_sqrt | 2.358 | 3.364 | Yes |
| nbody_sqrt_idio | 2.322 | 3.746 | Yes |
| fasta | 1.931 | 3.092 | Yes |
| fannkuch_redux | 2.008 | 2.89 | Yes |
| mandelbrot | 2.148 | 3.368 | Yes |
| kalman_filter_runtime | 2.107 | 2.748 | Yes |
| knucleotide | 2.016 | 3.098 | Yes |
| cancel_math | 1.919 | 3.078 | Yes |
| bit_clear | 1.856 | 2.743 | Yes |
| queue_drain | 1.88 | 2.546 | Yes |
| queue_drain_sym | 1.892 | 2.386 | Yes |
| queue_drain_idio | 2.122 | 2.457 | Yes |
| stack_push_pop | 2.003 | 2.669 | Yes |
| interval_step | 1.945 | 3.182 | Yes |
| telemetry_stream | 1.93 | 2.925 | Yes |
| pid_control | 1.943 | 3.245 | Yes |
| matrix_pipeline | 2.194 | 3.35 | Yes |
| accumulator_flush | 2.012 | 3.244 | Yes |
| sweep_sparse | 1.91 | 3.366 | Yes |
| sweep_mid | 1.932 | 3.232 | Yes |
| sweep_dense | 1.951 | 3.089 | Yes |
| sweep_arr | 2.346 | 3.374 | Yes |
| series_converge | 1.964 | 2.735 | Yes |
| global_lifetime | 2.155 | 3.268 | Yes |
| deep_recursion | 1.916 | 3.147 | Yes |
| arena_churn | 1.896 | 2.792 | Yes |
| linked_list | 2.005 | 3.067 | Yes |
| hash_ops | 2.135 | 3.396 | Yes |
| hash_ops_idio | 2.13 | 3.028 | Yes |
| enemy_swarm | 2.336 | 3.416 | Yes |
| recommender | 2.368 | 3.593 | Yes |
| ws_frame | 3.966 | 5.604 | Yes |
| fsm_dispatch | 2.067 | 2.816 | Yes |
| arena_bump | 1.957 | 2.643 | Yes |
| spsc_ring | 2.011 | 2.566 | Yes |
