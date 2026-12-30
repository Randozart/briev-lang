---
schema: "codex-work-plan/v1"
created_at: "2026-12-30T15:41:28+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "354baf74a4ad03b558fcb3f95f73202afe8844da"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-30-141637-resolver-declaration-cost.md"]
---

# module-publication-and-splicing

## Purpose

Measure and remove redundant resolver work at module publication and import replacement.

## Approach and alternatives

Compare cold and warm roots in a disposable release build with independent publication and splice toggles. Reject transformations without repeatable savings or with any change to HIR, diagnostic, alias, origin or emitted module. Include a large suffix to measure movement.

- A second persistent cache needs stronger invalidation. Prefer moving complete results into the existing per-root cache and preserving the traversal order.

## Scope and documentation

Import resolver, origin and alias tests, incremental architecture and roadmap. Preserve existing rationale and document ownership. No syntax changes.

## Verification

- Clean release runtime comparison and LLVM hashes, focused and negative tests, cargo build, quick, complementary conformance, Praetor delta, determinism and offline links. Full before shared analysis push.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-30T15:41:28+01:00 — Plan created before implementation.

## 30 December 2026 · Independent experiments

Use the [previous profiling protocol](2026-12-30-141637-resolver-declaration-cost.md)
on 354baf74a. Parse outside the timer. Alternate uncached and parse-reusing
resolution after an edit and compare structural HIR and exact hit counts
on every pair. Discard the first of 51 pairs. Repeat the disposable release
build's switches in reverse order. Include a long root suffix to distinguish
moving the tail from the cost of loading modules. Each generated function
adds its ordinal to its argument. Both paths use the same warm filesystem.
The switch probes include environment lookups, absent in production.

| Warm median µs, run 1 / 2 | 32 × 16 | 64 × 8 with suffix | spsc_ring |
|---|---:|---:|---:|
| Unchanged | 4626 / 4687 | 13618 / 14201 | 699 / 725 |
| Move complete module | 3860 / 4071 | 12698 / 13366 | 635 / 691 |
| Replace one slot | 4453 / 4604 | 9614 / 10048 | 712 / 708 |
| Both | 3958 / 3918 | 9361 / 9483 | 643 / 648 |

Moving the complete module saves a deep clone on first publication.
Replacing the import directly avoids first shifting everything after it
to the left. The latter helps long suffixes most. Neither change eliminates
the per-site copy needed for independent rewrites. The empty control and
small roots do not support a universal speed claim.

DeepSeek Flash proposed the inclusive splice and reviewed publication.
The resolver needs no reference counting. Filtering returns owned data,
so the original vectors can move after the borrow ends. Keep the existing
cache contents even on a failed selection. The architecture note records
the nonrecursive filtering assumption. No SPEC or grammar change.

The adjacent-import control includes an empty import, a renamed first
selection, a second selection from the same path and an extensionless
third selection. Run with and without parse hits. An initial mutation
broke origin alignment and a naive slice panicked on the empty import.
Truncating both cached vectors to at most one element isolated the intended
failure. The second definition vanished while the other names stayed in
order. Restore and verify the source digest before integrating.

Evidence lives under `~/.cache/briev-splice-354b`. Run the resolver library
tests, incremental_hir, allocation_lifetime and policy_registry, cargo build,
quick and complementary conformance, Praetor on src, release determinism,
LLVM hash comparison and offline links. Keep independent graphics work
separate. Run the full workspace before a shared analysis push.

## 30 December 2026 · Repeat in reverse order

With separate integrated release binaries, warm medians in µs varied
substantially as competing builds changed, so compare adjacent runs.

| Input | Baseline | Candidate | Candidate | Baseline |
|---|---:|---:|---:|---:|
| 32 × 16 | 8340 | 6681 | 4200 | 4986 |
| 64 × 8 with suffix | 20193 | 13260 | 9441 | 14495 |
| spsc_ring | 1120 | 1004 | 629 | 727 |

Both orders support the direction measured by the isolated probes.
The large variation rules out a precise general percentage. The resolver
suite passed all 74 tests, including the aligned truncation control after
restoring the full module.

The original separate build-time samples actually showed slower resolution
on 32 × 16 (4472 → 7051 µs warm), while even the no-import control shifted
from 86 to 143 µs and the parse timer from 1344 to 2245 µs on 32 × 16.
To reduce that confound, the integrated table below uses CPU 6 affinity,
alternating baseline, candidate, candidate, baseline **per input** and
pooling 100 retained pairs per binary. The same 32 × 16 parse timer now
reads 1401 and 1407 µs. No CPU was reserved exclusively.

## Integrated resolver

Provisional release medians in microseconds on the shared machine. These
are resolver timings only. The no-import control still checks root
declarations. Cross-process variation limits the precision of small deltas.

| Input | Cold before | Cold after | Warm before | Warm after |
|---|---:|---:|---:|---:|
| g1_512 | 4227 | 3774 | 3581 | 3101 |
| g32_0 | 645 | 638 | 598 | 586 |
| g32_16 | 5615 | 5049 | 4722 | 4160 |
| g64_8 | 6743 | 6175 | 5682 | 5074 |
| g64suffix | 14516 | 10369 | 13417 | 9338 |
| g8_64 | 4693 | 4100 | 3951 | 3356 |
| arena_bump.bv | 337 | 312 | 279 | 254 |
| recommender.bv | 81 | 81 | 81 | 81 |
| spsc_ring.bv | 851 | 778 | 697 | 628 |

Graph labels give file count and declarations per file. The suffix case
adds 1,024 root declarations after 64 imports of eight functions each.

## Runtime controls

Clean baseline release build from 354baf74a and rebuilt candidate in
the same archive. Both ran `bash benchmarks/build_and_bench.sh --runtime`.
All 44 rows passed on each run. Times are provisional Briev and C user
seconds under concurrent builds. Ratios are Briev divided by C. The two
bridge rows check correctness only. Use emitted module hashes to judge
codegen equivalence. No runtime speed claim follows from these timings.

| Program | Briev before | C before | Ratio | Briev after | C after | Ratio |
|---|---:|---:|---:|---:|---:|---:|
| ring_buffer | 0.081947s | 0.081294s | 1.0080x | 0.071097s | 0.079009s | 0.8998x |
| float_math | 0.059527s | 0.097813s | 0.6085x | 0.050647s | 0.083406s | 0.6072x |
| float_math_nonzero | 0.189209s | 0.194734s | 0.9716x | 0.178158s | 0.204853s | 0.8696x |
| sparse_dispatch | 0.062158s | 0.057293s | 1.0849x | 0.060559s | 0.054623s | 1.1086x |
| print_loop | 0.033831s | 0.062299s | 0.5430x | 0.034495s | 0.062967s | 0.5478x |
| nbody_newton | 4.951785s | 7.376693s | 0.6712x | 4.894346s | 7.367750s | 0.6642x |
| nbody_newton_accel | 1.120645s | 0.134669s | 8.3214x | 1.062981s | 0.114207s | 9.3074x |
| nbody_sqrt | 2.635049s | 3.511692s | 0.7503x | 2.445124s | 3.335890s | 0.7329x |
| nbody_sqrt_idio | 2.101693s | 2.276301s | 0.9232x | 1.907937s | 2.086295s | 0.9145x |
| fasta | 0.233497s | 0.341396s | 0.6839x | 0.232469s | 0.307107s | 0.7569x |
| fannkuch_redux | 0.070096s | 0.064821s | 1.0813x | 0.066605s | 0.060064s | 1.1089x |
| mandelbrot | 0.801175s | 0.764504s | 1.0479x | 0.728423s | 0.677283s | 1.0755x |
| kalman_filter_runtime | 0.495172s | 0.516251s | 0.9591x | 0.461695s | 0.486399s | 0.9492x |
| knucleotide | 0.210129s | 0.212807s | 0.9874x | 0.229135s | 0.219128s | 1.0456x |
| cancel_math | 0.049108s | 0.059025s | 0.8319x | 0.053599s | 0.068546s | 0.7819x |
| bit_clear | pass | pass | pass | pass | pass | pass |
| queue_drain | 0.089593s | 0.074251s | 1.2066x | 0.092797s | 0.085146s | 1.0898x |
| queue_drain_sym | 0.032974s | 0.051944s | 0.6348x | 0.028541s | 0.047706s | 0.5982x |
| queue_drain_idio | 0.214940s | - | N/A | 0.207269s | - | N/A |
| stack_push_pop | 0.064135s | 0.060383s | 1.0621x | 0.068169s | 0.066869s | 1.0194x |
| interval_step | 0.063766s | 0.068566s | 0.9299x | 0.067739s | 0.072806s | 0.9304x |
| telemetry_stream | 0.148958s | 0.167061s | 0.8916x | 0.154465s | 0.175730s | 0.8789x |
| pid_control | 0.358629s | 0.346532s | 1.0349x | 0.365054s | 0.348419s | 1.0477x |
| matrix_pipeline | 0.299716s | 0.280824s | 1.0672x | 0.297590s | 0.280950s | 1.0592x |
| accumulator_flush | 0.093608s | 0.144981s | 0.6456x | 0.091674s | 0.135130s | 0.6784x |
| sweep_sparse | 0.205939s | 0.189997s | 1.0839x | 0.185257s | 0.173298s | 1.0690x |
| sweep_mid | 0.180571s | 0.190106s | 0.9498x | 0.171581s | 0.209350s | 0.8195x |
| sweep_dense | 0.370272s | 0.393076s | 0.9419x | 0.366305s | 0.382078s | 0.9587x |
| sweep_arr | 0.367119s | 0.400592s | 0.9164x | 0.366638s | 0.380582s | 0.9633x |
| series_converge | pass | pass | pass | pass | pass | pass |
| global_lifetime | 0.061588s | 0.067986s | 0.9059x | 0.061681s | 0.071505s | 0.8626x |
| deep_recursion | pass | pass | pass | pass | pass | pass |
| arena_churn | 0.035634s | 0.061045s | 0.5837x | 0.034569s | 0.060075s | 0.5754x |
| linked_list | 1.987575s | 1.881659s | 1.0562x | 1.857380s | 1.798580s | 1.0326x |
| hash_ops | 1.291658s | 1.214138s | 1.0638x | 0.777118s | 0.696860s | 1.1151x |
| hash_ops_idio | 0.954525s | 1.019128s | 0.9366x | 0.778907s | 0.733242s | 1.0622x |
| enemy_swarm | 0.156393s | 0.198106s | 0.7894x | 0.107640s | 0.131076s | 0.8212x |
| recommender | 0.014761s | 0.016015s | 0.9217x | 0.015832s | 0.014731s | 1.0747x |
| ws_frame | 0.068803s | 0.063884s | 1.0769x | 0.067993s | 0.066742s | 1.0187x |
| fsm_dispatch | 0.229879s | 0.288449s | 0.7969x | 0.168344s | 0.176697s | 0.9527x |
| arena_bump | 0.394104s | 0.183780s | 2.1444x | 0.385252s | 0.173521s | 2.2201x |
| spsc_ring | 0.322700s | 0.129851s | 2.4851x | 0.201857s | 0.092970s | 2.1712x |
| bridge_glue | pass | pass | pass | pass | pass | pass |
| bridge_multi | pass | pass | pass | pass | pass | pass |
