# Checked literal patterns and ordered ownership reads

Created 2027-01-01T11:03:05+01:00 Europe/Amsterdam on 1b2ed2701.
Follow [compound predicates and sparse costs](2027-01-01-101534-compound-guards-and-sparse-fields.md).
Preserve the other session's Wasm merge and unrelated working edits.

Project only matching AST and checked HIR word literals. Compose equality
with any pure guard and retain first-hit order and the total fallback.
Test overlap, false claims, missing witnesses and unsupported patterns.
Keep the private verifier bridge separate from runtime dispatch.

Trial ordered page traversal against binary search on shared and sparse
synthetic inputs and both Codebender roots. Reject production use without
repeatable savings on both roots or if any reference union differs.
Keep exact membership, raw slots, filtering and retry. Record clean
release runtime matrices and raw and optimized LLVM comparisons for any
adopted optimization. No source guard or benchmark changes.

Preserve rationale, update architecture, bugs and roadmap. Verify CLI
and library controls, mixed fixture, build warnings, Praetor delta,
links, quick, complementary conformance and full workspace before push.
Evidence in ~/.cache/briev-literal-1102.

## 2027-01-01 · Initial controls

Four DeepSeek V4.1 Flash briefs supplied the cursor sketch, literal
condition design, independent soundness review and CLI cases. Local
probes on the previous compiler accepted ordinary and guarded literal
arms but skipped verification. A fresh test at the merged baseline
reported skipped for the missing equality control. The parser refuses
a leading minus in pattern position. No new syntax is introduced.
Keep a trailing wildcard for ordered matches and decline a lone literal.
A guard alone cannot license an arm, and a false guard must preserve
the next occurrence of the same literal.

The disposable synthetic comparison follows the preceding plan's
4,096-root workload, 512 full reads, ten alternating pairs, one or
two payload pages, with equality checked during timing and replayed
against the complete union. Both arms now have an index, so the prior
analysis script's zero-entry assertion for the control failed. Require
all 4,096 entries in both arms. Median batch times in ms below are
exploratory because other compiler builds ran concurrently.

| Names | Payload pages | Binary search | Cursor |
|---:|---:|---:|---:|
| 1 | 1 | 197.193 | 182.241 |
| 1 | 2 | 192.672 | 141.85 |
| 16 | 1 | 96.543 | 86.442 |
| 16 | 2 | 94.308 | 84.606 |
| 256 | 1 | 89.679 | 81.127 |
| 256 | 2 | 90.252 | 81.881 |
| 4096 | 1 | 79.527 | 78.481 |
| 4096 | 2 | 79.85 | 78.841 |

## 2027-01-01 · Cursor rejected

In a disposable release build, advance a slice over the sorted
presence pages while the current page precedes the requested root.
Test the bit only on a matching page. Use a fresh cursor per wide
field read. The epoch filter preserves order and raw slots never
advance the cursor. Switch between this and binary search in the
same binary. In separate validation runs compare every wide union
with contents_since. Both arms matched all 7,669 client and 8,480
application unions including 9 and 57 bypasses respectively.

Use fresh processes pinned to a single core, with the same archived
Codebender roots and library. Require OK, no stderr and successful exit.
Six alternating pairs per root reduced CPU in five pairs on each root,
but one application pair increased CPU by 33.21%. Overall wall medians
were 4.902 → 4.622 seconds on client and 7.038 → 7.408 on application.
Retain that contrary observation. Repeat on another core with four
balanced four-process blocks per root, alternating outer order. Each
block compares means of two runs per arm. Negative means faster.

| Root | Block CPU deltas in percent | Median CPU delta | Median wall delta | Median peak RSS delta |
|---|---|---:|---:|---:|
| Client | +3.80, −2.95, +2.74, +0.51 | +1.63% | +1.64% | −0.07% |
| Application | −3.73, −3.73, −2.80, −2.81 | −3.27% | −3.29% | +0.08% |

These exploratory comparisons overlap other host work. They fail
the stated repeatability criterion. Leave production storage untouched.
Profile the other read costs before another traversal experiment.

The merged baseline test failed on the missed literal case with
skipped instead of unproven. All 17 CLI report and 93 verifier library
tests passed after the change. Removing a literal's checked type,
changing its type or value, or dropping its guard declined projection.
The mixed evidence fixture retained exit one and byte-identical JSON.
The runtime matrices compare the merged baseline and the verifier
change only. They are output checks with concurrent host work and
cannot establish a runtime speed change.

## Base runtime matrix

| Benchmark | Briev user | C user | Ratio | Winner | Correct |
|---|---:|---:|---:|---|---|
| ring_buffer | 0.078099s | 0.078457s | 0.9954x | Briev | MATCH |
| float_math | 0.059394s | 0.098617s | 0.6022x | Briev | MATCH |
| float_math_nonzero | 0.180701s | 0.204423s | 0.8839x | Briev | MATCH |
| sparse_dispatch | 0.061874s | 0.055319s | 1.1184x | C | MATCH |
| print_loop | 0.033165s | 0.060694s | 0.5464x | Briev | MATCH |
| nbody_newton | 4.861337s | 7.506614s | 0.6476x | Briev | MATCH |
| nbody_newton_accel | 0.979462s | 0.115443s | 8.4843x | C | MATCH |
| nbody_sqrt | 2.588180s | 3.402728s | 0.7606x | Briev | MATCH |
| nbody_sqrt_idio | 1.913490s | 2.089185s | 0.9159x | Briev | MATCH |
| fasta | 0.238623s | 0.296608s | 0.8045x | Briev | MATCH |
| fannkuch_redux | 0.065349s | 0.059179s | 1.1042x | C | MATCH |
| mandelbrot | 0.746223s | 0.691452s | 1.0792x | C | MATCH |
| kalman_filter_runtime | 0.467967s | 0.499532s | 0.9368x | Briev | MATCH |
| knucleotide | 0.227674s | 0.211636s | 1.0757x | C | MATCH |
| cancel_math | 0.052740s | 0.066127s | 0.7975x | Briev | MATCH |
| bit_clear |  |  |  | correctness-only | MATCH |
| queue_drain | 0.098648s | 0.081634s | 1.2084x | C | MATCH |
| queue_drain_sym | 0.033037s | 0.056514s | 0.5845x | Briev | MATCH |
| queue_drain_idio | 0.217599s | - | N/A | native | PASS |
| stack_push_pop | 0.070149s | 0.066979s | 1.0473x | C | MATCH |
| interval_step | 0.064568s | 0.065734s | 0.9822x | Briev | MATCH |
| telemetry_stream | 0.158363s | 0.175177s | 0.9040x | Briev | MATCH |
| pid_control | 0.378482s | 0.362755s | 1.0433x | C | MATCH |
| matrix_pipeline | 0.303661s | 0.289510s | 1.0488x | C | MATCH |
| accumulator_flush | 0.095363s | 0.150876s | 0.6320x | Briev | MATCH |
| sweep_sparse | 0.193922s | 0.185067s | 1.0478x | C | MATCH |
| sweep_mid | 0.173846s | 0.177816s | 0.9776x | Briev | MATCH |
| sweep_dense | 0.377789s | 0.384383s | 0.9828x | Briev | MATCH |
| sweep_arr | 0.378950s | 0.384268s | 0.9861x | Briev | MATCH |
| series_converge |  |  |  | correctness-only | MATCH |
| global_lifetime | 0.070075s | 0.074731s | 0.9377x | Briev | MATCH |
| deep_recursion |  |  |  | correctness-only | MATCH |
| arena_churn | 0.040134s | 0.067970s | 0.5904x | Briev | MATCH |
| linked_list | 1.873576s | 1.827972s | 1.0249x | C | MATCH |
| hash_ops | 1.005368s | 0.900128s | 1.1169x | C | MATCH |
| hash_ops_idio | 0.784002s | 0.721393s | 1.0867x | C | MATCH |
| enemy_swarm | 0.106648s | 0.128673s | 0.8288x | Briev | MATCH |
| recommender | 0.015467s | 0.014799s | 1.0451x | C | MATCH |
| ws_frame | 0.067421s | 0.061042s | 1.1044x | C | MATCH |
| fsm_dispatch | 0.161931s | 0.173894s | 0.9312x | Briev | MATCH |
| arena_bump | 0.368859s | 0.179738s | 2.0522x | C | MATCH |
| spsc_ring | 0.197811s | 0.085737s | 2.3071x | C | MATCH |
| bridge_glue |  |  |  | bridge | PASS |
| bridge_multi |  |  |  | bridge | PASS |

## After runtime matrix

| Benchmark | Briev user | C user | Ratio | Winner | Correct |
|---|---:|---:|---:|---|---|
| ring_buffer | 0.075733s | 0.078344s | 0.9666x | Briev | MATCH |
| float_math | 0.055467s | 0.091258s | 0.6078x | Briev | MATCH |
| float_math_nonzero | 0.173355s | 0.191622s | 0.9046x | Briev | MATCH |
| sparse_dispatch | 0.057862s | 0.052217s | 1.1081x | C | MATCH |
| print_loop | 0.032759s | 0.060136s | 0.5447x | Briev | MATCH |
| nbody_newton | 4.970411s | 7.354382s | 0.6758x | Briev | MATCH |
| nbody_newton_accel | 1.094519s | 0.122917s | 8.9045x | C | MATCH |
| nbody_sqrt | 2.573073s | 3.475181s | 0.7404x | Briev | MATCH |
| nbody_sqrt_idio | 2.058021s | 2.121017s | 0.9702x | Briev | MATCH |
| fasta | 0.232297s | 0.296292s | 0.7840x | Briev | MATCH |
| fannkuch_redux | 0.059744s | 0.053103s | 1.1250x | C | MATCH |
| mandelbrot | 0.720932s | 0.654735s | 1.1011x | C | MATCH |
| kalman_filter_runtime | 0.473760s | 0.497499s | 0.9522x | Briev | MATCH |
| knucleotide | 0.234361s | 0.222667s | 1.0525x | C | MATCH |
| cancel_math | 0.051969s | 0.064887s | 0.8009x | Briev | MATCH |
| bit_clear |  |  |  | correctness-only | MATCH |
| queue_drain | 0.101421s | 0.080008s | 1.2676x | C | MATCH |
| queue_drain_sym | 0.033698s | 0.054772s | 0.6152x | Briev | MATCH |
| queue_drain_idio | 0.211126s | - | N/A | native | PASS |
| stack_push_pop | 0.065769s | 0.065510s | 1.0039x | C | MATCH |
| interval_step | 0.066995s | 0.065898s | 1.0166x | C | MATCH |
| telemetry_stream | 0.149654s | 0.170786s | 0.8762x | Briev | MATCH |
| pid_control | 0.357475s | 0.351853s | 1.0159x | C | MATCH |
| matrix_pipeline | 0.309761s | 0.287351s | 1.0779x | C | MATCH |
| accumulator_flush | 0.097912s | 0.148585s | 0.6589x | Briev | MATCH |
| sweep_sparse | 0.190008s | 0.183428s | 1.0358x | C | MATCH |
| sweep_mid | 0.177881s | 0.179661s | 0.9900x | Briev | MATCH |
| sweep_dense | 0.375633s | 0.384125s | 0.9778x | Briev | MATCH |
| sweep_arr | 0.377469s | 0.392493s | 0.9617x | Briev | MATCH |
| series_converge |  |  |  | correctness-only | MATCH |
| global_lifetime | 0.060517s | 0.073957s | 0.8182x | Briev | MATCH |
| deep_recursion |  |  |  | correctness-only | MATCH |
| arena_churn | 0.040166s | 0.066601s | 0.6030x | Briev | MATCH |
| linked_list | 1.860547s | 1.829064s | 1.0172x | C | MATCH |
| hash_ops | 0.999915s | 0.929847s | 1.0753x | C | MATCH |
| hash_ops_idio | 0.776919s | 0.736314s | 1.0551x | C | MATCH |
| enemy_swarm | 0.108045s | 0.122441s | 0.8824x | Briev | MATCH |
| recommender | 0.015894s | 0.017254s | 0.9211x | Briev | MATCH |
| ws_frame | 0.070115s | 0.069850s | 1.0037x | C | MATCH |
| fsm_dispatch | 0.164276s | 0.183559s | 0.8949x | Briev | MATCH |
| arena_bump | 0.388439s | 0.176018s | 2.2068x | C | MATCH |
| spsc_ring | 0.191589s | 0.086457s | 2.2159x | C | MATCH |
| bridge_glue |  |  |  | bridge | PASS |
| bridge_multi |  |  |  | bridge | PASS |

Both matrices had 41 matches and three standalone or bridge passes.
All 42 corresponding modules matched byte for byte both raw and after
opt -passes='default<O3>,verify'. The candidate includes no traversal
changes. Final gates run on the frozen index in an isolated checkout.
