---
schema: "codex-work-plan/v1"
created_at: "2026-12-31T00:11:02+01:00"
timezone: "Europe/Amsterdam"
status: "completed"
baseline_commit: "5825410a676fb9cc79e843c9c082c7132dce98c4"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-30-223030-checker-seeds.md"]
---

# proof-search-cost

## Purpose

Separate proof decomposition, fact search and solver costs after 5825410a6.

## Approach and alternatives

Measure exclusive release intervals and counts on four edits. Optimize measured repeated work only. Reject verdict, snapshot or IR drift and unrepeated gains.

- Avoid persistent caches and invalidation. Retain the current proof order and reasoning limits.

## Scope and documentation

Callgate proof engine. Preserve comments, diagnostics and contracts. Update architecture and roadmap.

## Verification

- Clean 44-case release suite before and after, IR equality, paired edits and bare controls, negative tests, build, quick plus conformance, Praetor delta, links and determinism. Full before push.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-31T00:11:02+01:00 — Plan created before implementation.

### 00:12 CET · Disjunction audit

The fact search in prove_disjunction returns Proven when a fact
contradicts any single alternative. Test the counterexample with one
unknown alternative and then with both alternatives refuted. Retain
complementary alternatives inside the goal, as well as late positive
evidence. If confirmed, correct the inference, record it in BUGS.md and
count the changed verdicts as an intentional correction. The four
qualified workloads must still match. No change to source syntax.

Both counterexamples produced Proven on 5825410a6. The correction
requires at least one proven arm or a complementary pair in the goal
and refutes a disjunction only when all arms are refuted. Visit each
arm once. The initial corrected build passed 48 callgate tests.

### Measurement design

Repeat the [checker experiment](2026-12-30-223030-checker-seeds.md)
on CPU 6. Use a separate release archive for nested exclusive phase
timers. Validate eight checked HIR snapshots, including fresh and replay
outputs on every edit and undo. Retain four cycles after warmup, with
16 edit rows per program. Instrument prove_smt_formula before any cache
lookup, including a separate positive control using a trivial formula.
Count calls to the in-process Fourier–Motzkin elimination separately.
Timing includes probe overhead. Do not compare instrumented times with
production medians. Keep all probes out of shipped code.

Two DeepSeek V4.1 Flash briefs identified redundant fact normalization.
One proposed an eager vector and one proposed lazy, per-proof storage.
Reject eager normalization when direct or structural proofs can exit
early. Preserve linear relevance order, checked arithmetic, solver
budgets and raw structural facts. Investigate actual phase costs first.

The isolated test harness could not link the release library during its rebuild. Use the existing debug library only for lexer and AST support, compiling each callgate source directly into the harness. Run the actual Cargo tests separately.

### Implementation and comparison

Normalization was the largest separately timed stage, with 9,288–11,058
entries on the baseline. The SMT entry probe fired in the positive
control and recorded no calls during the workloads. The local solver
uses difference constraints and bounded Fourier–Motzkin elimination.
Correct the callgate module overview accordingly.

Create one index after derived facts are appended. Allocate slots only
on the first linear request and populate each reached comparison once.
A failed conversion stays unavailable for that proof. Use the same
linear iterator for direct implication, difference edges, connected
linear constraints, negated goals and interval bounds. Preserve raw
structural tests and fact order. Skip the duplicate structural search.
A filtered list of references gives the connected component scan stable
indices and preserves the original elimination order.

The first new mixed-fact test expected transitive contradiction to
produce Refuted. Both the unoptimized and optimized checker returned
Unproven. The local refutation path looks for direct negative evidence.
Keep the transitive positive test and exercise refutation directly with
`z <= 4` against `z > 4`. This was a test-only adjustment. The release
build excludes the test module. Both isolated implementations and the
candidate Cargo selection passed all 49 callgate tests.

The isolated comparison used the disjunction correction on both sides.
For each ordered pair of 23 expressions, append a third fact indexed by
(i + 2j) modulo 23 and try every expression as a goal. Include variable
bounds, transitive inequalities, nonlinear products, opaque calls,
predicates and negations, conjunctions, disjunctions, a mask and a
large integer. All 12,167 verdicts agreed across the two searches,
including 2,953 proven, 1,232 refuted and 7,982 unproven. This checks
preservation under the optimization. It cannot establish soundness of
the original reasoning rules.

### Baseline exclusive profile

| Input | Queries | Normalizations | Setup | Fallback | Core | Normalize | Difference | Linear | Interval | FM | Definitions | Atoms | Or | Simplify | Length | Split | Frontend |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| arena_bump | 617 | 9380 | 1.030 | 0.377 | 1.381 | 6.327 | 2.326 | 1.291 | 0.729 | 0.198 | 0.183 | 0.212 | 0.005 | 1.410 | 0.213 | 0.284 | 73.091 |
| linked_list | 610 | 9288 | 0.594 | 0.207 | 0.778 | 3.462 | 1.361 | 0.704 | 0.402 | 0.120 | 0.113 | 0.128 | 0.003 | 0.793 | 0.120 | 0.157 | 41.319 |
| spsc_ring | 630 | 9368 | 0.592 | 0.202 | 0.757 | 3.346 | 1.344 | 0.694 | 0.389 | 0.111 | 0.106 | 0.121 | 0.003 | 0.812 | 0.120 | 0.157 | 41.924 |
| recommender | 675 | 11058 | 0.687 | 0.436 | 0.909 | 4.306 | 1.750 | 0.849 | 0.443 | 0.121 | 0.254 | 0.196 | 0.003 | 0.944 | 0.129 | 0.168 | 47.834 |

### Candidate exclusive profile

| Input | Queries | Normalizations | Setup | Fallback | Core | Normalize | Difference | Linear | Interval | FM | Definitions | Atoms | Or | Simplify | Length | Split | Frontend |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| arena_bump | 617 | 2227 | 0.702 | 0.199 | 0.580 | 0.988 | 1.308 | 0.577 | 0.324 | 0.115 | 0.107 | 0.114 | 0.002 | 0.818 | 0.119 | 0.161 | 39.685 |
| linked_list | 610 | 2203 | 0.788 | 0.233 | 0.651 | 1.114 | 1.421 | 0.651 | 0.368 | 0.124 | 0.113 | 0.129 | 0.003 | 0.939 | 0.137 | 0.185 | 43.142 |
| spsc_ring | 630 | 2229 | 1.073 | 0.312 | 0.924 | 1.584 | 1.953 | 0.862 | 0.501 | 0.179 | 0.164 | 0.172 | 0.003 | 1.327 | 0.189 | 0.264 | 62.433 |
| recommender | 675 | 2584 | 1.009 | 0.541 | 0.841 | 1.518 | 1.980 | 0.832 | 0.434 | 0.150 | 0.298 | 0.231 | 0.003 | 1.176 | 0.161 | 0.212 | 53.281 |

The two count columns are medians per edit. Other columns are milliseconds.
Setup includes cleanup. Core includes the direct fact search excluding
normalization. FM measures elimination itself, linear includes preparing
its inputs. Split measures conjunction decomposition. The normalizer ran
76.2–76.6% fewer times across the programs. The number of queries stayed
constant. Neither workload run reached the SMT entry. The separate
positive controls each recorded one handoff. Instrumentation and host load
affect elapsed times, especially the first baseline and third candidate
rows. Use counts for mechanism evidence.

### First paired run

Repeat six A/B/B/A blocks of the release drivers on CPU 6 with fresh and
replay checks against eight previously qualified snapshots per process.
Retain two cycles after warmup and require 48 fresh observations per input
and mode per build. Hit denotes an unchanged source input. The table
reports time before HIR on fresh runs, plus first compilation including
HIR on 24 separate launches per build. Process CPU includes comparisons
and output, so compare only within a row. Positive percentages indicate
reductions. The two halves disagreed on three edits. The host had many
concurrent compiler processes. Retain the run but require a repeat.

| Input | Mode | Before ms | After ms | Reduction | First half | Second half |
|---|---|---:|---:|---:|---:|---:|
| arena_bump | edit | 50.805 | 52.067 | -2.5% | 8.8% | -6.7% |
| arena_bump | hit | 47.748 | 49.072 | -2.8% | 5.9% | -21.3% |
| linked_list | edit | 47.463 | 44.509 | 6.2% | 12.4% | -15.6% |
| linked_list | hit | 43.799 | 48.338 | -10.4% | 3.2% | -2.3% |
| spsc_ring | edit | 52.282 | 46.358 | 11.3% | 20.9% | -5.1% |
| spsc_ring | hit | 60.763 | 43.626 | 28.2% | 30.8% | 9.0% |
| recommender | edit | 72.010 | 47.820 | 33.6% | 24.2% | 32.2% |
| recommender | hit | 70.665 | 48.120 | 31.9% | 17.8% | 25.8% |
| no-stdlib | first compile | 4.594 | 5.423 | -18.1% | -18.8% | -10.5% |
| arena_bump | first compile | 80.971 | 74.857 | 7.6% | 8.5% | 6.4% |
| std | process CPU | 106.380 | 96.966 | 8.8% | 7.9% | 5.6% |
| bare | process CPU | 8.203 | 10.014 | -22.1% | -25.2% | 2.0% |
| driver | process CPU | 6909.944 | 6085.748 | 11.9% | 13.1% | 8.6% |

### Second paired run

| Input | Mode | Before ms | After ms | Reduction | First half | Second half |
|---|---|---:|---:|---:|---:|---:|
| arena_bump | edit | 49.259 | 44.978 | 8.7% | 5.7% | 12.3% |
| arena_bump | hit | 46.888 | 42.600 | 9.1% | 5.4% | 7.9% |
| linked_list | edit | 43.029 | 41.633 | 3.2% | 7.4% | 3.5% |
| linked_list | hit | 45.531 | 41.812 | 8.2% | 10.4% | 8.6% |
| spsc_ring | edit | 45.895 | 45.513 | 0.8% | 13.2% | -9.1% |
| spsc_ring | hit | 45.615 | 47.772 | -4.7% | 9.4% | -11.0% |
| recommender | edit | 51.817 | 51.281 | 1.0% | 5.8% | -2.8% |
| recommender | hit | 53.648 | 52.306 | 2.5% | -0.8% | 13.1% |
| no-stdlib | first compile | 5.128 | 5.103 | 0.5% | 0.6% | 0.0% |
| arena_bump | first compile | 64.698 | 65.297 | -0.9% | 16.6% | -9.0% |
| std | process CPU | 85.237 | 84.142 | 1.3% | 13.9% | -5.8% |
| bare | process CPU | 9.399 | 9.284 | 1.2% | 1.7% | 0.9% |
| driver | process CPU | 5895.182 | 5617.535 | 4.7% | 5.8% | 6.0% |

The second run reduced overall driver CPU by 4.7% (5.8% and 6.0%
within halves), but spsc_ring through checked HIR was 1.0% slower
and the split results varied. Load averaged 23–25 on 32 hardware
threads. To separate scheduler delay from the actual proof work,
measure both callgate versions inside one process with the same parsed
inputs and alternate their order. Use the same disjunction correction
on both sides. Record process CPU and elapsed times and validate every
verdict. Repeat the four edit drivers when load permits.

### Isolated comparison and third paired run

Compile the two callgate modules together with rustc -O. Use the same
12,167 parsed cases in memory, verify every verdict, discard two warmup
pairs and alternate the order for 20 measured pairs on CPU 6. Process
CPU medians were 129.470 and 92.459 ms and elapsed medians were 130.032
and 92.880 ms. All 20 pairs improved on both measures. This 28.6% CPU
reduction applies only to the generated search workload.

The third paired run used the same drivers after the runtime suite
finished. One-minute load averages at start and finish were 12.8 and
14.1. All four fresh edits improved in both halves. Driver CPU improved
across all three runs. Only the third run supports a consistent per-edit
estimate. Times remain host-specific.

| Input | Mode | Before ms | After ms | Reduction | First half | Second half |
|---|---|---:|---:|---:|---:|---:|
| arena_bump | edit | 40.781 | 37.675 | 7.6% | 7.3% | 7.1% |
| arena_bump | hit | 40.796 | 37.840 | 7.2% | 9.0% | 6.0% |
| linked_list | edit | 40.483 | 37.294 | 7.9% | 8.0% | 7.1% |
| linked_list | hit | 40.700 | 37.039 | 9.0% | 10.2% | 8.1% |
| spsc_ring | edit | 42.557 | 38.891 | 8.6% | 8.1% | 8.7% |
| spsc_ring | hit | 42.452 | 39.223 | 7.6% | 8.1% | 6.1% |
| recommender | edit | 48.030 | 44.134 | 8.1% | 9.6% | 7.0% |
| recommender | hit | 48.286 | 43.970 | 8.9% | 8.5% | 9.6% |
| no-stdlib | first compile | 3.248 | 3.270 | -0.7% | -1.0% | -0.5% |
| arena_bump | first compile | 48.609 | 45.429 | 6.5% | 5.5% | 6.8% |
| std | process CPU | 62.017 | 59.083 | 4.7% | 4.1% | 5.8% |
| bare | process CPU | 5.746 | 5.792 | -0.8% | -0.6% | -1.3% |
| driver | process CPU | 5238.734 | 4916.104 | 6.2% | 9.1% | 11.4% |

Add the paired checked lowering time to each fresh edit before taking
the median. This excludes code generation and linking.

| Program | Before ms | After ms | Reduction |
|---|---:|---:|---:|
| arena_bump | 44.460 | 41.244 | 7.2% |
| linked_list | 44.203 | 40.997 | 7.3% |
| spsc_ring | 46.328 | 42.699 | 7.8% |
| recommender | 51.946 | 48.052 | 7.5% |

The bare first compile was 0.022 ms slower in this run. Four additional
blocks of 64 launches per build alternating ABBA and BAAB were 0.9–1.8%
slower. A separate instrumented first-compile probe counted zero calls
to every measured callgate stage in that 128-function no-stdlib program,
against 617 queries and 2,227 normalization calls for arena_bump. Both
snapshot digests matched. The slowdown is measurable and unexplained.
Do not infer a gain for inputs without proof work. Separate binary layout
and cold frontend costs in the next investigation. For the proof-heavy
path, measure difference graph construction and traversal separately.
The corrected search entered difference, linear and elimination stages
four additional times per edit on each input. Query counts and checked
HIR remained unchanged.

### Verification

Evidence in `~/.cache/briev-proof-5825/` includes the drivers, phase
profiles, differential harness, three paired runs, runtime logs, IR
hashes and final-report. Compare all 42 runtime modules and run
`bash benchmarks/ll_determinism_check.sh`. Compare
`praetor validate --warn --target src/proof_engine` with baseline.
Preflight reduced findings from 30 to 28. Check local links and anchors.
Run `cargo build`, compiler integration targets incremental_hir,
contract_gate_parity, proof_census, test_contract and hir_verify_negatives,
library hir:: tests, `bash scripts/gate.sh quick` and
`cargo nextest run -p briev-compiler --lib -E 'test(~conformance_sweep)' --no-tests fail`.
Kani remains opt-in and unverified. No kernel changes. Full gate before push.

- 2026-12-31T00:37:10+01:00 — Measured the local prover, fixed disjunction reasoning and qualified per-query reuse. Final gate evidence retained separately.

## Runtime controls

Clean baseline release build from 5825410a6 and rebuilt candidate in
the same archive. Both ran `bash benchmarks/build_and_bench.sh --runtime`.
All 44 rows passed on each run. Times are provisional Briev and C user
seconds under concurrent builds. Ratios are Briev divided by C. The two
bridge rows check correctness only. Use emitted module hashes to judge
codegen equivalence. No runtime speed claim follows from these timings.

| Program | Briev before | C before | Ratio | Briev after | C after | Ratio |
|---|---:|---:|---:|---:|---:|---:|
| ring_buffer | 0.079358s | 0.083505s | 0.9503x | 0.085581s | 0.076680s | 1.1160x |
| float_math | 0.058943s | 0.097308s | 0.6057x | 0.050763s | 0.088351s | 0.5745x |
| float_math_nonzero | 0.199224s | 0.214778s | 0.9275x | 0.168072s | 0.189909s | 0.8850x |
| sparse_dispatch | 0.062232s | 0.057656s | 1.0793x | 0.086747s | 0.070755s | 1.2260x |
| print_loop | 0.033903s | 0.063169s | 0.5367x | 0.029822s | 0.055908s | 0.5334x |
| nbody_newton | 4.993356s | 7.426136s | 0.6724x | 5.838313s | 8.106289s | 0.7202x |
| nbody_newton_accel | 0.966474s | 0.116514s | 8.2949x | 1.209885s | 0.148059s | 8.1716x |
| nbody_sqrt | 2.572124s | 3.393128s | 0.7580x | 2.656684s | 3.543382s | 0.7497x |
| nbody_sqrt_idio | 1.983686s | 2.117313s | 0.9368x | 2.028781s | 2.267533s | 0.8947x |
| fasta | 0.239813s | 0.323493s | 0.7413x | 0.238585s | 0.326480s | 0.7307x |
| fannkuch_redux | 0.070309s | 0.058119s | 1.2097x | 0.065758s | 0.064468s | 1.0200x |
| mandelbrot | 0.733710s | 0.713093s | 1.0289x | 0.891939s | 0.812206s | 1.0981x |
| kalman_filter_runtime | 0.485962s | 0.532386s | 0.9127x | 0.527005s | 0.582158s | 0.9052x |
| knucleotide | 0.240131s | 0.221581s | 1.0837x | 0.224224s | 0.223876s | 1.0015x |
| cancel_math | 0.056974s | 0.067287s | 0.8467x | 0.047898s | 0.064159s | 0.7465x |
| bit_clear | pass | pass | pass | pass | pass | pass |
| queue_drain | 0.102682s | 0.087613s | 1.1719x | 0.103263s | 0.092083s | 1.1214x |
| queue_drain_sym | 0.033310s | 0.057239s | 0.5819x | 0.029827s | 0.052893s | 0.5639x |
| queue_drain_idio | 0.204003s | - | N/A | 0.206365s | - | N/A |
| stack_push_pop | 0.071979s | 0.069843s | 1.0305x | 0.077505s | 0.064068s | 1.2097x |
| interval_step | 0.062507s | 0.065164s | 0.9592x | 0.067759s | 0.066430s | 1.0200x |
| telemetry_stream | 0.160245s | 0.172903s | 0.9267x | 0.157586s | 0.209278s | 0.7529x |
| pid_control | 0.385911s | 0.386774s | 0.9977x | 0.368368s | 0.354940s | 1.0378x |
| matrix_pipeline | 0.316238s | 0.299444s | 1.0560x | 0.304603s | 0.283816s | 1.0732x |
| accumulator_flush | 0.095144s | 0.155654s | 0.6112x | 0.101756s | 0.158065s | 0.6437x |
| sweep_sparse | 0.193543s | 0.181567s | 1.0659x | 0.187991s | 0.171983s | 1.0930x |
| sweep_mid | 0.175528s | 0.189202s | 0.9277x | 0.173221s | 0.220359s | 0.7860x |
| sweep_dense | 0.401071s | 0.399449s | 1.0040x | 0.362256s | 0.380681s | 0.9516x |
| sweep_arr | 0.373997s | 0.391437s | 0.9554x | 0.369892s | 0.380864s | 0.9711x |
| series_converge | pass | pass | pass | pass | pass | pass |
| global_lifetime | 0.104789s | 0.103761s | 1.0099x | 0.061280s | 0.079454s | 0.7712x |
| deep_recursion | pass | pass | pass | pass | pass | pass |
| arena_churn | 0.060943s | 0.086583s | 0.7038x | 0.044582s | 0.069663s | 0.6399x |
| linked_list | 2.822018s | 2.421082s | 1.1656x | 2.247213s | 2.019246s | 1.1128x |
| hash_ops | 1.196895s | 1.142184s | 1.0478x | 1.090472s | 0.982948s | 1.1093x |
| hash_ops_idio | 0.843314s | 0.817626s | 1.0314x | 0.844951s | 0.762286s | 1.1084x |
| enemy_swarm | 0.140692s | 0.149503s | 0.9410x | 0.119155s | 0.137429s | 0.8670x |
| recommender | 0.014872s | 0.014985s | 0.9924x | 0.016630s | 0.016645s | 0.9991x |
| ws_frame | 0.060569s | 0.058659s | 1.0325x | 0.070410s | 0.069203s | 1.0174x |
| fsm_dispatch | 0.202734s | 0.221166s | 0.9166x | 0.181713s | 0.193803s | 0.9376x |
| arena_bump | 0.364061s | 0.175950s | 2.0691x | 0.391057s | 0.183427s | 2.1319x |
| spsc_ring | 0.209318s | 0.094267s | 2.2204x | 0.198256s | 0.093639s | 2.1172x |
| bridge_glue | pass | pass | pass | pass | pass | pass |
| bridge_multi | pass | pass | pass | pass | pass | pass |
