# Wide ownership read cost attribution

Created 2026-12-31T23:37:51+01:00 Europe/Amsterdam at 1cad93b9f.
Continues [checked projection batch](2026-12-31-225307-checked-projection-batch.md).

Separate selection, union, exact lookup and retry in the initializer
solver on both pinned Codebender roots. Count field metadata and live
speculative pages. Compare release probes with stock checks and repeat
small checks when idle. Instrument disposable source copies so diagnostic
overhead cannot ship. Reject a field cache change if few precise entries
are used or selection and lookup are not dominant. Prefer removing
redundant traversals to adding retained state if retries dominate.
Require equal facts, emitted IR and diagnostics before considering any
optimization. A production performance change requires a clean runtime
matrix before and after plus quick, conformance, build, Praetor and full.
For experiments alone preserve source comments and architecture, update
the roadmap with measured priorities and verify diff, local links and
recorded results. Logs under ~/.cache/briev-wide-2337.

## 23:45 CET — Discriminating trial

Six DeepSeek V4.1 Flash briefs proposed measuring saturation, field
retention, exactness controls, richer buckets, lazy cached reads and
attaching IDs to storage. The ninth colliding input still compares
eight values before admission fails (36 total comparisons, correcting
the proposed 28). Neither a reused partial result nor probabilistic
identity is acceptable. The observed 123/474 refusals were all bucket
limits, zero page refusals. Time inside retry was 80–86 / 883–888 ms.
A completed partial result had at most 74 / 95 pages before retry.
Extra speculative storage alone cannot explain the RSS difference.

Offsets 17 and 541 produced identical event counts on the previous
pinned inputs. Of 22,721,375 / 31,756,374 selections, 6,326,572 /
8,591,677 were precise fields, with 5,204,407 / 7,140,721 cached hits.
Peak cached names numbered 64,683 / 84,071 with 361,395 / 469,963
bytes in keys alone. Only 893,146 / 1,132,876 inputs reached initial
union (1,477,230 / 2,081,176 pages). One in 1024 timed iterator steps
shows ~292–333 ns for precise identity lookup vs 72–82 ns for raw.
Selection often pays the field search on the preceding raw step.
Timer overhead precludes summing samples. Stock application wall
18.73 then 11.82 seconds varied with host contention. No timings
from this instrumented run establish a speedup.

Trial one stable ordinal per root-local field at insertion. Name
resolution stays in the source field map. Avoid cloned names or a
second ordered map for identities. Unlike attaching mutable IDs to
facts, ordinals are independent of solver state and survive clones.
Measure sparse high ordinals before accepting a dense ID vector.
The map never deletes entries. Test out-of-order insertion, empty
and Unicode names, invalidation and clone/clear. Reject if either
root lacks repeatable savings or memory regressions offset them.

## Base runtime matrix

| Benchmark | Briev user | C user | Ratio | Winner | Correct |
|---|---:|---:|---:|---|---|
| ring_buffer | 0.071907s | 0.083249s | 0.8637x | Briev | MATCH |
| float_math | 0.057654s | 0.093672s | 0.6154x | Briev | MATCH |
| float_math_nonzero | 0.177377s | 0.189863s | 0.9342x | Briev | MATCH |
| sparse_dispatch | 0.057545s | 0.055621s | 1.0345x | C | MATCH |
| print_loop | 0.029210s | 0.055185s | 0.5293x | Briev | MATCH |
| nbody_newton | 5.515149s | 7.862250s | 0.7014x | Briev | MATCH |
| nbody_newton_accel | 1.126978s | 0.120318s | 9.3666x | C | MATCH |
| nbody_sqrt | 2.582375s | 3.622189s | 0.7129x | Briev | MATCH |
| nbody_sqrt_idio | 2.022411s | 2.247689s | 0.8997x | Briev | MATCH |
| fasta | 0.231169s | 0.323026s | 0.7156x | Briev | MATCH |
| fannkuch_redux | 0.059684s | 0.061882s | 0.9644x | Briev | MATCH |
| mandelbrot | 0.759933s | 0.659132s | 1.1529x | C | MATCH |
| kalman_filter_runtime | 0.467350s | 0.516122s | 0.9055x | Briev | MATCH |
| knucleotide | 0.212606s | 0.205156s | 1.0363x | C | MATCH |
| cancel_math | 0.050176s | 0.062690s | 0.8003x | Briev | MATCH |
| bit_clear |  |  |  | correctness-only | MATCH |
| queue_drain | 0.099156s | 0.082260s | 1.2053x | C | MATCH |
| queue_drain_sym | 0.032356s | 0.054018s | 0.5989x | Briev | MATCH |
| queue_drain_idio | 0.203335s | - | N/A | native | PASS |
| stack_push_pop | 0.069643s | 0.064075s | 1.0868x | C | MATCH |
| interval_step | 0.063911s | 0.066753s | 0.9574x | Briev | MATCH |
| telemetry_stream | 0.160438s | 0.169405s | 0.9470x | Briev | MATCH |
| pid_control | 0.360551s | 0.348515s | 1.0345x | C | MATCH |
| matrix_pipeline | 0.302392s | 0.287980s | 1.0500x | C | MATCH |
| accumulator_flush | 0.106532s | 0.163272s | 0.6524x | Briev | MATCH |
| sweep_sparse | 0.199832s | 0.184611s | 1.0824x | C | MATCH |
| sweep_mid | 0.177402s | 0.176123s | 1.0072x | C | MATCH |
| sweep_dense | 0.367605s | 0.390306s | 0.9418x | Briev | MATCH |
| sweep_arr | 0.379326s | 0.388772s | 0.9757x | Briev | MATCH |
| series_converge |  |  |  | correctness-only | MATCH |
| global_lifetime | 0.066560s | 0.076275s | 0.8726x | Briev | MATCH |
| deep_recursion |  |  |  | correctness-only | MATCH |
| arena_churn | 0.039910s | 0.067804s | 0.5886x | Briev | MATCH |
| linked_list | 1.856851s | 1.861276s | 0.9976x | Briev | MATCH |
| hash_ops | 0.863368s | 0.765320s | 1.1281x | C | MATCH |
| hash_ops_idio | 0.747533s | 0.713124s | 1.0482x | C | MATCH |
| enemy_swarm | 0.099946s | 0.110200s | 0.9069x | Briev | MATCH |
| recommender | 0.015390s | 0.014915s | 1.0318x | C | MATCH |
| ws_frame | 0.066420s | 0.066956s | 0.9920x | Briev | MATCH |
| fsm_dispatch | 0.160238s | 0.166378s | 0.9630x | Briev | MATCH |
| arena_bump | 0.350062s | 0.171422s | 2.0420x | C | MATCH |
| spsc_ring | 0.191167s | 0.087750s | 2.1785x | C | MATCH |
| bridge_glue |  |  |  | bridge | PASS |
| bridge_multi |  |  |  | bridge | UNAVAILABLE |

## 2027-01-01 00:01 CET — Sparse disproof and alternative

512 roots with 512 fields each and two equal pages per field, reading
only the last inserted field, raised peak RSS from 61,288 to 69,016 KiB
for insertion ordinals. Reading every field changed 84,036 to 69,048.
The sparse case and inconsistent full-root speed reject this approach.
Two more DeepSeek Flash reviews proposed transposed caches and lazy
lookup. Transposed dense columns risk allocating by roots times names.
Instead keep existing slot storage and use the exact seen mark before
fetching the source value. This skips only duplicates already emitted in
this read. Retain debug equality, original selection and full fallback.

## Trial runtime matrix

| Benchmark | Briev user | C user | Ratio | Winner | Correct |
|---|---:|---:|---:|---|---|
| ring_buffer | 0.074671s | 0.079526s | 0.9389x | Briev | MATCH |
| float_math | 0.057128s | 0.094174s | 0.6066x | Briev | MATCH |
| float_math_nonzero | 0.182792s | 0.194301s | 0.9407x | Briev | MATCH |
| sparse_dispatch | 0.058884s | 0.058348s | 1.0091x | C | MATCH |
| print_loop | 0.033035s | 0.061268s | 0.5391x | Briev | MATCH |
| nbody_newton | 4.904639s | 7.349209s | 0.6673x | Briev | MATCH |
| nbody_newton_accel | 0.889024s | 0.117688s | 7.5540x | C | MATCH |
| nbody_sqrt | 2.461289s | 3.322485s | 0.7407x | Briev | MATCH |
| nbody_sqrt_idio | 1.883699s | 2.059009s | 0.9148x | Briev | MATCH |
| fasta | 0.249815s | 0.335508s | 0.7445x | Briev | MATCH |
| fannkuch_redux | 0.068820s | 0.066442s | 1.0357x | C | MATCH |
| mandelbrot | 0.731553s | 0.653071s | 1.1201x | C | MATCH |
| kalman_filter_runtime | 0.484924s | 0.502195s | 0.9656x | Briev | MATCH |
| knucleotide | 0.217406s | 0.216428s | 1.0045x | C | MATCH |
| cancel_math | 0.047129s | 0.063853s | 0.7380x | Briev | MATCH |
| bit_clear |  |  |  | correctness-only | MATCH |
| queue_drain | 0.087731s | 0.081300s | 1.0790x | C | MATCH |
| queue_drain_sym | 0.034295s | 0.054689s | 0.6270x | Briev | MATCH |
| queue_drain_idio | 0.213727s | - | N/A | native | PASS |
| stack_push_pop | 0.069531s | 0.061278s | 1.1346x | C | MATCH |
| interval_step | 0.065415s | 0.066721s | 0.9804x | Briev | MATCH |
| telemetry_stream | 0.165987s | 0.173005s | 0.9594x | Briev | MATCH |
| pid_control | 0.367818s | 0.358800s | 1.0251x | C | MATCH |
| matrix_pipeline | 0.304337s | 0.277322s | 1.0974x | C | MATCH |
| accumulator_flush | 0.089096s | 0.159239s | 0.5595x | Briev | MATCH |
| sweep_sparse | 0.192247s | 0.167422s | 1.1482x | C | MATCH |
| sweep_mid | 0.166447s | 0.170680s | 0.9751x | Briev | MATCH |
| sweep_dense | 0.366912s | 0.405414s | 0.9050x | Briev | MATCH |
| sweep_arr | 0.385360s | 0.383193s | 1.0056x | C | MATCH |
| series_converge |  |  |  | correctness-only | MATCH |
| global_lifetime | 0.066280s | 0.074356s | 0.8913x | Briev | MATCH |
| deep_recursion |  |  |  | correctness-only | MATCH |
| arena_churn | 0.038225s | 0.059950s | 0.6376x | Briev | MATCH |
| linked_list | 2.300010s | 2.187997s | 1.0511x | C | MATCH |
| hash_ops | 1.139295s | 1.036662s | 1.0990x | C | MATCH |
| hash_ops_idio | 0.869355s | 0.872607s | 0.9962x | Briev | MATCH |
| enemy_swarm | 0.099906s | 0.118746s | 0.8413x | Briev | MATCH |
| recommender | 0.015102s | 0.015350s | 0.9838x | Briev | MATCH |
| ws_frame | 0.061463s | 0.063864s | 0.9624x | Briev | MATCH |
| fsm_dispatch | 0.155688s | 0.166824s | 0.9332x | Briev | MATCH |
| arena_bump | 0.360732s | 0.162009s | 2.2266x | C | MATCH |
| spsc_ring | 0.190681s | 0.093710s | 2.0347x | C | MATCH |
| bridge_glue |  |  |  | bridge | PASS |
| bridge_multi |  |  |  | bridge | UNAVAILABLE |

## 2027-01-01 00:13 CET — Missing-field disproof

On 4096 roots with the same two-page payload under 24 names, compare
250 full reads against uncached contents. Lazy selected fields took
39–70 ms vs 146–166 ms stock, but an absent field took 150–191 ms vs
108–116 ms. Each missing key can now pay for two trees. Reject this
form. Test a read-local field column with direct root lookup and no new
retained identities. A cold read must never scan an entire unrelated
field inventory. Keep exact invalidation and sparse replay.

## Lazy runtime matrix

| Benchmark | Briev user | C user | Ratio | Winner | Correct |
|---|---:|---:|---:|---|---|
| ring_buffer | 0.070139s | 0.085313s | 0.8221x | Briev | MATCH |
| float_math | 0.051490s | 0.088437s | 0.5822x | Briev | MATCH |
| float_math_nonzero | 0.169175s | 0.187332s | 0.9030x | Briev | MATCH |
| sparse_dispatch | 0.068053s | 0.052722s | 1.2907x | C | MATCH |
| print_loop | 0.032458s | 0.060780s | 0.5340x | Briev | MATCH |
| nbody_newton | 5.276980s | 7.598703s | 0.6944x | Briev | MATCH |
| nbody_newton_accel | 0.969039s | 0.144350s | 6.7130x | C | MATCH |
| nbody_sqrt | 2.575061s | 3.526132s | 0.7302x | Briev | MATCH |
| nbody_sqrt_idio | 2.163632s | 2.383124s | 0.9078x | Briev | MATCH |
| fasta | 0.233233s | 0.304194s | 0.7667x | Briev | MATCH |
| fannkuch_redux | 0.066006s | 0.062276s | 1.0598x | C | MATCH |
| mandelbrot | 0.780719s | 0.726978s | 1.0739x | C | MATCH |
| kalman_filter_runtime | 0.484610s | 0.515095s | 0.9408x | Briev | MATCH |
| knucleotide | 0.219952s | 0.223227s | 0.9853x | Briev | MATCH |
| cancel_math | 0.052897s | 0.063557s | 0.8322x | Briev | MATCH |
| bit_clear |  |  |  | correctness-only | MATCH |
| queue_drain | 0.095510s | 0.078207s | 1.2212x | C | MATCH |
| queue_drain_sym | 0.031188s | 0.052485s | 0.5942x | Briev | MATCH |
| queue_drain_idio | 0.219764s | - | N/A | native | PASS |
| stack_push_pop | 0.073905s | 0.063982s | 1.1550x | C | MATCH |
| interval_step | 0.067102s | 0.064947s | 1.0331x | C | MATCH |
| telemetry_stream | 0.157254s | 0.171366s | 0.9176x | Briev | MATCH |
| pid_control | 0.364941s | 0.352275s | 1.0359x | C | MATCH |
| matrix_pipeline | 0.301744s | 0.286888s | 1.0517x | C | MATCH |
| accumulator_flush | 0.114162s | 0.200306s | 0.5699x | Briev | MATCH |
| sweep_sparse | 0.189340s | 0.177235s | 1.0682x | C | MATCH |
| sweep_mid | 0.187173s | 0.209101s | 0.8951x | Briev | MATCH |
| sweep_dense | 0.365861s | 0.390846s | 0.9360x | Briev | MATCH |
| sweep_arr | 0.376390s | 0.385465s | 0.9764x | Briev | MATCH |
| series_converge |  |  |  | correctness-only | MATCH |
| global_lifetime | 0.072793s | 0.090160s | 0.8073x | Briev | MATCH |
| deep_recursion |  |  |  | correctness-only | MATCH |
| arena_churn | 0.043536s | 0.070005s | 0.6218x | Briev | MATCH |
| linked_list | 2.281061s | 2.159273s | 1.0564x | C | MATCH |
| hash_ops | 0.988146s | 0.902968s | 1.0943x | C | MATCH |
| hash_ops_idio | 0.815487s | 0.792107s | 1.0295x | C | MATCH |
| enemy_swarm | 0.119771s | 0.137674s | 0.8699x | Briev | MATCH |
| recommender | 0.016499s | 0.015758s | 1.0470x | C | MATCH |
| ws_frame | 0.071506s | 0.070770s | 1.0103x | C | MATCH |
| fsm_dispatch | 0.186239s | 0.191305s | 0.9735x | Briev | MATCH |
| arena_bump | 0.400249s | 0.182563s | 2.1923x | C | MATCH |
| spsc_ring | 0.240304s | 0.093877s | 2.5597x | C | MATCH |
| bridge_glue |  |  |  | bridge | PASS |
| bridge_multi |  |  |  | bridge | UNAVAILABLE |

## 2027-01-01 00:30 CET — Sparse field columns

The ninth Flash review's source-first lookup restores the baseline
double search. Instead combine the earlier field-column proposal with
lazy duplicate suppression. Keep raw and aggregate IDs indexed by root.
For named IDs, resolve one column per wide read, then use a sparse hash
map indexed by root. Insert a column only when a representative was
admitted. Missing and single-page facts create no entries. A successful
write removes its exact pair and the aggregate, releases their references
and drops empty columns. The maps are never iterated to construct output.
A hit checks equality in debug and fetches the source only on first
contribution. Epoch filtering, serial rollover, capacity refusal and
sparse fallback still operate on the full selection. No new language
constraint, runtime check or persistent graph state.

The final 4096-root control (base, column, column, base) measured
119.5 / 108.7 / 103.1 / 138.6 ms for missing names, 168.2 / 51.1 /
61.3 / 144.8 for field 18 and 109.2 / 64.0 / 76.9 / 108.2 for field
1. The 512-root high-ordinal control used 61,272 vs 60,888 KiB sparse
and 84,120 vs 69,912 KiB dense. All readings checked exact sets.
The sparse-memory control keeps identical two-page contents under
every name. It does not bound allocator overhead for unique names.

Four unpinned interleaved check pairs for insertion ordinals reduced
median client wall by 5.6% and application by 0.9%, with one 26% loss.
Lazy reads alone gained 4.8% and 8.1% there and 13.0% and 11.6% in
six pinned repeats, but failed the missing-field control. The final
candidate used six pairs on CPU 6, alternating arm and root order,
fresh processes, the stock resources and identical absolute library
path. Inputs are client.bv and codebender.bv at Codebender commit
de20a8687bdf979c533e05f7238f3d354fc62aae. Each check required OK,
success and empty stderr. Wall time is monotonic, CPU and peak RSS
use wait4. Background activity varied. Compare within each pair.

| Input | Stock median wall s | Column median wall s | Stock / column median CPU s | Stock / column median peak KiB | Wall reductions by pair |
|---|---:|---:|---|---|---|
| Client | 6.6477 | 4.8400 | 6.6075 / 4.8110 | 398486 / 395494 | 25.5%, 22.1%, 29.9%, 29.8%, 28.9%, 30.6% |
| Application | 11.1445 | 8.4516 | 11.0820 / 8.4027 | 517060 / 509732 | 24.4%, 23.4%, 25.4%, 23.5%, 26.3%, 21.0% |

A deliberately wrong field invalidation in the disposable optimized
test build lost node 511. The first disproof mutated the first visited
root and still passed because its new value contributed before reuse.
Mutating the second root makes stale suppression observable. The fixed
selection passed 14 isolated tests including that control. A sparse
out-of-graph page forces replay after partial progress. The missing
field and cleanup test checks positive admissions before requiring zero
retained columns. Verification logs include col.log and sizecol.log.

The four tables here correspond to identical harness settings for
stock, insertion ordinals, lazy reads, and finally sparse columns.
Run cargo build --release then bash benchmarks/build_and_bench.sh --runtime
in each isolated archive. Use the same smoke and effective bounds
and default repetitions. Record variability without attributing runtime
changes to this analysis. Check LLVM with opt -passes='default<O3>,verify'
and compare both raw and optimized modules byte for byte. Run cargo build,
Praetor on the touched directories, quick, complementary conformance
and full gates, plus offline links, against the frozen change.

## Column runtime matrix

| Benchmark | Briev user | C user | Ratio | Winner | Correct |
|---|---:|---:|---:|---|---|
| ring_buffer | 0.076587s | 0.082985s | 0.9229x | Briev | MATCH |
| float_math | 0.059339s | 0.096606s | 0.6142x | Briev | MATCH |
| float_math_nonzero | 0.171177s | 0.195394s | 0.8760x | Briev | MATCH |
| sparse_dispatch | 0.062961s | 0.056800s | 1.1084x | C | MATCH |
| print_loop | 0.033873s | 0.061936s | 0.5469x | Briev | MATCH |
| nbody_newton | 4.881201s | 7.284827s | 0.6700x | Briev | MATCH |
| nbody_newton_accel | 0.877202s | 0.119190s | 7.3596x | C | MATCH |
| nbody_sqrt | 2.425750s | 3.463673s | 0.7003x | Briev | MATCH |
| nbody_sqrt_idio | 1.855504s | 1.953511s | 0.9498x | Briev | MATCH |
| fasta | 0.239016s | 0.296863s | 0.8051x | Briev | MATCH |
| fannkuch_redux | 0.065649s | 0.062225s | 1.0550x | C | MATCH |
| mandelbrot | 0.739003s | 0.673754s | 1.0968x | C | MATCH |
| kalman_filter_runtime | 0.477692s | 0.509613s | 0.9373x | Briev | MATCH |
| knucleotide | 0.221735s | 0.217366s | 1.0201x | C | MATCH |
| cancel_math | 0.050745s | 0.066221s | 0.7662x | Briev | MATCH |
| bit_clear |  |  |  | correctness-only | MATCH |
| queue_drain | 0.104621s | 0.081052s | 1.2907x | C | MATCH |
| queue_drain_sym | 0.034294s | 0.056596s | 0.6059x | Briev | MATCH |
| queue_drain_idio | 0.209222s | - | N/A | native | PASS |
| stack_push_pop | 0.069019s | 0.063844s | 1.0810x | C | MATCH |
| interval_step | 0.067324s | 0.067993s | 0.9901x | Briev | MATCH |
| telemetry_stream | 0.165081s | 0.178537s | 0.9246x | Briev | MATCH |
| pid_control | 0.374557s | 0.369330s | 1.0141x | C | MATCH |
| matrix_pipeline | 0.307517s | 0.288109s | 1.0673x | C | MATCH |
| accumulator_flush | 0.095326s | 0.150777s | 0.6322x | Briev | MATCH |
| sweep_sparse | 0.194763s | 0.183439s | 1.0617x | C | MATCH |
| sweep_mid | 0.178756s | 0.177392s | 1.0076x | C | MATCH |
| sweep_dense | 0.374890s | 0.391693s | 0.9571x | Briev | MATCH |
| sweep_arr | 0.374442s | 0.389845s | 0.9604x | Briev | MATCH |
| series_converge |  |  |  | correctness-only | MATCH |
| global_lifetime | 0.069583s | 0.079838s | 0.8715x | Briev | MATCH |
| deep_recursion |  |  |  | correctness-only | MATCH |
| arena_churn | 0.039912s | 0.067787s | 0.5887x | Briev | MATCH |
| linked_list | 1.849378s | 1.789944s | 1.0332x | C | MATCH |
| hash_ops | 1.006543s | 0.933169s | 1.0786x | C | MATCH |
| hash_ops_idio | 0.783900s | 0.745040s | 1.0521x | C | MATCH |
| enemy_swarm | 0.118114s | 0.127576s | 0.9258x | Briev | MATCH |
| recommender | 0.015743s | 0.016860s | 0.9337x | Briev | MATCH |
| ws_frame | 0.072286s | 0.070574s | 1.0242x | C | MATCH |
| fsm_dispatch | 0.164853s | 0.194246s | 0.8486x | Briev | MATCH |
| arena_bump | 0.362312s | 0.170551s | 2.1243x | C | MATCH |
| spsc_ring | 0.196930s | 0.091027s | 2.1634x | C | MATCH |
| bridge_glue |  |  |  | bridge | PASS |
| bridge_multi |  |  |  | bridge | UNAVAILABLE |

## 2027-01-01 00:38 CET — Qualification decision

All three candidates preserved 42 of 42 raw and optimized modules.
Each matrix reports 41 matches and two passes. The optional multi-host
bridge lacked Node koffi in every archive. The two retaining foreign
calls produced the same ordered diagnostics with stock and columns.
No runtime improvement is claimed.

The one-node beginprogram control exits with zero. After four warmups,
100 alternating pairs on CPU 3 went from 48.4 to 49.0 ms median wall,
paired median +0.4 ms (quartiles −0.2 and +1.0), RSS +54 KiB paired.
Another 100 pairs on CPU 4 went from 45.15 to 45.50 ms, paired median
+0.3 ms (quartiles −0.4 and +1.175), RSS +50 KiB. Sibling activity was
two ticks each. The observed cost recurred. The runs used fresh
processes on a shared machine and do not isolate startup. Accept this
measured tradeoff for the two large reductions and lower large-input
RSS. Next isolate fixed startup and narrow solver costs with an
in-process control. Do not expand caching on the strength of these
results. Preserve the checked HIR proof work as a separate priority.
