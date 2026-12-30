---
schema: "codex-work-plan/v1"
created_at: "2026-12-30T14:16:37+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "04de1af8f9be305f23fbd9074d3a7e28f39ae488"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-30-124550-scoped-policies-and-frontend-profile.md"]
---

# resolver-declaration-cost

## Purpose

Reduce repeated import resolution cost without changing declaration identity or policy provenance.

## Approach and alternatives

Compare cold and cached resolution on real roots and controlled graphs. Probe delayed collision comparison and single-pass duplicate tracking independently. Reject changes without repeatable benefit or with changed diagnostics, origins, HIR or emitted IR. Preserve rationale comments and update resolver invariants.

- Caching resolved graphs risks stale aliases and policy inheritance. Retain per-root resolution.

## Scope and documentation

Import resolver, differential tests, incremental architecture and roadmap. Baseline 04de1af8f.

## Verification

- Clean release runtime suite before and after, IR hashes and determinism, resolver controls, build, quick gate, conformance, Praetor delta and link checks.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-30T14:16:37+01:00 — Plan created before implementation.

## 30 December 2026 · Resolver experiments

Repeat the [previous sampling method](2026-12-30-124550-scoped-policies-and-frontend-profile.md)
with a release library, 51 alternating cold and warm pairs and one discarded
pair. Compare lowered HIR and assert the exact number of cache hits after
each edit. Resolution excludes root parsing. Generate 512 distinct functions
split evenly over path imports. Each function adds its ordinal to its input.
The control imports 32 empty files. All tests run on a warm filesystem.

A disposable build toggled each change separately in forward then reverse
order. The collision experiment retained owned keys. The integrated version
shares borrowed keys across both passes. DeepSeek Flash proposed the
reverse membership pass and the unrestricted-import guard. The implementation
retains the final trait pass for both paths and skips rebuilding vectors
when there are no duplicates.

| Warm median, µs | One module, run 1 / 2 | 32 modules, run 1 / 2 | spsc_ring, run 1 / 2 |
|---|---:|---:|---:|
| Unchanged | 6299 / 6126 | 7215 / 7595 | 925 / 935 |
| Delay collision comparison | 4112 / 4231 | 5094 / 5571 | 721 / 758 |
| Reverse deduplication | 5552 / 5517 | 7051 / 7076 | 919 / 944 |
| Skip redundant reference walk | 5656 / 5844 | 6984 / 7100 | 926 / 947 |
| Combined | 3347 / 3239 | 4352 / 4431 | 729 / 740 |

Collision checks account for the largest measured saving. The smaller
changes help dense imports, with no clear independent effect on spsc_ring.
No change to the SPEC, policy vocabulary, cache defaults or runtime lowering.
Revisit the guard if another exclusion mechanism appears. Revisit origin
equality if one merged alias can represent two originals in the same scope.
Future work should isolate module publication and vector movement before
adding any persistent resolution cache.

Evidence directory on the test host is `~/.cache/briev-resolve-04de`.
Final checks use `cargo build`, the policy_registry, incremental_hir and
allocation_lifetime integration suites, `bash scripts/gate.sh quick`,
the complementary conformance_sweep nextest selection, Praetor on src,
offline link checks and release LLVM determinism. Full workspace qualification
is required before publishing shared analysis changes.

Repeating the integrated runs in baseline, candidate, candidate, baseline
order gave warm medians of 8.079, 4.675, 4.895 and 7.474 ms on 32 × 16,
and 943, 718, 716 and 910 µs on spsc_ring. This tighter comparison is
preferable to interpreting the first before/after pair as a speed guarantee.

## Integrated resolver

Provisional release medians in microseconds on the shared machine. These
are resolver timings only. The no-import control still checks root
declarations. Cross-process variation limits the precision of small deltas.

| Input | Cold before | Cold after | Warm before | Warm after |
|---|---:|---:|---:|---:|
| g1_512 | 6999 | 3900 | 6329 | 3195 |
| g32_0 | 666 | 606 | 614 | 567 |
| g32_16 | 9202 | 5097 | 8093 | 4086 |
| g64_8 | 9771 | 5861 | 8656 | 4710 |
| g8_64 | 7616 | 4248 | 6872 | 3309 |
| arena_bump.bv | 445 | 319 | 386 | 268 |
| recommender.bv | 343 | 75 | 331 | 78 |
| spsc_ring.bv | 1691 | 803 | 1467 | 673 |

The graph labels give files and functions per file. The two new tests
passed on the baseline and candidate. Forcing a forward survivor scan
retained origin 0 instead of 5. Bypassing imported conflicts let an
edited constant through. Both tests failed, then the candidate source
hash was restored.

## Runtime controls

Clean baseline release build from 04de1af8f and rebuilt candidate in
the same archive. Both ran `bash benchmarks/build_and_bench.sh --runtime`.
All 44 rows passed on each run. Times are provisional Briev and C user
seconds under concurrent builds. Ratios are Briev divided by C. The two
bridge rows check correctness only. Use emitted module hashes to judge
codegen equivalence. No runtime speed claim follows from these timings.

| Program | Briev before | C before | Ratio | Briev after | C after | Ratio |
|---|---:|---:|---:|---:|---:|---:|
| ring_buffer | 0.099930s | 0.113289s | 0.8820x | 0.077284s | 0.078966s | 0.9786x |
| float_math | 0.051823s | 0.091165s | 0.5684x | 0.057519s | 0.093294s | 0.6165x |
| float_math_nonzero | 0.168320s | 0.191645s | 0.8782x | 0.185100s | 0.193122s | 0.9584x |
| sparse_dispatch | 0.093354s | 0.081033s | 1.1520x | 0.061474s | 0.050753s | 1.2112x |
| print_loop | 0.038628s | 0.086733s | 0.4453x | 0.032262s | 0.060409s | 0.5340x |
| nbody_newton | 5.294031s | 8.106899s | 0.6530x | 4.862934s | 7.329879s | 0.6634x |
| nbody_newton_accel | 0.923138s | 0.133083s | 6.9365x | 0.913613s | 0.113816s | 8.0270x |
| nbody_sqrt | 2.452740s | 3.314054s | 0.7401x | 2.418709s | 3.385307s | 0.7144x |
| nbody_sqrt_idio | 1.929238s | 2.046685s | 0.9426x | 1.914664s | 2.057545s | 0.9305x |
| fasta | 0.236216s | 0.291407s | 0.8106x | 0.242760s | 0.297297s | 0.8165x |
| fannkuch_redux | 0.061828s | 0.060695s | 1.0186x | 0.064698s | 0.061673s | 1.0490x |
| mandelbrot | 0.726438s | 0.665918s | 1.0908x | 0.740723s | 0.669055s | 1.1071x |
| kalman_filter_runtime | 0.457468s | 0.496612s | 0.9211x | 0.482846s | 0.503816s | 0.9583x |
| knucleotide | 0.228215s | 0.232637s | 0.9809x | 0.232085s | 0.226578s | 1.0243x |
| cancel_math | 0.053659s | 0.067135s | 0.7992x | 0.052608s | 0.067170s | 0.7832x |
| bit_clear | pass | pass | pass | pass | pass | pass |
| queue_drain | 0.101342s | 0.080585s | 1.2575x | 0.099263s | 0.082210s | 1.2074x |
| queue_drain_sym | 0.032496s | 0.055409s | 0.5864x | 0.032714s | 0.055994s | 0.5842x |
| queue_drain_idio | 0.204811s | - | N/A | 0.219885s | - | N/A |
| stack_push_pop | 0.071717s | 0.065876s | 1.0886x | 0.069451s | 0.067272s | 1.0323x |
| interval_step | 0.064132s | 0.063428s | 1.0110x | 0.068592s | 0.066053s | 1.0384x |
| telemetry_stream | 0.157098s | 0.164175s | 0.9568x | 0.162500s | 0.173747s | 0.9352x |
| pid_control | 0.379052s | 0.360866s | 1.0503x | 0.365238s | 0.364499s | 1.0020x |
| matrix_pipeline | 0.305879s | 0.286410s | 1.0679x | 0.310754s | 0.283825s | 1.0948x |
| accumulator_flush | 0.098227s | 0.158911s | 0.6181x | 0.093469s | 0.152624s | 0.6124x |
| sweep_sparse | 0.191178s | 0.183979s | 1.0391x | 0.191768s | 0.185856s | 1.0318x |
| sweep_mid | 0.174261s | 0.182350s | 0.9556x | 0.178745s | 0.173865s | 1.0280x |
| sweep_dense | 0.377348s | 0.393706s | 0.9584x | 0.379132s | 0.389647s | 0.9730x |
| sweep_arr | 0.378122s | 0.394126s | 0.9593x | 0.371200s | 0.387990s | 0.9567x |
| series_converge | pass | pass | pass | pass | pass | pass |
| global_lifetime | 0.067885s | 0.075724s | 0.8964x | 0.066432s | 0.074368s | 0.8932x |
| deep_recursion | pass | pass | pass | pass | pass | pass |
| arena_churn | 0.038501s | 0.068060s | 0.5656x | 0.040153s | 0.067765s | 0.5925x |
| linked_list | 1.889983s | 1.822068s | 1.0372x | 1.863927s | 1.846999s | 1.0091x |
| hash_ops | 0.947828s | 0.851103s | 1.1136x | 1.019476s | 0.929980s | 1.0962x |
| hash_ops_idio | 0.785194s | 0.748688s | 1.0487x | 0.758835s | 0.709160s | 1.0700x |
| enemy_swarm | 0.107283s | 0.128710s | 0.8335x | 0.109898s | 0.124875s | 0.8800x |
| recommender | 0.014446s | 0.015784s | 0.9152x | 0.015319s | 0.015415s | 0.9937x |
| ws_frame | 0.064520s | 0.063134s | 1.0219x | 0.070830s | 0.070421s | 1.0058x |
| fsm_dispatch | 0.174690s | 0.194997s | 0.8958x | 0.175987s | 0.186691s | 0.9426x |
| arena_bump | 0.379059s | 0.171993s | 2.2039x | 0.368417s | 0.170852s | 2.1563x |
| spsc_ring | 0.217090s | 0.091513s | 2.3722x | 0.197673s | 0.086120s | 2.2953x |
| bridge_glue | pass | pass | pass | pass | pass | pass |
| bridge_multi | pass | pass | pass | pass | pass | pass |
