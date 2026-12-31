# Production wide-read identities

Created 2026-12-31T21:33:57+01:00 Europe/Amsterdam at 80aab7429.
Follow the [release experiment](2026-12-31-211832-ownership-identities.md)
which reduced median check time by 51% and 47% at 7–11 MiB additional RSS.

Run a clean release runtime matrix before editing compiler sources.
Centralize exact equality and invalidation in shared storage for both
solvers. Preserve dense and sparse paths, epoch and field selection,
notification order, diagnostic order and generated IR. Avoid persistent
identities or copying cache state across graph clones. Compare against
dense on collisions, mutations, mostly unique and small inputs, and
pinned Codebender. Reject stale results, inconsistent savings, excessive
memory, or regression in applicable checks. Retain rationale comments,
update architecture and roadmap. Record matrices here, using the same
geometry and correctness checks. Run build, Praetor, quick, complementary
conformance and full gates. Logs in ~/.cache/briev-prod-2134.

## Base runtime matrix

| Benchmark | Briev user | C user | Ratio | Winner | Correct |
|---|---:|---:|---:|---|---|
| ring_buffer | 0.081726s | 0.082568s | 0.9898x | Briev | MATCH |
| float_math | 0.063274s | 0.097324s | 0.6501x | Briev | MATCH |
| float_math_nonzero | 0.185467s | 0.194685s | 0.9526x | Briev | MATCH |
| sparse_dispatch | 0.056592s | 0.056758s | 0.9970x | Briev | MATCH |
| print_loop | 0.033312s | 0.063012s | 0.5286x | Briev | MATCH |
| nbody_newton | 4.872377s | 7.339248s | 0.6638x | Briev | MATCH |
| nbody_newton_accel | 0.892601s | 0.120129s | 7.4303x | C | MATCH |
| nbody_sqrt | 2.421133s | 3.319184s | 0.7294x | Briev | MATCH |
| nbody_sqrt_idio | 1.886341s | 2.034177s | 0.9273x | Briev | MATCH |
| fasta | 0.228014s | 0.295412s | 0.7718x | Briev | MATCH |
| fannkuch_redux | 0.065016s | 0.065143s | 0.9980x | Briev | MATCH |
| mandelbrot | 0.751183s | 0.673175s | 1.1158x | C | MATCH |
| kalman_filter_runtime | 0.471785s | 0.489011s | 0.9647x | Briev | MATCH |
| knucleotide | 0.222075s | 0.215888s | 1.0286x | C | MATCH |
| cancel_math | 0.049785s | 0.066140s | 0.7527x | Briev | MATCH |
| bit_clear |  |  |  | correctness-only | MATCH |
| queue_drain | 0.092262s | 0.079635s | 1.1585x | C | MATCH |
| queue_drain_sym | 0.032505s | 0.053937s | 0.6026x | Briev | MATCH |
| queue_drain_idio | 0.214208s | - | N/A | native | PASS |
| stack_push_pop | 0.063319s | 0.066697s | 0.9493x | Briev | MATCH |
| interval_step | 0.067807s | 0.067762s | 1.0006x | C | MATCH |
| telemetry_stream | 0.152674s | 0.166955s | 0.9144x | Briev | MATCH |
| pid_control | 0.377179s | 0.363975s | 1.0362x | C | MATCH |
| matrix_pipeline | 0.308571s | 0.282849s | 1.0909x | C | MATCH |
| accumulator_flush | 0.093188s | 0.146245s | 0.6372x | Briev | MATCH |
| sweep_sparse | 0.194050s | 0.183340s | 1.0584x | C | MATCH |
| sweep_mid | 0.173871s | 0.179708s | 0.9675x | Briev | MATCH |
| sweep_dense | 0.372648s | 0.386262s | 0.9647x | Briev | MATCH |
| sweep_arr | 0.373482s | 0.389964s | 0.9577x | Briev | MATCH |
| series_converge |  |  |  | correctness-only | MATCH |
| global_lifetime | 0.065111s | 0.076623s | 0.8497x | Briev | MATCH |
| deep_recursion |  |  |  | correctness-only | MATCH |
| arena_churn | 0.039814s | 0.065605s | 0.6068x | Briev | MATCH |
| linked_list | 1.844704s | 1.836072s | 1.0047x | C | MATCH |
| hash_ops | 1.024972s | 0.880554s | 1.1640x | C | MATCH |
| hash_ops_idio | 0.793160s | 0.741263s | 1.0700x | C | MATCH |
| enemy_swarm | 0.121687s | 0.133704s | 0.9101x | Briev | MATCH |
| recommender | 0.017628s | 0.015144s | 1.1639x | C | MATCH |
| ws_frame | 0.072995s | 0.067934s | 1.0744x | C | MATCH |
| fsm_dispatch | 0.170613s | 0.184505s | 0.9247x | Briev | MATCH |
| arena_bump | 0.364313s | 0.171361s | 2.1259x | C | MATCH |
| spsc_ring | 0.209690s | 0.091406s | 2.2940x | C | MATCH |
| bridge_glue |  |  |  | bridge | PASS |
| bridge_multi |  |  |  | bridge | UNAVAILABLE |

The stock runtime harness reported bridge_multi unavailable because
its optional Node dependency koffi was missing. Install it privately
in the scratch parent of both archives and repeat the bridge row on
both sides. Preserve the original outcome above.

## 21:49 CET — Unique-set counterexample

The first production pool limited each cardinality bucket to eight
representatives. The 8,192-root synthetic test (100 full reads, 32
pages per set) still repeatedly searched full buckets. Dense took
105/153 ms against 238/195 ms for the cache on mostly unique inputs.
Repeated identical sets took 201/186 ms dense against 21/18 ms cached.
Stop the first release trial before timing. Test falling back to direct
accumulation for the remainder of a read when a full bucket or page
limit refuses admission before any actual reuse. Retry on the next read.

## 21:52 CET — Production design and controls

DeepSeek V4.1 Flash proposed the storage wrapper, bounded buckets,
reference-counted representatives, rollover handling and adversarial
tests. The integrated version shares the actual input selector and
page accumulator. It uses exact comparisons within cardinality buckets,
allows eight representatives per bucket and at most one retained page
per graph node across all buckets. Single-page inputs bypass interning.

Merely skipping further lookups still cost 163/150 ms against 109/131 ms
on mostly unique data. Restarting the ordinary dense path after a refusal
before any reuse cost 117/98 ms against 120/98 ms on the final standalone
run. The repeated-input case took 25/24 ms against 93/111 ms. Each
case used 8,192 roots and 100 reads per arm, dense / cached / cached /
dense, with exact comparisons against the original result. These are
synthetic observations on a shared host. They do not prove parity for
all distributions. Disabling aggregate invalidation in a separate
source copy failed the stale identity assertion (two facts versus four).
An AST differential fixture checks a late memory copy against ordered
sets and a HIR worklist fixture checks a late field addition.

The private koffi 3.6.0 install restored bridge_multi on the stock build.
Use the same install for the candidate. Both archives use the default
runtime harness (five samples, 120 s cap, default BOUND 50000000,
per-row overrides including BODYCOUNT 2048 and BOUND 50000 for the
accelerator row). Compare generated modules before and after opt -O3
and verify the optimized modules. Timing variation alone cannot establish
a generated-code improvement. The intended result is identical emission.

## 21:54 CET — Mixed-input correction

DeepSeek's final review identified an early duplicate followed by many
different inputs of the same size. This kept admission active after
saturation. A probe with differences in the last two pages took 420/443 ms
against 98/106 ms dense. Stop the preliminary timing run and retry the
original union on admission failure regardless of earlier duplicates.

The mixed case now took 94/95 ms against 116/86 ms dense. The unique
control took 91/88 ms against 107/94 ms and the repeated case took
22/21 ms against 95/91 ms. Retain the unconditional retry on refusal.
All 11 isolated storage and set tests passed. A deliberate removal of
aggregate invalidation again failed with two stale versus four current facts.

## Release qualification

Use pinned Codebender de20a8687bdf979c533e05f7238f3d354fc62aae,
the stock archive as working directory and BRIEV_HOME, and the same
absolute --stdlib-path pointing to its lib. Invoke check in fresh
processes. Run stock then candidate, reverse twice, then stock first.
Reverse root order for the final two pairs. The small control is one
beginprogram node with a true postcondition and endprogram 0. Use a
monotonic timer and child wait4 for CPU time and peak RSS. The separate
two-foreign-call test required two errors and identical ordered stderr.

| Input | Stock wall s | Candidate wall s | Stock CPU s | Candidate CPU s | Peak RSS KiB stock / candidate |
|---|---|---|---|---|---|
| client | 9.4677 / 9.5243 / 9.9081 / 9.7576 | 6.0326 / 5.915 / 6.1401 / 6.1457 | 9.4174 / 9.4862 / 9.8671 / 9.7148 | 6.0048 / 5.8883 / 6.1135 / 6.1171 | 394932 / 399452 |
| codebender | 17.3511 / 17.2945 / 17.9215 / 17.9441 | 10.1417 / 9.6915 / 10.0867 / 10.0757 | 17.2779 / 17.2246 / 17.8421 / 17.8633 | 10.0955 / 9.6526 / 10.0419 / 10.0293 | 507512 / 517836 |
| small | 0.0565 / 0.0588 / 0.0484 / 0.0468 | 0.058 / 0.0584 / 0.0591 / 0.0502 | 0.0559 / 0.0582 / 0.0477 / 0.0461 | 0.0572 / 0.0577 / 0.0585 / 0.0495 | 26380 / 26496 |

Every paired Codebender check improved. The client median went from
9.641 to 6.086 seconds and application from 17.636 to 10.081 seconds.
Peak RSS across the four runs rose by 4,520 and 10,324 KiB respectively.
The initial small check median rose from 52.45 to 58.2 ms. A follow-up
100 pairs alternating which compiler went first gave 51.8 and 52.6 ms
medians, with a median paired increase of 0.25 ms. The candidate was
slower in 53 pairs. Mean paired increase was 0.742 ms with a standard
error of 0.460 ms. This overlaps a concurrent benchmark build. The
initial 5.75 ms difference did not persist at that size. A small cost
on tiny programs remains possible.

## Trial runtime matrix

| Benchmark | Briev user | C user | Ratio | Winner | Correct |
|---|---:|---:|---:|---|---|
| ring_buffer | 0.078443s | 0.081256s | 0.9653x | Briev | MATCH |
| float_math | 0.058757s | 0.098358s | 0.5973x | Briev | MATCH |
| float_math_nonzero | 0.183023s | 0.199712s | 0.9164x | Briev | MATCH |
| sparse_dispatch | 0.062069s | 0.055329s | 1.1218x | C | MATCH |
| print_loop | 0.033981s | 0.064583s | 0.5261x | Briev | MATCH |
| nbody_newton | 4.952459s | 7.302739s | 0.6781x | Briev | MATCH |
| nbody_newton_accel | 0.822181s | 0.118210s | 6.9552x | C | MATCH |
| nbody_sqrt | 2.421137s | 3.309664s | 0.7315x | Briev | MATCH |
| nbody_sqrt_idio | 1.785829s | 1.955612s | 0.9131x | Briev | MATCH |
| fasta | 0.229699s | 0.288079s | 0.7973x | Briev | MATCH |
| fannkuch_redux | 0.062464s | 0.060706s | 1.0289x | C | MATCH |
| mandelbrot | 0.682252s | 0.625582s | 1.0905x | C | MATCH |
| kalman_filter_runtime | 0.451822s | 0.456280s | 0.9902x | Briev | MATCH |
| knucleotide | 0.203625s | 0.200649s | 1.0148x | C | MATCH |
| cancel_math | 0.049468s | 0.063294s | 0.7815x | Briev | MATCH |
| bit_clear |  |  |  | correctness-only | MATCH |
| queue_drain | 0.097395s | 0.081113s | 1.2007x | C | MATCH |
| queue_drain_sym | 0.032994s | 0.057492s | 0.5738x | Briev | MATCH |
| queue_drain_idio | 0.209888s | - | N/A | native | PASS |
| stack_push_pop | 0.069616s | 0.064929s | 1.0721x | C | MATCH |
| interval_step | 0.067473s | 0.066191s | 1.0193x | C | MATCH |
| telemetry_stream | 0.164853s | 0.172183s | 0.9574x | Briev | MATCH |
| pid_control | 0.366469s | 0.347445s | 1.0547x | C | MATCH |
| matrix_pipeline | 0.300461s | 0.287695s | 1.0443x | C | MATCH |
| accumulator_flush | 0.093444s | 0.140695s | 0.6641x | Briev | MATCH |
| sweep_sparse | 0.189402s | 0.174037s | 1.0882x | C | MATCH |
| sweep_mid | 0.172074s | 0.174316s | 0.9871x | Briev | MATCH |
| sweep_dense | 0.376013s | 0.396794s | 0.9476x | Briev | MATCH |
| sweep_arr | 0.373396s | 0.390075s | 0.9572x | Briev | MATCH |
| series_converge |  |  |  | correctness-only | MATCH |
| global_lifetime | 0.069382s | 0.068722s | 1.0095x | C | MATCH |
| deep_recursion |  |  |  | correctness-only | MATCH |
| arena_churn | 0.040261s | 0.063374s | 0.6352x | Briev | MATCH |
| linked_list | 1.752450s | 1.698930s | 1.0315x | C | MATCH |
| hash_ops | 0.981404s | 0.887712s | 1.1055x | C | MATCH |
| hash_ops_idio | 0.714425s | 0.694505s | 1.0286x | C | MATCH |
| enemy_swarm | 0.110277s | 0.116978s | 0.9427x | Briev | MATCH |
| recommender | 0.017622s | 0.016569s | 1.0635x | C | MATCH |
| ws_frame | 0.069884s | 0.068548s | 1.0194x | C | MATCH |
| fsm_dispatch | 0.156039s | 0.163308s | 0.9554x | Briev | MATCH |
| arena_bump | 0.342215s | 0.164529s | 2.0799x | C | MATCH |
| spsc_ring | 0.183222s | 0.083651s | 2.1902x | C | MATCH |
| bridge_glue |  |  |  | bridge | PASS |
| bridge_multi |  |  |  | bridge | PASS |

Both matrices had 41 matching C rows and one native pass. Both bridges passed after the
optional dependency was provided. The 42 generated LLVM modules were
byte-identical between archives, both raw and after default O3 plus
verification. LLVM reported vectorization remarks in both arms. These
are separate whole-suite timing runs on a shared host. Do not interpret
ratio changes as a runtime improvement or regression in emitted code.
The release warning lists also matched. Final checks use cargo build,
Praetor on the four edited source directories, quick, the complementary
conformance sweep and full workspace tests. Kani remains opt-in.
