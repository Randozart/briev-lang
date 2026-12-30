---
schema: "codex-work-plan/v1"
created_at: "2026-12-30T16:16:47+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "8be76cff0311b65f90182d2960a78703acadeab6"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-30-154128-module-publication-and-splicing.md"]
---

# selective-import-closure

## Purpose

Reduce repeated dependency walks in selective imports while retaining module provenance, trait defaults and cycle termination.

## Approach and alternatives

Measure selective chains, diamond projections, and full imports before and after a disposable release experiment. Reject a change without repeatable savings or with altered dependency closure, alias identity, HIR or IR.

- A cross-site selection cache would need importer-specific keys and invalidation. Prefer keeping dependency traversal local to each selection.

## Scope and documentation

Resolver, regression tests, incremental architecture and roadmap. Preserve rationale and document fixpoint invariants. No syntax change.

## Verification

- Clean release runtime table, LLVM hashes, focused and negative controls, build, quick, conformance, Praetor delta, links and determinism. Full workspace before shared analysis push.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-30T16:16:47+01:00 — Plan created before implementation.

## 30 December 2026 · Dependency traversal

The old loop walked all previously selected bodies each time it found
another dependency. DeepSeek Flash proposed processing each declaration
once and separately identified the need to visit late trait defaults.
The implementation uses a local list of borrowed declarations. This
avoids an extra origin index, keeps the two existing name classifications
distinct and preserves the trait pass at the start of each round and
after convergence. The [architecture note](../architecture/incremental-compilation.md)
explains why earlier references need no replay.

Compare the two paths inside one disposable release binary on CPU 6.
Use the [previous protocol](2026-12-30-154128-module-publication-and-splicing.md)
with old, candidate, candidate, old order per input. Each run alternates
51 cold and parse-reusing roots, discarding the first pair and pooling
100 retained pairs per arm. Check structural HIR equality and exact cache
hit counts for every edit. Measure only resolution, excluding root parsing.
For depth N generate N functions, each calling its successor, ending
with an increment. Each site imports the first function by name from the
same dependency and declares a distinct wrapper. The root imports all
sites by path. The unrestricted control imports 32 files of 16 independent
functions each. Production measurements repeat with two separate binaries.

| Warm probe median in µs | Previous | Candidate |
|---|---:|---:|
| Depth 96, one site | 4984 | 1289 |
| Depth 8, one site | 243 | 218 |
| Depth 16, twelve sites | 3612 | 2335 |
| Depth 1, twelve sites | 994 | 1023 |
| Unrestricted | 4007 | 3911 |
| spsc_ring | 956 | 870 |

The benefit grows with dependency depth. The shallow diamond was slightly
slower in this probe. Concurrent load also moved the unchanged no-import
control from 127 to 82 µs. Treat small differences as inconclusive.
There is no cross-site memoization, HIR replay or change to language rules.

Both new controls passed on the original code. Suppressing state references
lost terminalValue behind a cycle and delaying trait retention to the end
lost tagValue from a newly reached module. Both tests failed with those
exact omissions before restoring the original source hash.

Evidence on the test host is under `~/.cache/briev-closure-8be7`. Check
the resolver library tests, cargo build, incremental_hir, allocation_lifetime,
policy_registry, quick, complementary conformance, src Praetor delta,
offline links, release determinism and runtime LLVM hashes. Keep independent
graphics qualification separate.

## 30 December 2026 · Repeat short cases

The first production comparison below showed a shallow diamond increase
and a large spsc_ring slowdown alongside an independent parse timer shift
from 178 to 262 µs. Repeat six complete alternating blocks on CPU 6,
retaining 600 pairs per arm per input. The apparent regressions did not
repeat under matched parse costs. Do not infer a speedup for shallow or
unrestricted imports from the small changes.

| Input | Warm before / after, µs | Independent parse before / after, µs |
|---|---:|---:|
| Unrestricted | 3865 / 3812 | 1269 / 1253 |
| Depth 1, twelve sites | 577 / 572 | 82 / 81 |
| spsc_ring | 634 / 584 | 177 / 179 |

### Follow-up scope · 30 December 2026

Probe the next HIR boundary in the private release harness. Reorder two
independent path imports and compare replayed annotations with fresh
checked lowering. Test an unchanged revision before and after the edit.
This checks the opportunity for reuse without changing any typing key.

The production release library resolved all 32 modules independently on
each revision and compared fresh checked HIR against session output.
All five comparisons matched across 512 callables. Annotation hits were
0, 512, 480, 512, 480 for initial, unchanged, swap first two imports,
unchanged and swap back. Raw module hits were 0 then 32 each time.
Only the 32 moved callables missed on each swap. This is a coverage
measurement on isolated functions, without policy inputs. Before relaxing
identity checks, measure insertions and real edits and quantify whether
the lost annotation work justifies remapping IDs.

Extend the same private probe to insert a callable at the start of the
first module and then remove it. Compare session and fresh results again.

Insertion produced 0, 512, 0, 513, 0 annotation hits with 0, 32, 31,
32, 31 raw module hits. Appending the same function to the **last** module
gave identical results. All ten independent comparisons matched. Appending
leaves prior callable positions intact, so position alone cannot explain
this miss. The shared callable return map changes and the current
`same_inputs` comparison drops all entries. First measure the cost of
invalidating the full map. A narrower key must include negative lookups
and changes to candidate sets as well as successful lookups. Preserve
fresh policy, contract and proof checking.

Measure checked lowering alone with repeated identical roots versus
alternating append/remove revisions. Compare with fresh lowering of the
same items on each iteration. This bounds the opportunity for session
reuse on the synthetic graph before extending annotation identity.

CPU 6, 104 revisions in groups of four (remove, unchanged, append,
unchanged), dropping the first group. Alternate fresh/session timing
order per group. Compare complete HIR every time outside the timer.
Exclude resolution, root parsing and destruction of the returned programs.

| Callables | Session hits | Samples | Fresh median µs | Session median µs |
|---:|---:|---:|---:|---:|
| 512 | 0 | 25 | 1719 | 3017 |
| 512 | 512 | 25 | 1715 | 1824 |
| 513 | 0 | 25 | 2026 | 3285 |
| 513 | 513 | 25 | 1966 | 2154 |

Even complete hits lost to fresh checked lowering on these small bodies.
This refutes enabling replay by default based on hit counts. Profile
entry construction, structural comparison and type transfer across
realistic body sizes first. The session remains opt-in.

## Integrated resolver

Provisional release medians in microseconds on the shared machine. These
are resolver timings only. The no-import control still checks root
declarations. Cross-process variation limits the precision of small deltas.

| Input | Cold before | Cold after | Warm before | Warm after |
|---|---:|---:|---:|---:|
| g32_16 | 5147 | 5170 | 4283 | 4332 |
| gdepth16sites12 | 3842 | 2920 | 3652 | 2578 |
| gdepth1sites12 | 703 | 712 | 587 | 598 |
| gdepth8sites1 | 271 | 247 | 242 | 214 |
| gdepth96sites1 | 5249 | 1531 | 5024 | 1363 |
| arena_bump.bv | 319 | 322 | 259 | 260 |
| recommender.bv | 90 | 80 | 90 | 81 |
| spsc_ring.bv | 776 | 1076 | 630 | 858 |

## Runtime controls

Clean baseline release build from 8be76cff0 and rebuilt candidate in
the same archive. Both ran `bash benchmarks/build_and_bench.sh --runtime`.
All 44 rows passed on each run. Times are provisional Briev and C user
seconds under concurrent builds. Ratios are Briev divided by C. The two
bridge rows check correctness only. Use emitted module hashes to judge
codegen equivalence. No runtime speed claim follows from these timings.

| Program | Briev before | C before | Ratio | Briev after | C after | Ratio |
|---|---:|---:|---:|---:|---:|---:|
| ring_buffer | 0.076911s | 0.080491s | 0.9555x | 0.077029s | 0.082451s | 0.9342x |
| float_math | 0.058025s | 0.097757s | 0.5935x | 0.058353s | 0.098709s | 0.5911x |
| float_math_nonzero | 0.179792s | 0.198010s | 0.9079x | 0.169309s | 0.185035s | 0.9150x |
| sparse_dispatch | 0.058522s | 0.053429s | 1.0953x | 0.074890s | 0.057722s | 1.2974x |
| print_loop | 0.032839s | 0.062550s | 0.5250x | 0.029740s | 0.069771s | 0.4262x |
| nbody_newton | 5.927549s | 7.662116s | 0.7736x | 5.063265s | 7.362177s | 0.6877x |
| nbody_newton_accel | 1.187529s | 0.132234s | 8.9804x | 0.891159s | 0.108878s | 8.1849x |
| nbody_sqrt | 2.452812s | 3.323496s | 0.7380x | 2.391566s | 3.254975s | 0.7347x |
| nbody_sqrt_idio | 1.878246s | 2.044539s | 0.9186x | 1.837767s | 1.941947s | 0.9463x |
| fasta | 0.233420s | 0.298489s | 0.7820x | 0.228990s | 0.283098s | 0.8088x |
| fannkuch_redux | 0.062819s | 0.057600s | 1.0906x | 0.066796s | 0.060929s | 1.0963x |
| mandelbrot | 0.743861s | 0.660254s | 1.1266x | 0.704100s | 0.632758s | 1.1127x |
| kalman_filter_runtime | 0.471951s | 0.482479s | 0.9781x | 0.448741s | 0.478102s | 0.9385x |
| knucleotide | 0.217504s | 0.207279s | 1.0493x | 0.214367s | 0.216699s | 0.9892x |
| cancel_math | 0.048434s | 0.064506s | 0.7508x | 0.049671s | 0.064140s | 0.7744x |
| bit_clear | pass | pass | pass | pass | pass | pass |
| queue_drain | 0.095458s | 0.074165s | 1.2870x | 0.101015s | 0.081862s | 1.2339x |
| queue_drain_sym | 0.032109s | 0.051747s | 0.6204x | 0.034252s | 0.057041s | 0.6004x |
| queue_drain_idio | 0.212460s | - | N/A | 0.203897s | - | N/A |
| stack_push_pop | 0.074792s | 0.069973s | 1.0688x | 0.066998s | 0.068340s | 0.9803x |
| interval_step | 0.064045s | 0.065486s | 0.9779x | 0.067805s | 0.068258s | 0.9933x |
| telemetry_stream | 0.159551s | 0.169114s | 0.9434x | 0.158221s | 0.171281s | 0.9237x |
| pid_control | 0.388758s | 0.366204s | 1.0615x | 0.354067s | 0.335760s | 1.0545x |
| matrix_pipeline | 0.302989s | 0.289973s | 1.0448x | 0.301463s | 0.291758s | 1.0332x |
| accumulator_flush | 0.097750s | 0.149515s | 0.6537x | 0.090690s | 0.150103s | 0.6041x |
| sweep_sparse | 0.192823s | 0.181859s | 1.0602x | 0.189329s | 0.163930s | 1.1549x |
| sweep_mid | 0.181847s | 0.184559s | 0.9853x | 0.170475s | 0.179294s | 0.9508x |
| sweep_dense | 0.372774s | 0.393398s | 0.9475x | 0.364393s | 0.379574s | 0.9600x |
| sweep_arr | 0.378827s | 0.395114s | 0.9587x | 0.359251s | 0.390829s | 0.9192x |
| series_converge | pass | pass | pass | pass | pass | pass |
| global_lifetime | 0.063556s | 0.076294s | 0.8330x | 0.067872s | 0.076048s | 0.8924x |
| deep_recursion | pass | pass | pass | pass | pass | pass |
| arena_churn | 0.035404s | 0.064027s | 0.5529x | 0.039649s | 0.064884s | 0.6110x |
| linked_list | 1.922092s | 1.865468s | 1.0303x | 1.722719s | 1.676971s | 1.0272x |
| hash_ops | 1.001867s | 0.936169s | 1.0701x | 0.766448s | 0.694278s | 1.1039x |
| hash_ops_idio | 0.793953s | 0.726648s | 1.0926x | 0.725644s | 0.692390s | 1.0480x |
| enemy_swarm | 0.114929s | 0.141535s | 0.8120x | 0.108720s | 0.123222s | 0.8823x |
| recommender | 0.015586s | 0.015599s | 0.9991x | 0.015687s | 0.015612s | 1.0048x |
| ws_frame | 0.071485s | 0.068623s | 1.0417x | 0.066829s | 0.068372s | 0.9774x |
| fsm_dispatch | 0.177400s | 0.187714s | 0.9450x | 0.168899s | 0.176096s | 0.9591x |
| arena_bump | 0.379686s | 0.165722s | 2.2910x | 0.366949s | 0.179316s | 2.0463x |
| spsc_ring | 0.190435s | 0.092781s | 2.0525x | 0.196526s | 0.093878s | 2.0934x |
| bridge_glue | pass | pass | pass | pass | pass | pass |
| bridge_multi | pass | pass | pass | pass | pass | pass |
