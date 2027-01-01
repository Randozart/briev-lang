# Guarded contract arms and bounded field presence

Created 2027-01-01T09:06:16+01:00 Europe/Amsterdam on 150e97fdd.
Follow [field misses and scopes](2027-01-01-031534-field-misses-retries-contract-scopes.md).

Prove ordered guarded contracts over immutable field reads. Check each
binding independently, require total coverage and reject effects. Probe
true, false, shadowed, overlapping and missing arms before extending the
private scalar bridge. Avoid treating every branch guard as a global fact.

Attribute remaining misses to column lifetime and budget. Trial bounded
compact storage against a clean release and exact uncached unions. Reject
if gains do not repeat across both Codebender roots or memory scales
with absent pairs. Preserve exact equality and full retry. Run both
runtime matrices, compare raw and optimized LLVM, targeted controls,
build, Praetor delta, links, quick, complementary conformance and full.
Keep rationale and update roadmap, architecture and bugs. No language
change. Evidence in ~/.cache/briev-guarded-0906.

## 2027-01-01 · Projection decision

The original CLI returned skipped for ordered, overlapping, wrong-arm
and wrong-fallback probes. It rejected a missing fallback at type
checking. The new CLI control failed first on ordered (unknown).
DeepSeek Flash proposed scoped reverse folding and independently
identified the lack of general conditional SMT encoding. Use Boolean
selection on checked predicates only. A 64-arm admission bound limits
the depth introduced by a flat list. Larger matches stay unsupported.
Reject even a lone guarded wildcard without a fallback at projection.
The first negative test incorrectly expected every counterexample to
stop the build. Input zero alone refutes the three boundary examples,
so smt_discharge explicitly leaves them unproven. Preserve that policy
and separately require a violation when a true guard selects term != x.

## Base runtime matrix

| Benchmark | Briev user | C user | Ratio | Winner | Correct |
|---|---:|---:|---:|---|---|
| ring_buffer | 0.074476s | 0.076398s | 0.9748x | Briev | MATCH |
| float_math | 0.057839s | 0.096548s | 0.5990x | Briev | MATCH |
| float_math_nonzero | 0.178579s | 0.194459s | 0.9183x | Briev | MATCH |
| sparse_dispatch | 0.063037s | 0.055556s | 1.1346x | C | MATCH |
| print_loop | 0.034127s | 0.061559s | 0.5543x | Briev | MATCH |
| nbody_newton | 5.484720s | 7.949036s | 0.6899x | Briev | MATCH |
| nbody_newton_accel | 1.273743s | 0.132702s | 9.5984x | C | MATCH |
| nbody_sqrt | 2.821097s | 3.663824s | 0.7699x | Briev | MATCH |
| nbody_sqrt_idio | 2.576353s | 2.454746s | 1.0495x | C | MATCH |
| fasta | 0.229995s | 0.317188s | 0.7251x | Briev | MATCH |
| fannkuch_redux | 0.058692s | 0.060943s | 0.9630x | Briev | MATCH |
| mandelbrot | 0.782593s | 0.718268s | 1.0895x | C | MATCH |
| kalman_filter_runtime | 0.492157s | 0.507238s | 0.9702x | Briev | MATCH |
| knucleotide | 0.218400s | 0.234467s | 0.9314x | Briev | MATCH |
| cancel_math | 0.056488s | 0.066289s | 0.8521x | Briev | MATCH |
| bit_clear |  |  |  | correctness-only | MATCH |
| queue_drain | 0.092671s | 0.076508s | 1.2112x | C | MATCH |
| queue_drain_sym | 0.031422s | 0.051068s | 0.6152x | Briev | MATCH |
| queue_drain_idio | 0.203983s | - | N/A | native | PASS |
| stack_push_pop | 0.069276s | 0.062844s | 1.1023x | C | MATCH |
| interval_step | 0.069799s | 0.061760s | 1.1301x | C | MATCH |
| telemetry_stream | 0.153371s | 0.195053s | 0.7863x | Briev | MATCH |
| pid_control | 0.365166s | 0.363571s | 1.0043x | C | MATCH |
| matrix_pipeline | 0.306702s | 0.284756s | 1.0770x | C | MATCH |
| accumulator_flush | 0.089049s | 0.157848s | 0.5641x | Briev | MATCH |
| sweep_sparse | 0.189688s | 0.172938s | 1.0968x | C | MATCH |
| sweep_mid | 0.177088s | 0.196773s | 0.8999x | Briev | MATCH |
| sweep_dense | 0.363852s | 0.381918s | 0.9526x | Briev | MATCH |
| sweep_arr | 0.372691s | 0.383447s | 0.9719x | Briev | MATCH |
| series_converge |  |  |  | correctness-only | MATCH |
| global_lifetime | 0.078208s | 0.071786s | 1.0894x | C | MATCH |
| deep_recursion |  |  |  | correctness-only | MATCH |
| arena_churn | 0.040710s | 0.067884s | 0.5997x | Briev | MATCH |
| linked_list | 2.052105s | 2.020114s | 1.0158x | C | MATCH |
| hash_ops | 1.089290s | 0.960514s | 1.1340x | C | MATCH |
| hash_ops_idio | 0.805746s | 0.762996s | 1.0560x | C | MATCH |
| enemy_swarm | 0.100470s | 0.125590s | 0.7999x | Briev | MATCH |
| recommender | 0.015227s | 0.012433s | 1.2247x | C | MATCH |
| ws_frame | 0.069109s | 0.062852s | 1.0995x | C | MATCH |
| fsm_dispatch | 0.181299s | 0.178172s | 1.0175x | C | MATCH |
| arena_bump | 0.369206s | 0.167593s | 2.2029x | C | MATCH |
| spsc_ring | 0.212832s | 0.081430s | 2.6136x | C | MATCH |
| bridge_glue |  |  |  | bridge | PASS |
| bridge_multi |  |  |  | bridge | UNAVAILABLE |

## 2027-01-01 · Ownership experiment and decision

Two Flash workers explored bounded misses and page accounting. A
follow-up suggested consulting the root map itself. That already costs
a tree lookup per miss, and empty writes can create keys. Instead index
positive facts by field and root. Storage grows with populated pairs,
including single-page values that cannot share identities. This is a
different bound from the old fixed root budget. A sparse workload with
one field per root can pay one page and one key per pair. No negative
entry survives or needs invalidation. The exact equality, representative
page budget and bypass retry stay unchanged.

The old cache hit 1,874,018 of 6,817,842 missing client slots. Another
2,430,664 lacked live columns and 2,397,476 faced a full budget.
Application counts were 2,595,013 of 9,563,135, with 2,955,925 lacking
columns and 3,899,743 facing the cap. The positive index reached 2,381
and 3,069 pages respectively. For each of four variants we compared
7,669 client and 8,480 application wide reads with the complete uncached
union, including 9 and 57 bypasses. All matched.

Exploratory medians in seconds for four balanced runs with overlapping
host work follow. Use these for selection only. The presence-first
variant reduced CPU in all eight pairs. The larger negative cache and
the extra identity probe were less consistent.

| Variant | Client CPU | Application CPU |
|---|---:|---:|
| Current budget | 6.081 | 8.726 |
| Four times as many negatives including missing columns | 5.194 | 8.425 |
| Presence first | 4.610 | 7.268 |
| Identity before presence | 4.636 | 7.612 |

The baseline matrix lacked the optional Node dependency. After installing
koffi 3.5.1 in the disposable archives, the baseline Node bridge matched
the protocol and reference. Leave the original matrix status intact.
The generated LLVM comparison checks for changes in emitted programs.
The optimization targets only the compiler's internal ownership solver.

## 2027-01-01 · Production measurements

Six pairs per archived Codebender root used fresh release processes,
alternating order on one pinned core. Each check required status zero,
exact OK and no stderr. All twelve pairs improved in CPU time. The
application measurements concern compiler checks only.

| Root | Median wall s before → after | Median CPU s | Median peak KiB |
|---|---:|---:|---:|
| Client | 5.106 → 4.056 | 5.080 → 4.036 | 397930 → 396266 |
| Application | 8.049 → 6.602 | 8.009 → 6.571 | 512294 → 510928 |

Dropping the index from the clone in a disposable build tripped the
absent-slot assertion in field_presence_follows_facts_across_clone_and_reset.
With copying restored, 187 reclamation, 92 verifier library and 15 report
tests passed. The mixed evidence fixture retained its failing exit and
byte-identical report. The later added clone control is test-only.

## Bounded runtime matrix

| Benchmark | Briev user | C user | Ratio | Winner | Correct |
|---|---:|---:|---:|---|---|
| ring_buffer | 0.073069s | 0.079639s | 0.9175x | Briev | MATCH |
| float_math | 0.050367s | 0.083626s | 0.6022x | Briev | MATCH |
| float_math_nonzero | 0.170279s | 0.195680s | 0.8701x | Briev | MATCH |
| sparse_dispatch | 0.055585s | 0.052121s | 1.0664x | C | MATCH |
| print_loop | 0.030022s | 0.055181s | 0.5440x | Briev | MATCH |
| nbody_newton | 5.193839s | 7.539040s | 0.6889x | Briev | MATCH |
| nbody_newton_accel | 0.973678s | 0.118335s | 8.2281x | C | MATCH |
| nbody_sqrt | 2.492385s | 3.413747s | 0.7301x | Briev | MATCH |
| nbody_sqrt_idio | 1.989749s | 2.246277s | 0.8857x | Briev | MATCH |
| fasta | 0.231569s | 0.334108s | 0.6930x | Briev | MATCH |
| fannkuch_redux | 0.073081s | 0.073159s | 0.9989x | Briev | MATCH |
| mandelbrot | 0.782118s | 0.671514s | 1.1647x | C | MATCH |
| kalman_filter_runtime | 0.475604s | 0.525722s | 0.9046x | Briev | MATCH |
| knucleotide | 0.213559s | 0.224144s | 0.9527x | Briev | MATCH |
| cancel_math | 0.048254s | 0.066897s | 0.7213x | Briev | MATCH |
| bit_clear |  |  |  | correctness-only | MATCH |
| queue_drain | 0.112670s | 0.072723s | 1.5493x | C | MATCH |
| queue_drain_sym | 0.029220s | 0.058744s | 0.4974x | Briev | MATCH |
| queue_drain_idio | 0.203452s | - | N/A | native | PASS |
| stack_push_pop | 0.072964s | 0.067290s | 1.0843x | C | MATCH |
| interval_step | 0.056281s | 0.064249s | 0.8759x | Briev | MATCH |
| telemetry_stream | 0.154289s | 0.198270s | 0.7781x | Briev | MATCH |
| pid_control | 0.360077s | 0.361920s | 0.9949x | Briev | MATCH |
| matrix_pipeline | 0.300632s | 0.286153s | 1.0505x | C | MATCH |
| accumulator_flush | 0.114766s | 0.151992s | 0.7550x | Briev | MATCH |
| sweep_sparse | 0.189863s | 0.176582s | 1.0752x | C | MATCH |
| sweep_mid | 0.176294s | 0.186068s | 0.9474x | Briev | MATCH |
| sweep_dense | 0.382282s | 0.400201s | 0.9552x | Briev | MATCH |
| sweep_arr | 0.377774s | 0.382038s | 0.9888x | Briev | MATCH |
| series_converge |  |  |  | correctness-only | MATCH |
| global_lifetime | 0.065002s | 0.088506s | 0.7344x | Briev | MATCH |
| deep_recursion |  |  |  | correctness-only | MATCH |
| arena_churn | 0.037589s | 0.067846s | 0.5540x | Briev | MATCH |
| linked_list | 2.113484s | 1.882959s | 1.1224x | C | MATCH |
| hash_ops | 1.047032s | 0.932236s | 1.1231x | C | MATCH |
| hash_ops_idio | 0.791570s | 0.757046s | 1.0456x | C | MATCH |
| enemy_swarm | 0.113510s | 0.130791s | 0.8678x | Briev | MATCH |
| recommender | 0.015976s | 0.015854s | 1.0076x | C | MATCH |
| ws_frame | 0.069346s | 0.070455s | 0.9842x | Briev | MATCH |
| fsm_dispatch | 0.174005s | 0.184326s | 0.9440x | Briev | MATCH |
| arena_bump | 0.370738s | 0.173677s | 2.1346x | C | MATCH |
| spsc_ring | 0.190476s | 0.089855s | 2.1198x | C | MATCH |
| bridge_glue |  |  |  | bridge | PASS |
| bridge_multi |  |  |  | bridge | PASS |

All 44 candidate rows passed (41 matched, three standalone or bridge
passes). The 42 generated modules were byte-identical before and after
`opt -passes='default<O3>,verify'` when comparing corresponding arms.
Runtime matrices overlapped other host work and qualify outputs only.
No application runtime improvement is inferred from those timings.

## 2027-01-01 · Final validation

The isolated build added no warnings. Praetor passed each touched
source directory, with no change to the broader baseline of 383 analysis,
149 HIR and 35 verifier diagnostics. Quick and complementary conformance
passed. Full workspace passed 6,207 tests with 31 skipped. No Kani
proof or device qualification was run. Six DeepSeek V4.1 Flash tasks
contributed designs, tests and review. Measurements and validation ran
locally. The next steps are compound arm predicates and sparse graph
profiles as tracked in the [roadmap](../ROADMAP.md#next-batch).
