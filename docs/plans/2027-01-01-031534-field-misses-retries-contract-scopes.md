# Field misses, retries and contract scopes

Created 2027-01-01T03:15:34+01:00 Europe/Amsterdam on 59e42e8cd.
Follow [contract occurrences and cost](2027-01-01-015904-contract-occurrences-and-cost.md).
Preserve the newly proposed BIRD boundary.

Count missing-field reuse between root writes, distinguish repeated
saturation by exact set and test stronger bucket keys on both Codebender
roots. Reject speculative cache growth if misses are mostly unique or
equal-size sets also share proposed keys. Use isolated probes only.
No production performance changes without a separate matrix and A/B.

Probe source-level contract blocks and pattern bindings before extending
checked scalar proofs. Prefer checked lexical substitution for provably
pure expressions over trusting names. Refuse mutations or unsupported
scopes. Preserve rationale and update architecture, bugs and roadmap.
Test positive, shadowed, changed and false claims, compare report JSON,
run build, Praetor delta, links, quick, complementary conformance and full.
Keep logs under ~/.cache/briev-epochs-0315.

## 03:25 CET · Scope results

The concurrent BIRD syntax update 846e5933a changed documentation only.
Keep that roadmap entry intact. DeepSeek V4.1 Flash supplied six briefs on
scope checks, syntax, absence and bucket counters and independent reviews.
The code integrates narrower checks than the proposed generic pattern
rewrite. The word prover cannot interpret a residual match. Remove a
single irrefutable scope only after checking the field and the aliases.
The interpreter returns the last expression of a block. Statement::Tail
raises a return signal, so explicitly refuse it. A review hypothesis
about transitive receiver IDs was unsupported by the actual identifier
use recorder. No expansion of getter entry implication.

Six source probes compiled before the change. The new CLI regression
failed with block_read unknown. Four honest cases now prove independently
(block, local, binding and wildcard). The false nested inequality now
fails the build. Parameter shadowing remains unknown. Corrupting the
binding witness suppresses admission. The mixed fixture still rejected
both violations with identical JSON to the previous run. Focused library
92 passed and CLI 14 passed. Final checks use cargo build, Praetor delta,
quick, nextest conformance_sweep, full workspace, links and frozen hashes.

## 03:29 CET · Probe and experimental extension

Both repeated checks returned OK with identical counters on the previous
SHA-256-pinned client and application inputs. Of 6,749,099 / 9,404,004
absent field probes, 4,119,403 / 5,829,154 repeated the prior miss with the
same root modification stamp. Only 285,258 / 330,101 saw an empty field
map. There were 244,847 / 327,965 first missing pairs and 70,495 / 91,065
later uncached present observations, including 875 / 947 at an unchanged
stamp. Empty insertion can materialize a map entry without changing its
facts. Cache an empty contribution only until a growing field write,
never use a stamp as proof of map absence. Counts exclude retry scans.

All 123 / 474 refusals involved full eight-entry buckets, zero page
pressure. Only 20 / 29 distinct refused sets occurred. Keeping cardinality
and adding page count would still group eight existing competitors at
42 / 363 events, adding the first member as well at 1 / 50, using both
edge pages and count at 1 / 1. These are frozen observations. New
admissions change later bucket occupancy.

In the disposable archive compare four modes in one release executable.
Measure the current algorithm, explicit empty contribution invalidation,
a richer routing key, and both together. Require exact reference unions
on every wide read in separate validation runs before timing. A routing
key never substitutes for equality. Reject changes with inconsistent
benefits or excess memory. No production solver change in this batch.

## 03:41 CET · Four-mode decision

Disposable release archive, CPU 9, four balanced orderings per root,
fresh processes, standard library fixed, each check required OK. Compared
every wide result against contents_since in separate checks before timing.
Each mode checked 7,669 / 8,480 unions. Using cardinality, page count
and first member for routing reduced retries from 123 / 474 to 9 / 57.
The exact equality comparison and page bound remained in force.

| Root | Mode | Median wall s | Median CPU s | Median peak KiB |
|---|---|---:|---:|---:|
| Client | Control | 4.729 | 4.688 | 395530 |
| Client | Empty | 3.970 | 3.939 | 400062 |
| Client | Routing | 4.630 | 4.598 | 395902 |
| Client | Both | 3.948 | 3.915 | 399546 |
| Application | Control | 7.903 | 7.849 | 509732 |
| Application | Empty | 6.644 | 6.605 | 515490 |
| Application | Routing | 7.173 | 7.136 | 510232 |
| Application | Both | 6.290 | 6.251 | 515812 |

Combined CPU fell on every pair. The unbounded miss table is unsuitable
for production. Extend the plan with a clean runtime matrix at 846e5933a
and a bounded implementation trial. Only cache negative results in
columns backed by a live positive admission. Cap space relative to
the graph and drop columns when their final positive identity leaves.
Keep raw writes independent. Reject if bounded savings disappear.
Compare actual raw and optimized IR, both roots, reference reads and
all matrices before accepting. Keep new rationale with ownership storage.

## Base runtime matrix

| Benchmark | Briev user | C user | Ratio | Winner | Correct |
|---|---:|---:|---:|---|---|
| ring_buffer | 0.079165s | 0.082711s | 0.9571x | Briev | MATCH |
| float_math | 0.059234s | 0.095241s | 0.6219x | Briev | MATCH |
| float_math_nonzero | 0.173439s | 0.191563s | 0.9053x | Briev | MATCH |
| sparse_dispatch | 0.069346s | 0.054367s | 1.2755x | C | MATCH |
| print_loop | 0.034057s | 0.060889s | 0.5593x | Briev | MATCH |
| nbody_newton | 4.861149s | 7.283179s | 0.6674x | Briev | MATCH |
| nbody_newton_accel | 0.824807s | 0.120563s | 6.8412x | C | MATCH |
| nbody_sqrt | 2.481372s | 3.300569s | 0.7518x | Briev | MATCH |
| nbody_sqrt_idio | 1.862419s | 1.968343s | 0.9461x | Briev | MATCH |
| fasta | 0.235802s | 0.281420s | 0.8378x | Briev | MATCH |
| fannkuch_redux | 0.059960s | 0.059453s | 1.0085x | C | MATCH |
| mandelbrot | 0.698388s | 0.634853s | 1.1000x | C | MATCH |
| kalman_filter_runtime | 0.458314s | 0.486069s | 0.9428x | Briev | MATCH |
| knucleotide | 0.202438s | 0.200161s | 1.0113x | C | MATCH |
| cancel_math | 0.048242s | 0.061070s | 0.7899x | Briev | MATCH |
| bit_clear |  |  |  | correctness-only | MATCH |
| queue_drain | 0.100013s | 0.078450s | 1.2748x | C | MATCH |
| queue_drain_sym | 0.034299s | 0.054998s | 0.6236x | Briev | MATCH |
| queue_drain_idio | 0.200237s | - | N/A | native | PASS |
| stack_push_pop | 0.071328s | 0.064986s | 1.0975x | C | MATCH |
| interval_step | 0.063885s | 0.065442s | 0.9762x | Briev | MATCH |
| telemetry_stream | 0.148232s | 0.159354s | 0.9302x | Briev | MATCH |
| pid_control | 0.353176s | 0.337426s | 1.0466x | C | MATCH |
| matrix_pipeline | 0.305345s | 0.288360s | 1.0589x | C | MATCH |
| accumulator_flush | 0.093098s | 0.139467s | 0.6675x | Briev | MATCH |
| sweep_sparse | 0.185809s | 0.167463s | 1.1095x | C | MATCH |
| sweep_mid | 0.167281s | 0.176004s | 0.9504x | Briev | MATCH |
| sweep_dense | 0.368784s | 0.386012s | 0.9553x | Briev | MATCH |
| sweep_arr | 0.372676s | 0.383707s | 0.9712x | Briev | MATCH |
| series_converge |  |  |  | correctness-only | MATCH |
| global_lifetime | 0.063703s | 0.072444s | 0.8793x | Briev | MATCH |
| deep_recursion |  |  |  | correctness-only | MATCH |
| arena_churn | 0.038577s | 0.065694s | 0.5872x | Briev | MATCH |
| linked_list | 1.791225s | 1.768682s | 1.0127x | C | MATCH |
| hash_ops | 0.988064s | 0.894918s | 1.1040x | C | MATCH |
| hash_ops_idio | 0.753231s | 0.712989s | 1.0564x | C | MATCH |
| enemy_swarm | 0.103784s | 0.115356s | 0.8996x | Briev | MATCH |
| recommender | 0.017773s | 0.017200s | 1.0333x | C | MATCH |
| ws_frame | 0.066950s | 0.065070s | 1.0288x | C | MATCH |
| fsm_dispatch | 0.167632s | 0.171587s | 0.9769x | Briev | MATCH |
| arena_bump | 0.333564s | 0.167816s | 1.9876x | C | MATCH |
| spsc_ring | 0.177717s | 0.085278s | 2.0839x | C | MATCH |
| bridge_glue |  |  |  | bridge | PASS |
| bridge_multi |  |  |  | bridge | UNAVAILABLE |

## 04:07 CET · Bounded candidate

Two additional Flash briefs covered bounded admission and collision tests.
The limit is one empty contribution per graph node in aggregate. A
field needs an admitted shared identity before misses can occupy its
column. No new column for all-missing fields. Full bucket and page
pressure still use reference retry. The baseline failed the distinct
first-member test at !cache.bypass. Keep the original data and introduce
a true eight-way collision control with a common first member. Check
growth through empty insertion, raw writes, invalidation and release.

Six fresh pairs per root on CPU 2 using one stdlib, alternating root
order and balancing compiler order. Require OK and no stderr. Baseline
is a clean release build of 846e5933a. Candidate includes the scoped
proof change before extraction of the resolve_alias helper and the same
non-test ownership implementation. This is a compiler check measurement,
not a claim of faster generated programs.

| Root | Median wall s | Median CPU s | Median peak KiB | Pairs with lower CPU |
|---|---|---|---|---|
| Client | 4.806 → 4.694 | 4.783 → 4.671 | 395652 → 397526 | 5/6 |
| Application | 8.375 → 7.665 | 8.329 → 7.627 | 509538 → 511594 | 6/6 |

A transient test from another session appeared in an early focused
reclamation run. It is absent from the source now. Validate the frozen
index in an isolated archive to keep parallel sessions out of the final
evidence. The benchmark bridge requires optional Node koffi, unavailable
here. Do not infer backend changes from noisy wall timings.

## Bounded runtime matrix

| Benchmark | Briev user | C user | Ratio | Winner | Correct |
|---|---:|---:|---:|---|---|
| ring_buffer | 0.071948s | 0.080805s | 0.8903x | Briev | MATCH |
| float_math | 0.059599s | 0.098057s | 0.6078x | Briev | MATCH |
| float_math_nonzero | 0.166576s | 0.177141s | 0.9403x | Briev | MATCH |
| sparse_dispatch | 0.056158s | 0.056935s | 0.9863x | Briev | MATCH |
| print_loop | 0.033000s | 0.060155s | 0.5485x | Briev | MATCH |
| nbody_newton | 4.891599s | 7.408919s | 0.6602x | Briev | MATCH |
| nbody_newton_accel | 0.897320s | 0.135234s | 6.6352x | C | MATCH |
| nbody_sqrt | 2.440117s | 3.311212s | 0.7369x | Briev | MATCH |
| nbody_sqrt_idio | 1.900499s | 2.044011s | 0.9297x | Briev | MATCH |
| fasta | 0.246834s | 0.305411s | 0.8082x | Briev | MATCH |
| fannkuch_redux | 0.064424s | 0.055988s | 1.1506x | C | MATCH |
| mandelbrot | 0.735548s | 0.677035s | 1.0864x | C | MATCH |
| kalman_filter_runtime | 0.479171s | 0.500276s | 0.9578x | Briev | MATCH |
| knucleotide | 0.218627s | 0.221009s | 0.9892x | Briev | MATCH |
| cancel_math | 0.052228s | 0.068728s | 0.7599x | Briev | MATCH |
| bit_clear |  |  |  | correctness-only | MATCH |
| queue_drain | 0.098524s | 0.083128s | 1.1851x | C | MATCH |
| queue_drain_sym | 0.033911s | 0.056876s | 0.5962x | Briev | MATCH |
| queue_drain_idio | 0.214089s | - | N/A | native | PASS |
| stack_push_pop | 0.071403s | 0.068730s | 1.0388x | C | MATCH |
| interval_step | 0.066033s | 0.068195s | 0.9682x | Briev | MATCH |
| telemetry_stream | 0.161893s | 0.173697s | 0.9320x | Briev | MATCH |
| pid_control | 0.379797s | 0.370916s | 1.0239x | C | MATCH |
| matrix_pipeline | 0.304635s | 0.281488s | 1.0822x | C | MATCH |
| accumulator_flush | 0.096051s | 0.147769s | 0.6500x | Briev | MATCH |
| sweep_sparse | 0.190907s | 0.177980s | 1.0726x | C | MATCH |
| sweep_mid | 0.179350s | 0.175397s | 1.0225x | C | MATCH |
| sweep_dense | 0.376215s | 0.387120s | 0.9718x | Briev | MATCH |
| sweep_arr | 0.374785s | 0.390218s | 0.9604x | Briev | MATCH |
| series_converge |  |  |  | correctness-only | MATCH |
| global_lifetime | 0.068132s | 0.070257s | 0.9697x | Briev | MATCH |
| deep_recursion |  |  |  | correctness-only | MATCH |
| arena_churn | 0.039346s | 0.064264s | 0.6122x | Briev | MATCH |
| linked_list | 1.881609s | 1.854277s | 1.0147x | C | MATCH |
| hash_ops | 1.015849s | 0.933812s | 1.0878x | C | MATCH |
| hash_ops_idio | 0.793287s | 0.740982s | 1.0705x | C | MATCH |
| enemy_swarm | 0.108888s | 0.129357s | 0.8417x | Briev | MATCH |
| recommender | 0.017441s | 0.015071s | 1.1572x | C | MATCH |
| ws_frame | 0.069228s | 0.067823s | 1.0207x | C | MATCH |
| fsm_dispatch | 0.171840s | 0.172351s | 0.9970x | Briev | MATCH |
| arena_bump | 0.368030s | 0.169217s | 2.1748x | C | MATCH |
| spsc_ring | 0.191368s | 0.088266s | 2.1680x | C | MATCH |
| bridge_glue |  |  |  | bridge | PASS |
| bridge_multi |  |  |  | bridge | UNAVAILABLE |

Both matrices had 41 matching C outputs and two passing native/bridge
checks. The optional multi-language bridge lacked koffi. All 42 emitted
modules were identical both raw and after opt default<O3>,verify.
Use the paired check experiment for the compiler speed claim. Runtime
matrix timing differences do not establish changed code generation.
