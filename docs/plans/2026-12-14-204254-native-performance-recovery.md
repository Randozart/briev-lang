---
schema: "codex-work-plan/v1"
created_at: "2026-12-14T20:42:54+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "8f98ff14bf630925cac3921350cf3f4a0ac25a28"
supersedes: []
superseded_by: []
related: []
---

# native-performance-recovery

## Purpose

Establish trustworthy native comparisons and recover competitive codegen without changing observable semantics.

## Decision and scope

Investigate the 42 direct native runtime comparisons at 8f98ff14b. The two bridge checks have no comparable ratio. The objective is a reproducible win for every workload on one revision under equivalent semantics. A historical minimum across revisions cannot demonstrate this. The five rows without a sub-1 result in the recognized historical tables are arena_bump, hash_ops_idio, nbody_newton_accel, series_converge and spsc_ring. Other table formats and private runs remain unknown. Consult the [validity ledger](../../benchmarks/results/2026-11-02-best-known-runtime.md) before treating any minimum as recoverable.

Five DeepSeek V4.1 Flash reviews covered extraction, timing, arena ownership, the queue IR and SPSC prioritization. The experiments below check their hypotheses independently. Reject a decrement after a terminating return, blanket region removal and any classification that counts ratios below one as C wins.

This investigation changes documentation only. Experimental variants were kept outside the checkout. The baseline and post-investigation compiler and harness are identical. There is no independent post-implementation suite yet. Append a fresh full before/after table for each implementation, including failures. Preserve rationale comments and update BUGS.md, benchmark methodology, collection semantics and ownership architecture when their respective code changes land.

## Baseline and interpretation

Existing release runtime harness run at this revision, then four alternating pairs on CPU 2 using monotonic process wall time with output captured, 60 s timeout, BOUND 50,000,000 except accelerator 50,000 with BODYCOUNT 2048. Use the symmetric C reference for queue_drain_idio. Ratios divide Briev median by C median. The smoke column is the original harness ratio, including invalid results. The historical column is the minimum numeric ratio in recognized MATCH rows. Both columns are unverified. Wall comparisons are provisional, with final stdout compared after stripping trailing LF. Process startup and I/O are included. Historical and wall measurements use different clocks and configurations.

Thirty match, 14 of these have lower medians and 11 win every pair. Ten matching losses are within 10%. Sparse dispatch wins only one pair despite its favorable median. Eleven rows require numerical review. One crashes. Neither group can support a win claim. Bridge glue matched and bridge multi passed.

| Workload | Smoke | Wall Briev s | Wall C s | Ratio | Wins /4 | Output | Historical low and source |
|---|---:|---:|---:|---:|---:|---|---|
| accumulator_flush | 0.64x | 0.075672 | 0.110799 | 0.683 | 4 | review numeric output | [0.66](../../benchmarks/results/2026-11-30-vulkan-reactor-batch.md) |
| arena_bump | 11.48x | 0.538393 | 0.047593 | 11.312 | 0 | match | [4.34](../../benchmarks/results/2026-10-30-d4-object-caller-destination.md) |
| arena_churn | 0.32x | 0.030557 | 0.22924 | 0.133 | 4 | match | [0.18](../../benchmarks/results/2026-11-02-runtime-no-regression.md) |
| bit_clear | 0.20x | 0.001725 | 0.001646 | 1.048 | 0 | match | [0.33](../../benchmarks/results/2026-11-29-abv-decode-readback.md) |
| cancel_math | 0.81x | 0.040613 | 0.051014 | 0.796 | 4 | match | [0.48](../../benchmarks/results/2026-11-02-runtime-no-regression.md) |
| deep_recursion | 1.33x | 0.002045 | 0.001871 | 1.093 | 0 | match | [0.67](../../benchmarks/results/2026-11-29-abv-decode-readback.md) |
| enemy_swarm | 0.86x | 0.117929 | 0.105733 | 1.115 | 2 | match | [0.65](../../benchmarks/results/2026-12-13b-runtime-suite.md) |
| fannkuch_redux | 1.12x | 0.050521 | 0.055585 | 0.909 | 3 | match | [0.79](../../benchmarks/results/2026-12-13-runtime-suite.md) |
| fasta | 0.78x | 0.266882 | 0.403243 | 0.662 | 4 | match | [0.58](../../benchmarks/results/2026-10-23-tail-loop-lowering.md) |
| float_math | 1.18x | 0.044689 | 0.045028 | 0.992 | 3 | review numeric output | [0.67](../../benchmarks/results/2026-09-25-front-d-before.md) |
| float_math_nonzero | 0.98x | 0.144979 | 0.141927 | 1.022 | 0 | match | [0.98](../../benchmarks/results/2026-10-23-tail-loop-lowering.md) |
| fsm_dispatch | 0.83x | 0.138798 | 0.164428 | 0.844 | 4 | match | [0.56](../../benchmarks/results/2026-10-30-d4-object-caller-destination.md) |
| global_lifetime | 0.37x | 0.052028 | 0.125119 | 0.416 | 4 | match | [0.25](../../benchmarks/results/2026-12-13b-runtime-suite.md) |
| hash_ops | 1.06x | 0.92452 | 0.81669 | 1.132 | 0 | match | [0.72](../../benchmarks/results/2026-11-02-runtime-no-regression.md) |
| hash_ops_idio | 2.81x | 3.71356 | 1.575231 | 2.357 | 0 | match | [1.02](../../benchmarks/results/2026-09-25-front-d-before.md) |
| interval_step | 0.84x | 0.098148 | 0.093178 | 1.053 | 0 | match | [0.01](../../benchmarks/results/2026-07-11-phase3-complete.md) |
| kalman_filter_runtime | 2.77x | 0.400938 | 0.146714 | 2.733 | 0 | review numeric output | [0.92](../../benchmarks/results/2026-10-23-tail-loop-lowering.md) |
| knucleotide | 1.05x | 0.18244 | 0.179419 | 1.017 | 1 | match | [0.79](../../benchmarks/results/2026-12-13-runtime-suite.md) |
| linked_list | 0.53x | 1.437688 | 2.338088 | 0.615 | 4 | match | [0.48](../../benchmarks/results/2026-11-29-cuda-written-field-readback.md) |
| mandelbrot | 1.10x | 0.62203 | 0.578169 | 1.076 | 0 | match | [0.91](../../benchmarks/results/2026-10-23-tail-loop-lowering.md) |
| matrix_pipeline | 0.56x | 0.262883 | 0.570987 | 0.46 | 4 | match | [0.44](../../benchmarks/results/2026-11-29-cuda-written-field-readback.md) |
| nbody_newton | 0.63x | 3.581674 | 5.456795 | 0.656 | 4 | review numeric output | [0.64](../../benchmarks/results/2026-12-13b-runtime-suite.md) |
| nbody_newton_accel | 14.08x | 1.508844 | 0.070233 | 21.483 | 0 | review numeric output | [10.57](../../benchmarks/results/2026-09-30-b1-rebaseline.md) |
| nbody_sqrt | 0.82x | 1.969705 | 2.543127 | 0.775 | 4 | review numeric output | [0.71](../../benchmarks/results/2026-09-30-b1-rebaseline.md) |
| nbody_sqrt_idio | 0.81x | 2.131375 | 2.615618 | 0.815 | 4 | review numeric output | [0.68](../../benchmarks/results/2026-07-11-phase3-complete.md) |
| pid_control | 1.01x | 0.309552 | 0.303007 | 1.022 | 0 | match | [0.99](../../benchmarks/results/2026-09-25-front-d-before.md) |
| print_loop | 0.58x | 0.026121 | 0.047272 | 0.553 | 4 | match | [0.33](../../benchmarks/results/2026-11-02-runtime-no-regression.md) |
| queue_drain | 0.48x | 0.026378 | 0.043679 | 0.604 | 4 | match | [0.01](../../benchmarks/results/2026-07-11-phase3-complete.md) |
| queue_drain_idio | 0.00x | — | 0.045749 | — | — | SIGSEGV | [0.01](../../benchmarks/results/2026-11-29-cuda-written-field-readback.md) |
| queue_drain_sym | 0.53x | 0.026062 | 0.042463 | 0.614 | 4 | match | [0.32](../../benchmarks/results/2026-11-02-runtime-no-regression.md) |
| recommender | 1.05x | 0.015331 | 0.014366 | 1.067 | 1 | match | [0.72](../../benchmarks/results/2026-12-13b-runtime-suite.md) |
| ring_buffer | 1.01x | 0.044529 | 0.046715 | 0.953 | 3 | match | [0.5](../../benchmarks/results/2026-12-13-runtime-suite.md) |
| series_converge | 2.50x | 0.001748 | 0.001656 | 1.055 | 0 | match | [1.0](../../benchmarks/results/2026-09-30-b1-rebaseline.md) |
| sparse_dispatch | 1.08x | 0.048525 | 0.0571 | 0.85 | 1 | match | [0.09](../../benchmarks/results/2026-07-11-phase3-complete.md) |
| spsc_ring | 2.28x | 0.163645 | 0.067609 | 2.42 | 0 | match | [1.85](../../benchmarks/results/2026-10-30-d4-object-caller-destination.md) |
| stack_push_pop | 0.48x | 0.020039 | 0.04325 | 0.463 | 4 | match | [0.24](../../benchmarks/results/2026-12-13-runtime-suite.md) |
| sweep_arr | 0.84x | 0.316539 | 0.461194 | 0.686 | 4 | review numeric output | [0.85](../../benchmarks/results/2026-11-29-abv-decode-readback.md) |
| sweep_dense | 0.88x | 0.304576 | 0.356839 | 0.854 | 4 | review numeric output | [0.8](../../benchmarks/results/2026-11-02-runtime-no-regression.md) |
| sweep_mid | 0.50x | 0.142949 | 0.280261 | 0.51 | 4 | review numeric output | [0.5](../../benchmarks/results/2026-11-30-vulkan-replay-cuda-graph.md) |
| sweep_sparse | 1.09x | 0.155496 | 0.132686 | 1.172 | 0 | review numeric output | [0.95](../../benchmarks/results/2026-10-23-tail-loop-lowering.md) |
| telemetry_stream | 1.06x | 0.131329 | 0.129166 | 1.017 | 1 | match | [0.73](../../benchmarks/results/2026-12-13-runtime-suite.md) |
| ws_frame | 0.92x | 0.018844 | 0.014897 | 1.265 | 0 | match | [0.25](../../benchmarks/results/2026-10-23-tail-loop-lowering.md) |

## Execution order and acceptance tests

### 1. Make failures visible before ranking

The old harness reported 0.00x MATCH for queue_drain_idio. At BOUND 5 neither side printed anything. At the timed bound Briev died with SIGSEGV. In benchmarks/build_and_bench.sh replace unchecked wait4 and ignored child failures with checked warmup, sample and validation exits including signals and timeouts. Use private temporary files, stream output, retain smoke checks, validate the actual bound, environment, flags and input. Record stdout and stderr separately, distinguish device telemetry, reject missing references, stale artifacts, malformed or zero denominators and incomplete coverage. Keep the existing strict tolerance. A failed row has no speed ratio and makes the suite fail.

Test a known good child, then force a signal after 5, a late wrong answer, failed warmup, timeout, empty suite and missing cross-reference. Demand each specific failure and 42 direct rows plus two bridge checks in the complete run. Preserve a harness failure transcript in the gate commit. Use wall time for end-to-end comparisons and label CPU and device timings separately.

### 2. Restore extraction semantics and bound proofs

Valgrind saw no invalid access at 15 iterations, one 8-byte write immediately past 128 bytes at 16 and two at 17. In the emitted loop %t103 computes length minus one, %t94 reads the element, then the push reloads the unchanged length and increments it. The capacity check is absent. In src/backend/llvm/coll_scaffold.rs guard empty before access, persist the decremented length before Term, then return the element at the new length. Preserve explicit shrinking. Audit both src/analysis/coll_length.rs and src/hir/coll_length.rs for plain reads, fallback dispatch and custom operators. Only credit a proven decrease. Retain grow checks when mutation effects are unknown.

Scratch IR added an empty trap and stored %t103 to %t105 before indexing. Linked with the harness clang -O3 -flto -march=native -ffast-math -fdata-sections -ffunction-sections -Wl,--gc-sections and lib/runtime/briev_rt.c -lm. Six alternating pairs matched at 15, 16, 17, 5,000,001 and 50M. At 50M the 89-byte output matched, median 0.178 s vs 0.050 s C. Valgrind at 15, 16, 17 and 100,000 found zero invalid accesses but still reported 24 direct and 128 indirect bytes lost. Trace destruction independently. Test empty, singleton, repeated extraction, Count#, returned values, custom effects, copies and growth past capacity in both emitters and against interpreter semantics. A crash-free count alone cannot verify queue contents. Only then test eliminating unobserved storage under proven non-escape and preserved traps, frame access and strategy constraints.

### 3. Establish comparable arithmetic in parallel

Repeat C with clang -O3 -march=native -ffp-contract=off -lm at the same bounds. Preserve the fast C series separately and follow the [float decision](2026-11-29-141112-native-float-parity.md). Do not loosen Briev defaults or use a wider tolerance to award wins.

* All four sweeps and the accelerator matched numerically in this strict probe. Repeat timings under this configuration before ranking.
* Float math and Kalman matched all ten printed values each after conversion back to binary32. Kalman maximum relative difference fell from about 50% to 2.54e-9. A separate three-round probe measured 0.409 s Briev, 0.146 s fast C and 0.429 s strict C. Accumulator matched byte-for-byte over 1,500 tokens when strict C used %.9g instead of %g. Add a typed round-trip diagnostic alongside the existing output check.
* CPU Newton, sqrt and idiomatic sqrt already diverge at step one. For Newton, -0.169204161 vs strict C -0.169204235. Giving C seed multipliers float suffixes moved C to -0.169204205, still different. Compare raw bits after initialization, each pair update and energy reduction against interpreter and C. Check literal rounding, intermediate width, expression order and contraction before timing. Final trajectory divergence alone does not identify a compiler defect.

### 4. Test general optimizations in order of evidence

* Arena bump. Five rotating rounds at 50M with identical output gave median seconds 0.518 original, 0.366 removing region calls only in arena_alloc, 0.459 only in bump_fill, 0.314 both, 0.047 C. C eliminated allocation in linked main. First trace why borrowed interior returns receive transfer bookkeeping. Prove transitive absence of region effects, including indirect calls, exports and aliases, before selecting inheritance in reclamation. Then isolate escape-driven scalar replacement and loop simplification. Even both removals leave a 6.7x gap. Reject if a nested allocation changes ownership or linked work remains unchanged.
* SPSC. Linked main reloads descriptor fields and saves and clears the active region around inlined operations. Removing only suspend/restore from sring_push and sring_pop in scratch IR preserved atomic instructions and 162 output bytes across 12 rotating forward/reverse rounds. Medians 0.225 original, 0.184 variant, 0.091 C. Means 0.233, 0.205, 0.091. This supports investigating effect summaries but leaves about 2x. Separately test immutable descriptor promotion while preserving acquire/release and mutable counters. Reject on alias invalidation or concurrent ordering failures. This fixture is single-threaded.
* Hash operations. Three rotating rounds at 50M gave 3.356 s idiomatic, 4.406 s with twice-N capacity, 1.132 s C. Reject capacity matching as the fix. Keep occupancy initialization from b35578fdc. Instrument probes, collisions, bytes zeroed and rehashes, then vary one at a time across both hash workloads. Require equal key/value traces and correct misses.
* Accelerator. Sweep body counts and step counts independently. Separate startup, dispatch, synchronization, transfer and kernel time. Validate device selection and full state against strict C before inferring a GPU bottleneck from one printed coordinate. Test batching only with proven independence and preserved observable scheduling. Reject if latency does not scale with launches or any device gate fails.
* Remaining losses. Compare linked allocation and copy counts for ws_frame and enemy_swarm. Inspect vectorization and loop dependencies for mandelbrot, float_math_nonzero, pid_control and interval_step. Separate parsing, dispatch and output costs for knucleotide, recommender and telemetry_stream. For bit_clear, deep_recursion and series_converge measure a startup control and scale observable work symmetrically. If work stays constant, report latency separately. Preserve all current winners as controls.

### 5. Decide when to land

For each candidate recover the historical revision and first slower revision from its result file and git log, compare source, flags, correctness and linked code, and read the removal rationale. Bisect only equivalent healthy runs. Compare with locked 42279aaf via benchmarks/compare_baseline.sh before attributing regressions. No causal regression window is established by this survey.

Build clean release and run bash benchmarks/build_and_bench.sh --runtime before and after each change. Require a pre-implementation linked IR experiment, output beyond a print boundary, alternating reference/variant/C samples, means and medians. Proposed confirmation criterion is at least 20 balanced pairs across three fresh builds with a paired 95% confidence interval wholly below 1 for each claimed win. Report inconclusive results and all regressions. Do not select the best run. Use the same revision and machine for the full winning matrix. Repeat on another architecture before generalizing.

Run cargo build, quick gate, complementary conformance sweep, Praetor over changed directories, applicable Kani, memory, IR and device checks, and full gate before shared analysis push. Preserve proof rationale, observable frame behavior, pinned layouts and volatile effects. Do not add benchmark recognition. Record disproofs and new results in dated follow-ups.

## Change history

- 2026-12-14T20:42:54+01:00 — Plan created before implementation.
- 2026-12-14 — Added investigation, counterexamples and proposed implementation sequence. Compiler changes and confirmation runs remain open.
