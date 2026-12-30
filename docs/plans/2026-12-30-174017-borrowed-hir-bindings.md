---
schema: "codex-work-plan/v1"
created_at: "2026-12-30T17:40:17+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "a6ff81b5fee35791910918241ff681430c7c8812"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-30-165137-hir-replay-cost.md"]
---

# borrowed-hir-bindings

## Purpose

Avoid copying program bindings for every HIR callable in annotation and typed verification.

## Approach and alternatives

Compare release fresh and session lowering with and without globals, actual reads and nested scopes. Probe borrowing immutable globals with a local overlay. Reject if substantial global-heavy savings fail to repeat or if any differential result changes.

- A mutable shared map with rollback risks leakage on scope exit. Separate immutable global bindings from private local scopes.

## Scope and documentation

Shared typing and verifier environment, scoped tests, architecture and roadmap. Preserve existing rationale, unknown shadowing, contracts, diagnostic and session invalidation behavior.

## Verification

- Clean runtime baseline and candidate, IR equality, negative controls, scoped typing and HIR tests, cargo build, quick, conformance, Praetor delta, release determinism and links. Full workspace before shared analysis push.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-30T17:40:17+01:00 — Plan created before implementation.

## 30 December 2026 · Mechanism and controls

The [replay profile](2026-12-30-165137-hir-replay-cost.md) showed high
costs even for globals never read by the test functions. Both annotation
and verification cloned the whole program map for each callable. Entering
a nested scope cloned it again. Even a session hit still paid verification.

DeepSeek Flash proposed a borrowed immutable table plus a local map.
Its independent review highlighted that removing a local of unknown type
would expose a shadowed global. Use one environment implementation in
both passes. Every declared local has an entry, including an explicit
unknown. Lookup falls through only for an absent key. Preserve the owned
table for session input comparison. Fields precede parameters. A nested
scope still owns a copy of the locals. Revisit this representation when
HIR lexical binding IDs become authoritative. No new syntax, storage
requirements, CLI switches or cached proof results.

### Experiment

Use an isolated archive of a6ff81b5f and its clean release binary.
Measure the [previous workload](2026-12-30-165137-hir-replay-cost.md)
plus actual global reads, nested scopes and a 256-global case. N-D-G
means N integer functions, D additions per term and G integer globals.
Each adds x to a literal D times except 128-8-64, which repeatedly reads
the global at the function index modulo 64. In 128-4-64 a guard first
shadows an integer global with a boolean initialized from that global.
An inner guard reads the boolean and shadows the parameter with another
global's value. Three zero-global controls isolate lookup overhead.

Each cycle removes the previously appended function (reset), repeats the
same input (hit), edits the last function's literal (edit), restores the
literal and adds a function (append), then repeats (repeat). Check exact
session counts of 0, N, N−1, 0 and N+1 and compare complete fresh and
session HIR every time. Alternate which runs first. Exclude parsing and
returned program destruction. Time both verification passes. CPU 6,
six A/B/B/A blocks, six cycles per process, discard two warmup cycles,
48 retained observations per cell. Medians in µs on a shared machine.
The initial disposable release experiment and the baseline produced
the same digest across all 40 checked HIR debug dumps.

| N-D-G | Edit | Fresh before | Session before | Fresh probe | Session probe |
|---|---|---:|---:|---:|---:|
| 512-1-0 | reset | 1427 | 1599 | 1444 | 1607 |
| 512-1-0 | hit | 1412 | 1325 | 1408 | 1321 |
| 512-1-0 | edit | 1432 | 1334 | 1448 | 1352 |
| 512-1-0 | append | 1680 | 1848 | 1695 | 1868 |
| 512-1-0 | repeat | 1654 | 1563 | 1667 | 1575 |
| 128-8-0 | reset | 1195 | 1323 | 1212 | 1350 |
| 128-8-0 | hit | 1191 | 899 | 1221 | 912 |
| 128-8-0 | edit | 1214 | 925 | 1222 | 930 |
| 128-8-0 | append | 1238 | 1354 | 1254 | 1379 |
| 128-8-0 | repeat | 1209 | 943 | 1260 | 940 |
| 32-32-0 | reset | 985 | 1146 | 993 | 1163 |
| 32-32-0 | hit | 991 | 688 | 1004 | 715 |
| 32-32-0 | edit | 999 | 717 | 1009 | 744 |
| 32-32-0 | append | 989 | 1178 | 1009 | 1179 |
| 32-32-0 | repeat | 993 | 726 | 1022 | 722 |
| 512-1-64 | reset | 6951 | 7324 | 1505 | 1661 |
| 512-1-64 | hit | 6839 | 4525 | 1466 | 1371 |
| 512-1-64 | edit | 6908 | 4612 | 1509 | 1420 |
| 512-1-64 | append | 7020 | 7420 | 1548 | 1710 |
| 512-1-64 | repeat | 6877 | 4575 | 1524 | 1419 |
| 128-8-64 | reset | 2655 | 2989 | 1308 | 1453 |
| 128-8-64 | hit | 2617 | 1760 | 1322 | 986 |
| 128-8-64 | edit | 2656 | 1757 | 1317 | 1004 |
| 128-8-64 | append | 2669 | 3033 | 1333 | 1477 |
| 128-8-64 | repeat | 2659 | 1749 | 1347 | 996 |
| 128-4-64 | reset | 5889 | 6279 | 1352 | 1483 |
| 128-4-64 | hit | 5860 | 3505 | 1343 | 1165 |
| 128-4-64 | edit | 5947 | 3700 | 1338 | 1145 |
| 128-4-64 | append | 5981 | 6355 | 1356 | 1530 |
| 128-4-64 | repeat | 5925 | 3519 | 1362 | 1158 |
| 64-32-64 | reset | 2736 | 3087 | 2024 | 2336 |
| 64-32-64 | hit | 2718 | 1796 | 2004 | 1443 |
| 64-32-64 | edit | 2789 | 1892 | 2061 | 1488 |
| 64-32-64 | append | 2770 | 3164 | 2031 | 2372 |
| 64-32-64 | repeat | 2769 | 1811 | 2021 | 1469 |
| 128-1-256 | reset | 6510 | 6576 | 532 | 570 |
| 128-1-256 | hit | 6529 | 3458 | 531 | 515 |
| 128-1-256 | edit | 6531 | 3549 | 533 | 519 |
| 128-1-256 | append | 6623 | 6650 | 544 | 587 |
| 128-1-256 | repeat | 6575 | 3477 | 546 | 525 |

### Scope regression controls

The original environment passed the new nested-shadow test and the
extended global/field/parameter precedence case. The nested control
also deliberately annotates the final global read with the wrong type
and requires a verifier error identifying the binding. Forcing fallback
on unknown locals in the new lookup produced an integer instead of an
unknown in the inner guard and a boolean instead of an unknown for
inconsistent pattern alternatives. After restoring the source hashes,
425 HIR tests passed.

The first experiment improved all global-heavy shapes. Most no-global
controls were slightly slower. Repeat the production comparison before
drawing conclusions. Probe output and all gate logs live on this host
under `~/.cache/briev-env-a6ff`. Final validation runs cargo build,
incremental_hir, allocation_lifetime, policy_registry, guarded_lexical_bindings,
quick, complementary conformance, src/hir Praetor delta, offline links,
release determinism and runtime LLVM hash comparison. Full workspace
qualification precedes publication of shared analysis changes.

### Integrated comparison

Repeat using the formatted candidate with the regression tests included.
The 40 checked HIR dumps had the same aggregate SHA-256 digest on
baseline, probe and integrated builds. Each arm also checked fresh HIR
against session HIR 2,880 times, including warmup.

| N-D-G | Edit | Fresh before | Session before | Fresh after | Session after |
|---|---|---:|---:|---:|---:|
| 512-1-0 | reset | 1481 | 1645 | 1477 | 1643 |
| 512-1-0 | hit | 1448 | 1359 | 1456 | 1367 |
| 512-1-0 | edit | 1487 | 1381 | 1471 | 1414 |
| 512-1-0 | append | 1734 | 1911 | 1743 | 1938 |
| 512-1-0 | repeat | 1720 | 1629 | 1728 | 1650 |
| 128-8-0 | reset | 1239 | 1372 | 1225 | 1384 |
| 128-8-0 | hit | 1234 | 948 | 1237 | 915 |
| 128-8-0 | edit | 1252 | 962 | 1265 | 950 |
| 128-8-0 | append | 1286 | 1394 | 1235 | 1382 |
| 128-8-0 | repeat | 1263 | 969 | 1247 | 973 |
| 32-32-0 | reset | 1011 | 1180 | 1002 | 1177 |
| 32-32-0 | hit | 1031 | 719 | 1012 | 721 |
| 32-32-0 | edit | 1028 | 747 | 1019 | 745 |
| 32-32-0 | append | 1024 | 1203 | 1003 | 1208 |
| 32-32-0 | repeat | 1035 | 733 | 1039 | 727 |
| 512-1-64 | reset | 7093 | 7513 | 1541 | 1700 |
| 512-1-64 | hit | 7099 | 4596 | 1516 | 1421 |
| 512-1-64 | edit | 7110 | 4695 | 1514 | 1436 |
| 512-1-64 | append | 7153 | 7569 | 1555 | 1760 |
| 512-1-64 | repeat | 7098 | 4682 | 1572 | 1447 |
| 128-8-64 | reset | 2726 | 3053 | 1314 | 1473 |
| 128-8-64 | hit | 2698 | 1792 | 1305 | 990 |
| 128-8-64 | edit | 2751 | 1830 | 1341 | 1005 |
| 128-8-64 | append | 2757 | 3137 | 1349 | 1495 |
| 128-8-64 | repeat | 2749 | 1858 | 1355 | 1013 |
| 128-4-64 | reset | 6041 | 6477 | 1382 | 1522 |
| 128-4-64 | hit | 6043 | 3633 | 1358 | 1164 |
| 128-4-64 | edit | 6045 | 3686 | 1403 | 1195 |
| 128-4-64 | append | 6138 | 6505 | 1396 | 1503 |
| 128-4-64 | repeat | 6069 | 3613 | 1383 | 1197 |
| 64-32-64 | reset | 2814 | 3252 | 2047 | 2362 |
| 64-32-64 | hit | 2804 | 1877 | 2018 | 1481 |
| 64-32-64 | edit | 2801 | 1918 | 2079 | 1525 |
| 64-32-64 | append | 2864 | 3212 | 2035 | 2401 |
| 64-32-64 | repeat | 2885 | 1883 | 2056 | 1508 |
| 128-1-256 | reset | 6656 | 6734 | 540 | 585 |
| 128-1-256 | hit | 6692 | 3547 | 539 | 526 |
| 128-1-256 | edit | 6714 | 3607 | 546 | 531 |
| 128-1-256 | append | 6743 | 6859 | 569 | 599 |
| 128-1-256 | repeat | 6786 | 3581 | 548 | 539 |

For the unchanged revision, fresh checked lowering with 512 functions
and 64 unused globals fell from 7099 to 1516 µs. With 128 functions
reading globals it fell from 2698 to 1305 µs. The nested control fell
from 6043 to 1358 µs. No-global controls moved in both directions in
the integrated run (1448 to 1456, 1234 to 1237 and 1031 to 1012 µs).
There is no evidence here of a speed benefit without globals. The results
measure checked lowering on synthetic inputs, not total CLI compilation
or generated program speed.

The 512-function session hit with 64 globals improved from 4596 to
1421 µs. Its advantage relative to fresh lowering shrank from 2503
to 95 µs. Keep session adoption opt-in. Measure real revisions and
nested scopes with many locals before changing that decision.

## Runtime controls

Clean baseline release build from a6ff81b5f and rebuilt candidate in
the same archive. Both ran `bash benchmarks/build_and_bench.sh --runtime`.
All 44 rows passed on each run. Times are provisional Briev and C user
seconds under concurrent builds. Ratios are Briev divided by C. The two
bridge rows check correctness only. Use emitted module hashes to judge
codegen equivalence. No runtime speed claim follows from these timings.

| Program | Briev before | C before | Ratio | Briev after | C after | Ratio |
|---|---:|---:|---:|---:|---:|---:|
| ring_buffer | 0.074887s | 0.079986s | 0.9362x | 0.098491s | 0.085042s | 1.1581x |
| float_math | 0.057892s | 0.094187s | 0.6146x | 0.056854s | 0.089007s | 0.6387x |
| float_math_nonzero | 0.184742s | 0.198367s | 0.9313x | 0.165339s | 0.181628s | 0.9103x |
| sparse_dispatch | 0.058466s | 0.054564s | 1.0715x | 0.052786s | 0.054765s | 0.9638x |
| print_loop | 0.033624s | 0.056347s | 0.5967x | 0.029290s | 0.054263s | 0.5397x |
| nbody_newton | 4.890047s | 7.359069s | 0.6644x | 4.872949s | 7.250546s | 0.6720x |
| nbody_newton_accel | 0.995472s | 0.113683s | 8.7565x | 0.913459s | 0.107749s | 8.4776x |
| nbody_sqrt | 2.452950s | 3.328990s | 0.7368x | 2.566587s | 3.341186s | 0.7681x |
| nbody_sqrt_idio | 2.140743s | 2.057552s | 1.0404x | 1.770729s | 1.882857s | 0.9404x |
| fasta | 0.235726s | 0.297428s | 0.7925x | 0.215779s | 0.298599s | 0.7226x |
| fannkuch_redux | 0.063583s | 0.057003s | 1.1154x | 0.059193s | 0.059834s | 0.9892x |
| mandelbrot | 0.743576s | 0.660213s | 1.1262x | 0.678660s | 0.619704s | 1.0951x |
| kalman_filter_runtime | 0.470594s | 0.493458s | 0.9536x | 0.441486s | 0.457787s | 0.9643x |
| knucleotide | 0.222410s | 0.220737s | 1.0075x | 0.205638s | 0.203933s | 1.0083x |
| cancel_math | 0.051251s | 0.061553s | 0.8326x | 0.050843s | 0.067600s | 0.7521x |
| bit_clear | pass | pass | pass | pass | pass | pass |
| queue_drain | 0.096804s | 0.077900s | 1.2426x | 0.100398s | 0.082093s | 1.2229x |
| queue_drain_sym | 0.033601s | 0.055854s | 0.6015x | 0.033485s | 0.056647s | 0.5911x |
| queue_drain_idio | 0.212366s | - | N/A | 0.208983s | - | N/A |
| stack_push_pop | 0.066308s | 0.067819s | 0.9777x | 0.065346s | 0.066218s | 0.9868x |
| interval_step | 0.067842s | 0.067737s | 1.0015x | 0.067188s | 0.066807s | 1.0056x |
| telemetry_stream | 0.154160s | 0.167152s | 0.9222x | 0.155144s | 0.157975s | 0.9820x |
| pid_control | 0.361564s | 0.370978s | 0.9746x | 0.346356s | 0.338946s | 1.0218x |
| matrix_pipeline | 0.301706s | 0.287292s | 1.0501x | 0.299260s | 0.276916s | 1.0806x |
| accumulator_flush | 0.095518s | 0.149849s | 0.6374x | 0.093138s | 0.146387s | 0.6362x |
| sweep_sparse | 0.185932s | 0.181009s | 1.0271x | 0.189495s | 0.166478s | 1.1382x |
| sweep_mid | 0.172177s | 0.183154s | 0.9400x | 0.173932s | 0.167859s | 1.0361x |
| sweep_dense | 0.370486s | 0.384148s | 0.9644x | 0.364955s | 0.381804s | 0.9558x |
| sweep_arr | 0.382685s | 0.386063s | 0.9912x | 0.366746s | 0.380595s | 0.9636x |
| series_converge | pass | pass | pass | pass | pass | pass |
| global_lifetime | 0.066180s | 0.078929s | 0.8384x | 0.069122s | 0.077530s | 0.8915x |
| deep_recursion | pass | pass | pass | pass | pass | pass |
| arena_churn | 0.040119s | 0.066918s | 0.5995x | 0.039891s | 0.068154s | 0.5853x |
| linked_list | 1.897988s | 1.863889s | 1.0182x | 1.773438s | 1.740482s | 1.0189x |
| hash_ops | 0.892025s | 0.821995s | 1.0851x | 0.776552s | 0.707397s | 1.0977x |
| hash_ops_idio | 0.774471s | 0.730470s | 1.0602x | 0.756789s | 0.694675s | 1.0894x |
| enemy_swarm | 0.111252s | 0.133041s | 0.8362x | 0.113215s | 0.124979s | 0.9058x |
| recommender | 0.015471s | 0.015455s | 1.0010x | 0.014938s | 0.014847s | 1.0061x |
| ws_frame | 0.069973s | 0.068878s | 1.0158x | 0.066139s | 0.068261s | 0.9689x |
| fsm_dispatch | 0.167410s | 0.187468s | 0.8930x | 0.163036s | 0.168411s | 0.9680x |
| arena_bump | 0.384397s | 0.170469s | 2.2549x | 0.365228s | 0.178892s | 2.0416x |
| spsc_ring | 0.227490s | 0.096964s | 2.3461x | 0.190437s | 0.084956s | 2.2415x |
| bridge_glue | pass | pass | pass | pass | pass | pass |
| bridge_multi | pass | pass | pass | pass | pass | pass |
