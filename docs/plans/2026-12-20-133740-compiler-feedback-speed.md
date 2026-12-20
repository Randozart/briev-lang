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

### 2026-12-20 14:04 +01:00 · Europe/Amsterdam · Before integration

Clean archive of 21a3052b0, release build with four jobs, locked offline, 5m 23s. Runtime harness with defaults, five paired samples, bound 50,000,000 except accelerator 50,000. The bridge_multi row failed because the archive lacked koffi. Its separate rerun with koffi 3.5.1 in the disposable archive passed. No timing assigned to either bridge.

| Benchmark | Briev | C | Ratio | Winner | Correct |
| --- | --- | --- | --- | --- | --- |
| ring_buffer | 0.051746s | 0.052111s | 0.9930x | Briev | MATCH |
| float_math | 0.042146s | 0.072136s | 0.5843x | Briev | MATCH |
| float_math_nonzero | 0.140379s | 0.155530s | 0.9026x | Briev | MATCH |
| sparse_dispatch | 0.054796s | 0.046965s | 1.1667x | C | MATCH |
| print_loop | 0.031407s | 0.067304s | 0.4666x | Briev | MATCH |
| nbody_newton | 4.230029s | 6.325612s | 0.6687x | Briev | MATCH |
| nbody_newton_accel | 1.410707s | 0.101224s | 13.9364x | C | MATCH |
| nbody_sqrt | 2.044330s | 2.782868s | 0.7346x | Briev | MATCH |
| nbody_sqrt_idio | 2.104172s | 1.796932s | 1.1710x | C | MATCH |
| fasta | 0.194616s | 0.259182s | 0.7509x | Briev | MATCH |
| fannkuch_redux | 0.049491s | 0.046967s | 1.0538x | C | MATCH |
| mandelbrot | 0.631309s | 0.583451s | 1.0820x | C | MATCH |
| kalman_filter_runtime | 0.401658s | 0.447366s | 0.8978x | Briev | MATCH |
| knucleotide | 0.188772s | 0.183494s | 1.0288x | C | MATCH |
| cancel_math | 0.049744s | 0.056475s | 0.8808x | Briev | MATCH |
| bit_clear | 0.000000s | 0.000245s | 0.0000x | Briev | MATCH |
| queue_drain | 0.029556s | 0.044592s | 0.6628x | Briev | MATCH |
| queue_drain_sym | 0.027796s | 0.046841s | 0.5934x | Briev | MATCH |
| queue_drain_idio | 0.187183s | 0.051214s | 3.6549x | C | MATCH |
| stack_push_pop | 0.021633s | 0.049695s | 0.4353x | Briev | MATCH |
| interval_step | 0.061539s | 0.060508s | 1.0170x | C | MATCH |
| telemetry_stream | 0.132339s | 0.164027s | 0.8068x | Briev | MATCH |
| pid_control | 0.307871s | 0.298063s | 1.0329x | C | MATCH |
| matrix_pipeline | 0.245450s | 0.229387s | 1.0700x | C | MATCH |
| accumulator_flush | 0.075082s | 0.119718s | 0.6272x | Briev | MATCH |
| sweep_sparse | 0.154610s | 0.146816s | 1.0531x | C | MATCH |
| sweep_mid | 0.138379s | 0.147130s | 0.9405x | Briev | MATCH |
| sweep_dense | 0.302401s | 0.315287s | 0.9591x | Briev | MATCH |
| sweep_arr | 0.302934s | 0.314605s | 0.9629x | Briev | MATCH |
| series_converge | 0.000572s | 0.000111s | 5.1754x | C | MATCH |
| global_lifetime | 0.024783s | 0.060752s | 0.4079x | Briev | MATCH |
| deep_recursion | 0.000323s | 0.000229s | 1.4138x | C | MATCH |
| arena_churn | 0.032613s | 0.069729s | 0.4677x | Briev | MATCH |
| linked_list | 0.851561s | 1.621724s | 0.5251x | Briev | MATCH |
| hash_ops | 0.709739s | 0.656665s | 1.0808x | C | MATCH |
| hash_ops_idio | 1.762181s | 0.615650s | 2.8623x | C | MATCH |
| enemy_swarm | 0.086535s | 0.100877s | 0.8578x | Briev | MATCH |
| recommender | 0.010095s | 0.010994s | 0.9182x | Briev | MATCH |
| ws_frame | 0.011142s | 0.010885s | 1.0236x | C | MATCH |
| fsm_dispatch | 0.138281s | 0.150597s | 0.9182x | Briev | MATCH |
| arena_bump | 0.520550s | 0.044445s | 11.7121x | C | MATCH |
| spsc_ring | 0.159850s | 0.073383s | 2.1783x | C | MATCH |
| bridge_glue | done |  |  |  | MATCH |
| bridge_multi | done |  |  |  | FAIL |

### 2026-12-20 15:31 +01:00 · Europe/Amsterdam · First implementation batch

DeepSeek V4.1 Flash authored the changes. Local integration included review, formatting, controlled runs and rejection of an unnecessary metrics framework. See [scheduling](../architecture/test-scheduling.md), [checked profile](../architecture/checked-profile.md), [frontend timings](../architecture/frontend-timings.md), [build metrics](../architecture/smoke-build-metrics.md) and [incremental compilation proposal](../architecture/incremental-compilation.md).

| Quick run | Discovery + execution | Integration command | Local manifest ID |
| --- | ---: | ---: | --- |
| Default, warm, metrics enabled | 581.77s | 490.44s | 20261220T131330Z-299ede088a6b |
| Checked, cold | 1090.92s | 158.67s | 20261220T134245Z-6fddba45e928 |
| Checked, warm | 190.39s | 162.16s | 20261220T140107Z-d4609f1e3848 |
| Checked, warm, two workers per sweep | 216.94s | 191.05s | 20261220T140418Z-4b96707a6190 |

All four manifests selected identical IDs and passed 4,731 checks. Shell setup excluded. These single observations differ in cache state or instrumentation. Keep checked opt-in. Repeat with matched instrumentation and Rust edits before promoting it. Conformance passed separately in 186.31s. Full default workspace execution passed 5,394 in 1074.20s with 22 skipped. Python controls passed 47 tests. Compiling the timing regression against the baseline compiler failed with zero timing lines instead of one. Timer on/off emitted identical IR for arena_smoke and wait_timing_gate. Praetor reported 2,150 src diagnostics on both snapshots with no changed pipeline diagnostics. The bounded worker helper passed after refactoring.

Smoke telemetry recorded 222 successful build/link requests with 176 distinct (fixture, profile, IR hash) tuples. There were 46 repeated tuples. These are candidates, not safe cache keys. The new Cargo probe on 21a3052b0 took 167.70s fresh, 0.63s unchanged and 1.56s after appending a newline to main.rs in an isolated archive. No sccache comparison was performed.

Next, test reuse within one frozen gate with explicit dependency tracking, concurrent publication and forced invalidations. Keep clean compilation for negative tests. The timer covers frontend preparation only. Profile remaining stages and test the semantic dependency design before adding persistent records. No HIR cache or automatic profile change landed here.

### Post-change runtime check

Same harness defaults as above. The first isolated run lacked the accelerator archives and failed to link nbody_newton_accel. Copied the baseline runtime archives into the isolated candidate and reran the entire suite with koffi available. All 44 rows passed. The 42 generated benchmark LLVM files were byte-identical across builds, excluding 11 tracked files. Timing variation is not evidence of a codegen speedup. Local logs in `/tmp/briev-speed-1349`.

| Benchmark | Briev | C | Ratio | Winner | Correct |
| --- | --- | --- | --- | --- | --- |
| ring_buffer | 0.048012s | 0.046771s | 1.0265x | C | MATCH |
| float_math | 0.045187s | 0.075069s | 0.6019x | Briev | MATCH |
| float_math_nonzero | 0.146320s | 0.163958s | 0.8924x | Briev | MATCH |
| sparse_dispatch | 0.049995s | 0.048416s | 1.0326x | C | MATCH |
| print_loop | 0.026358s | 0.049969s | 0.5275x | Briev | MATCH |
| nbody_newton | 4.194759s | 6.184100s | 0.6783x | Briev | MATCH |
| nbody_newton_accel | 1.261863s | 0.093472s | 13.4999x | C | MATCH |
| nbody_sqrt | 2.119101s | 2.822831s | 0.7507x | Briev | MATCH |
| nbody_sqrt_idio | 2.381426s | 1.877612s | 1.2683x | C | MATCH |
| fasta | 0.194675s | 0.262717s | 0.7410x | Briev | MATCH |
| fannkuch_redux | 0.053141s | 0.052482s | 1.0126x | C | MATCH |
| mandelbrot | 0.637309s | 0.588650s | 1.0827x | C | MATCH |
| kalman_filter_runtime | 0.417715s | 0.430340s | 0.9707x | Briev | MATCH |
| knucleotide | 0.187172s | 0.177380s | 1.0552x | C | MATCH |
| cancel_math | 0.049195s | 0.053241s | 0.9240x | Briev | MATCH |
| bit_clear | 0.000422s | 0.000331s | 1.2737x | C | MATCH |
| queue_drain | 0.024899s | 0.046413s | 0.5365x | Briev | MATCH |
| queue_drain_sym | 0.025656s | 0.044044s | 0.5825x | Briev | MATCH |
| queue_drain_idio | 0.177043s | 0.040842s | 4.3348x | C | MATCH |
| stack_push_pop | 0.018712s | 0.043513s | 0.4300x | Briev | MATCH |
| interval_step | 0.052780s | 0.053314s | 0.9900x | Briev | MATCH |
| telemetry_stream | 0.132330s | 0.147281s | 0.8985x | Briev | MATCH |
| pid_control | 0.306265s | 0.302384s | 1.0128x | C | MATCH |
| matrix_pipeline | 0.248035s | 0.228173s | 1.0870x | C | MATCH |
| accumulator_flush | 0.075616s | 0.122539s | 0.6171x | Briev | MATCH |
| sweep_sparse | 0.154800s | 0.147209s | 1.0516x | C | MATCH |
| sweep_mid | 0.142538s | 0.148180s | 0.9619x | Briev | MATCH |
| sweep_dense | 0.301623s | 0.317076s | 0.9513x | Briev | MATCH |
| sweep_arr | 0.302600s | 0.321511s | 0.9412x | Briev | MATCH |
| series_converge | 0.000474s | 0.000328s | 1.4442x | C | MATCH |
| global_lifetime | 0.023780s | 0.054040s | 0.4400x | Briev | MATCH |
| deep_recursion | 0.000324s | 0.000452s | 0.7171x | Briev | MATCH |
| arena_churn | 0.029980s | 0.070246s | 0.4268x | Briev | MATCH |
| linked_list | 0.860561s | 1.635854s | 0.5261x | Briev | MATCH |
| hash_ops | 0.850806s | 0.744619s | 1.1426x | C | MATCH |
| hash_ops_idio | 1.879714s | 0.626138s | 3.0021x | C | MATCH |
| enemy_swarm | 0.094944s | 0.105203s | 0.9025x | Briev | MATCH |
| recommender | 0.011664s | 0.010787s | 1.0813x | C | MATCH |
| ws_frame | 0.012367s | 0.011486s | 1.0767x | C | MATCH |
| fsm_dispatch | 0.136899s | 0.159511s | 0.8582x | Briev | MATCH |
| arena_bump | 0.525148s | 0.049983s | 10.5065x | C | MATCH |
| spsc_ring | 0.170970s | 0.071758s | 2.3826x | C | MATCH |
| bridge_glue | done |  |  |  | MATCH |
| bridge_multi | done |  |  |  | PASS |
