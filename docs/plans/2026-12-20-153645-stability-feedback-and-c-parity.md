---
schema: "codex-work-plan/v1"
created_at: "2026-12-20T15:36:45+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "1c412d1f9eb5a4dad489e161b490848c1d9125a2"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-20-133740-compiler-feedback-speed.md", "docs/plans/2026-12-20-125243-residency-and-generator-followup.md"]
---

# Briev next leg — defects, faster verification and C performance

## Purpose

Fix reported defects, shorten verified development cycles and beat C on every comparable runtime workload.

## Approach and alternatives

Start independent DeepSeek investigations in parallel. Serialize integration, controlled timings and device qualification. Use typed HIR at the specific boundaries where it pays for itself.

- A wholesale HIR migration would delay consumer fixes. A release-only test suite would lose debug invariants.

## Scope and documentation

Briev compiler, tests, harness, standard library and relevant architecture notes. Coordinate consumer acceptance separately.

## Verification

- Require a failing control, exact coverage, clean-build equivalence, measured end-to-end improvements and matched runtime outputs before promotion.

## First assignments

Give each implementation to DeepSeek V4.1 Flash with the relevant public source, regression and acceptance criteria. The coordinator reviews, integrates and verifies. Keep independent work separate and run one timing campaign at a time. Recheck GitHub before each batch. The December 20 snapshot has six open issues and no open PRs.

1. **Wasm values** — reproduce [#331](https://github.com/Randozart/briev-lang/issues/331) first. Track the nested field from typed projection through the Result payload into the actual emitted store. An i32 handle reaches an i64 store. Verify the wasm32 module and click Probe for 7. Test a different nested type, the error arm and native output. Preserve value-specific representation.
2. **Hosted machine** — independently minimize [#332](https://github.com/Randozart/briev-lang/issues/332) against the working native fixture. Locate the first divergent value before unwrap. Retest after #331 before changing shared code. Require successful Chromium boot, seed 1, ready input and framebuffer, zero initial RGBA, a valid write and rejection out of bounds.
3. **Keyed rows** — take [#333](https://github.com/Randozart/briev-lang/issues/333) in parallel. Verify initial red and updated blue, accessible label and text before/after, object identity, focus and a second unchanged row. Exercise reordered keys and removal. Check actual Chromium DOM and computed style.
4. **Development speed** — measure the duplicate-build opportunity below on a frozen checkout. Own test infrastructure only. Keep the scheduling controls independent of compiler changes.
5. **C comparisons** — recover the fastest historical equivalent revisions for queue and arena first. Gather IR, linked disassembly and correctness evidence without changing production code. Schedule timings after other builds stop.

Agents 1 and 2 share one integration owner. Land each reproducer with its general correction and a positive control. Report device or browser checks that could not run. Do not close a consumer blocker on a successful compile alone.

## 1. Remaining issue queue

- [#323](https://github.com/Randozart/briev-lang/issues/323) asks for compile-time environment input. Recheck [the existing capability and baked-value test](../../tests/comptime_build_inputs.rs) against all four Q18 settings, including defaults and denial. Separate compiler acceptance from Rubedo generator migration. Compare generated behavior and deterministic output there. Avoid a second primitive.
- [#289](https://github.com/Randozart/briev-lang/issues/289) needs Learn integration. Test two editable embeds, independent state, error recovery, stop/restart, offline-readable fallback, capability isolation and bounded resources. Record deployed verification separately from the already merged worker.
- [#287](https://github.com/Randozart/briev-lang/issues/287) is an index. Map all 14 entries to accepted behavior, closed issue evidence, explicit design decisions or a specific remaining task. Preserve the decisions against a phase primitive and mandatory manual inlining.
- Reproduce the [no-stdlib print defect](../reports/2026-12-20-compiler-feedback.md#separate-correctness-finding). Require valid lowering for supported intrinsics or an actionable source error for unsupported use. Keep the emitted-module verifier. Audit [BUGS.md](../../BUGS.md) by symptom and later entry, starting with integer division by zero, negative-zero arguments, aggregate layout and the historical loop-exit report. Historical OPEN headings alone are insufficient evidence. Record current reproduction or closing test and commit.
- Prioritize wrong output, traps and verification failures over throughput. Keep the SPEC, tutorial and syntax tooling synchronized if a language decision changes. Ask the author before changing semantics.

## 2. Shorten the edit-to-verification cycle

Use the [previous study](2026-12-20-133740-compiler-feedback-speed.md) and [checked profile](../architecture/checked-profile.md). One warm checked run took 190.39s against 581.77s for warm default with telemetry. Checked cold took 1090.92s. Full default execution took 1074.20s. Preserve exact test identities, solver checks, assertions, overflow behavior, conformance and fresh release pins. Targets remain under 120s warm quick, 360s full execution and 100ms for the small ordinary release LLVM build.

1. Run at least three alternating pairs with identical telemetry, host, flags and cache state. Include wrapper and lock time, build, discovery, execution, CPU, peak memory and slowest test. Compare clean, unchanged, compiler body edit, test edit and application edit. Separate time to first failure from total. Keep the checked profile optional unless the actual edit cycle improves.
2. The [smoke measurements](../architecture/smoke-build-metrics.md) found 46 repeats among 222 builds. First test one link per identical IR and link inputs within a single gate. This still compiles each source and runs every assertion. Measure the upper bound from link time before investing. For compile reuse require complete [dependency evidence](../architecture/test-runner.md), including missing candidates, compiler identity and compile-time inputs. Share successful immutable artifacts across nextest processes only with isolated directories, atomic publication and safe concurrent readers. Reject incomplete keys, stale hits, corruption and interrupted publication. Keep sanitizer profiles distinct. Force a golden mismatch and a changed import on warm paths.
3. Profile [frontend preparation](../architecture/frontend-timings.md), proof, HIR, emission, validation and link separately. Test immutable prelude reuse only if attributable costs justify it. Compare Rust incremental builds across edits with the [Cargo probe](../../scripts/measure_cargo_feedback.py). Measure sccache separately for eligible dependencies if available. Track cold build and disk cost. Reject changes that shift the same work to another mandatory gate.

## 3. Beat C across the board

The last candidate recorded **23 Briev wins and 19 C wins in 42 timed comparisons**. Both bridges are correctness-only. The target is 42 reproducible wins with every existing comparator retained and all outputs correct. Report any new timed rows separately and include them in the goal going forward.

| Investigation | Rows where C led in the last run | First discriminating experiment |
| --- | --- | --- |
| Data movement and allocation | queue_drain_idio, arena_bump, hash_ops_idio, hash_ops | Compare symmetric and idiomatic forms, count allocations, probes, copies and retained checks in linked code. Check reclamation and leaks. |
| Device and numeric loops | nbody_newton_accel, nbody_sqrt_idio, matrix_pipeline, mandelbrot | Separate launch, transfers, computation and synchronization. Check host and device geometry, FP contract and output. |
| Concurrent handoff | spsc_ring | Inspect generated ordering and copies with the required memory model preserved. Test wraparound and contention. |
| Dispatch, iteration and parsing | ring_buffer, sparse_dispatch, fannkuch_redux, knucleotide, pid_control, sweep_sparse, recommender, ws_frame | Compare loop-carried values, branch counts, vectorization and proof consumption against historical fast revisions. |
| Short measurements | bit_clear, series_converge | Resolve timer granularity with equally scaled repetitions and observable results for both languages. |

Ring_buffer, bit_clear, interval_step, deep_recursion and recommender changed winners between two runs with identical generated IR. Repeat these first when qualifying the harness. Treat a confidence interval crossing parity as unresolved. For each row collect paired interleaved samples across independent runs, publish sample counts, median paired ratio and a 95% interval, and require the upper bound below 1 for a confirmed win. Preserve the harness mean too. Never discard an unfavorable valid sample.

For each candidate recover fast history and its removal rationale, then test a single hypothesis on actual generated IR before writing a pass. Inspect the final linked program under matching arithmetic. Keep equivalent work, inputs, output observability, compiler flags and C reference quality. Verify output at smoke and timed bounds before timing. Use the [locked baseline](../../benchmarks/BASELINE.lock) to investigate regressions. Reject a transformation with no reproducible benefit or a correctness regression. Keep improvements general through [proof consumption](2026-10-26-proof-consumption-ledger.md) and [derivation rules](../architecture/derivation-not-recognition.md). No benchmark-name dispatch, weakened guards or user tuning requirements.

## HIR correctness across all three objectives

At each defect, compare the final typed AST, checked HIR and emitted value. Repair the earliest incorrect fact. Keep target widths and actual representation attached to emitted values. Check dominance, ownership, effects and type agreement on both the failing and working path. Where a proof licenses an optimization, name its consumer and test the unproved fallback. Force a mismatch to show that verification catches it. Retain the interpreter oracle, AST/HIR parity checks and nightly alternate-emission coverage. Follow the [incremental HIR proposal](../architecture/incremental-compilation.md) before persisting semantic records. Defer a general rewrite unless repeated evidence supports it.

## Baseline and reporting

Planning snapshot at 1c412d1f9. The table below reproduces the complete preceding post-change run in the [measurement record](2026-12-20-133740-compiler-feedback-speed.md), including its limitations. The candidate code became 1c412d1f9. This was an isolated archive with matched runtime libraries, five pairs per timed row, default bound 50 million and accelerator bound 50 thousand. It is not a new clean run. Before performance edits capture a clean release build and complete runtime suite at the actual starting commit, then repeat at the candidate. Append both tables with revision, host, settings, correctness, unavailable checks and reproductions. Preserve historical records.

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

## Completion evidence

For each batch record commits, issues closed or still blocked, exact gate counts, regressions and A/B results. Update the relevant architecture docs and preserve rationale comments. Run quick, complementary conformance, build, Praetor, relevant Kani, determinism and real-device checks. Run full before pushing shared analysis changes. Keep scratch builds disposable. Reconcile main after every push.
