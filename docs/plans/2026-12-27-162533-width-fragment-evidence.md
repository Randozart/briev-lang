# Temporary LLVM fragments and compiler work

Created 2026-12-27T16:25:33+01:00, Europe/Amsterdam. Companion to the [implementation plan](2026-12-27-160223-llvm-width-replay-and-ownership-cost.md). The baseline is the clean detached build of `8d8f2a862`. Compare the width changes against this tree. Preserve the same input, toolchain and flags.

## Runtime register

Each arm uses the [runtime harness](../../benchmarks/build_and_bench.sh) after a release build. Cells show Briev user time / C user time / ratio / correctness where applicable. No inference about runtime speed follows from the variation between runs. The compiler change targets compilation cost.

| Case | Geometry | Before | After |
|---|---|---|---|
| `ring_buffer` | BOUND=50000000 REPS=5 CAP=120s | 0.066670s / 0.070306s / 0.9482x / MATCH | 0.073274s / 0.080485s / 0.9103x / MATCH |
| `float_math` | BOUND=50000000 REPS=5 CAP=120s | 0.051625s / 0.083030s / 0.6217x / MATCH | 0.058873s / 0.097541s / 0.6035x / MATCH |
| `float_math_nonzero` | BOUND=50000000 REPS=5 CAP=120s | 0.166809s / 0.192141s / 0.8681x / MATCH | 0.175570s / 0.185504s / 0.9464x / MATCH |
| `sparse_dispatch` | BOUND=50000000 REPS=5 CAP=120s | 0.055486s / 0.052132s / 1.0643x / MATCH | 0.057448s / 0.055741s / 1.0306x / MATCH |
| `print_loop` | BOUND=50000000 REPS=5 CAP=120s | 0.030745s / 0.056470s / 0.5444x / MATCH | 0.034085s / 0.060442s / 0.5639x / MATCH |
| `nbody_newton` | BOUND=50000000 REPS=5 CAP=120s | 4.885239s / 7.426422s / 0.6578x / MATCH | 4.800030s / 7.232661s / 0.6636x / MATCH |
| `nbody_newton_accel` | BOUND=50000 ENV=[BODYCOUNT=2048] REPS=5 CAP=120s | 1.068546s / 0.117051s / 9.1288x / MATCH | 0.872487s / 0.126833s / 6.8790x / MATCH |
| `nbody_sqrt` | BOUND=50000000 REPS=5 CAP=120s | 2.544879s / 3.428010s / 0.7423x / MATCH | 2.424945s / 3.295493s / 0.7358x / MATCH |
| `nbody_sqrt_idio` | BOUND=50000000 REPS=5 CAP=120s | 2.007363s / 2.284858s / 0.8785x / MATCH | 1.886938s / 2.081250s / 0.9066x / MATCH |
| `fasta` | BOUND=50000000 REPS=5 CAP=120s | 0.226459s / 0.305765s / 0.7406x / MATCH | 0.249632s / 0.316548s / 0.7886x / MATCH |
| `fannkuch_redux` | BOUND=50000000 REPS=5 CAP=120s | 0.056324s / 0.059807s / 0.9417x / MATCH | 0.066911s / 0.060516s / 1.1056x / MATCH |
| `mandelbrot` | BOUND=50000000 REPS=5 CAP=120s | 0.769468s / 0.707864s / 1.0870x / MATCH | 0.752885s / 0.677806s / 1.1107x / MATCH |
| `kalman_filter_runtime` | BOUND=50000000 REPS=5 CAP=120s | 0.470102s / 0.492860s / 0.9538x / MATCH | 0.500738s / 0.510142s / 0.9815x / MATCH |
| `knucleotide` | BOUND=50000000 REPS=5 CAP=120s | 0.212076s / 0.221747s / 0.9563x / MATCH | 0.227603s / 0.221805s / 1.0261x / MATCH |
| `cancel_math` | BOUND=50000000 REPS=5 CAP=120s | 0.044051s / 0.058678s / 0.7507x / MATCH | 0.053185s / 0.067803s / 0.7843x / MATCH |
| `bit_clear` | WORK=fixed(BOUND ignored) REPS=5 CAP=120s CLASS=correctness-only | MATCH | MATCH |
| `queue_drain` | BOUND=50000000 REPS=5 CAP=120s | 0.087988s / 0.076519s / 1.1498x / MATCH | 0.097084s / 0.081536s / 1.1906x / MATCH |
| `queue_drain_sym` | BOUND=50000000 REPS=5 CAP=120s | 0.032129s / 0.064880s / 0.4952x / MATCH | 0.034099s / 0.056292s / 0.6057x / MATCH |
| `queue_drain_idio` | BOUND=50000000 REPS=5 CAP=120s C_REF=native-only | 0.198958s / - / N/A / PASS | 0.214404s / - / N/A / PASS |
| `stack_push_pop` | BOUND=50000000 REPS=5 CAP=120s | 0.067167s / 0.062181s / 1.0801x / MATCH | 0.062275s / 0.062862s / 0.9906x / MATCH |
| `interval_step` | BOUND=50000000 REPS=5 CAP=120s | 0.058572s / 0.060230s / 0.9724x / MATCH | 0.067787s / 0.066471s / 1.0197x / MATCH |
| `telemetry_stream` | BOUND=50000000 REPS=5 CAP=120s | 0.154763s / 0.187998s / 0.8232x / MATCH | 0.164457s / 0.168805s / 0.9742x / MATCH |
| `pid_control` | BOUND=50000000 REPS=5 CAP=120s | 0.357712s / 0.347367s / 1.0297x / MATCH | 0.357747s / 0.351122s / 1.0188x / MATCH |
| `matrix_pipeline` | BOUND=50000000 REPS=5 CAP=120s | 0.296965s / 0.276030s / 1.0758x / MATCH | 0.302768s / 0.282952s / 1.0700x / MATCH |
| `accumulator_flush` | BOUND=50000000 REPS=5 CAP=120s | 0.102548s / 0.159919s / 0.6412x / MATCH | 0.096033s / 0.144446s / 0.6648x / MATCH |
| `sweep_sparse` | BOUND=50000000 REPS=5 CAP=120s | 0.183943s / 0.173138s / 1.0624x / MATCH | 0.195785s / 0.183144s / 1.0690x / MATCH |
| `sweep_mid` | BOUND=50000000 REPS=5 CAP=120s | 0.180686s / 0.184889s / 0.9772x / MATCH | 0.180241s / 0.187359s / 0.9620x / MATCH |
| `sweep_dense` | BOUND=50000000 REPS=5 CAP=120s | 0.363838s / 0.382120s / 0.9521x / MATCH | 0.371613s / 0.387931s / 0.9579x / MATCH |
| `sweep_arr` | BOUND=50000000 REPS=5 CAP=120s | 0.366961s / 0.379216s / 0.9676x / MATCH | 0.374696s / 0.390980s / 0.9583x / MATCH |
| `series_converge` | BOUND=50000000 REPS=5 CAP=120s CLASS=correctness-only | MATCH | MATCH |
| `global_lifetime` | BOUND=50000000 REPS=5 CAP=120s | 0.070321s / 0.080948s / 0.8687x / MATCH | 0.069056s / 0.079898s / 0.8643x / MATCH |
| `deep_recursion` | BOUND=50000000 REPS=5 CAP=120s CLASS=correctness-only | MATCH | MATCH |
| `arena_churn` | BOUND=50000000 REPS=5 CAP=120s | 0.042563s / 0.068155s / 0.6245x / MATCH | 0.040665s / 0.067652s / 0.6010x / MATCH |
| `linked_list` | BOUND=50000000 REPS=5 CAP=120s | 2.179984s / 1.998921s / 1.0905x / MATCH | 1.819167s / 1.816391s / 1.0015x / MATCH |
| `hash_ops` | BOUND=50000000 REPS=5 CAP=120s | 0.935192s / 0.897593s / 1.0418x / MATCH | 0.768201s / 0.688540s / 1.1156x / MATCH |
| `hash_ops_idio` | BOUND=50000000 REPS=5 CAP=120s | 0.724285s / 0.691087s / 1.0480x / MATCH | 0.659405s / 0.637677s / 1.0340x / MATCH |
| `enemy_swarm` | BOUND=50000000 REPS=5 CAP=120s | 0.105095s / 0.117773s / 0.8923x / MATCH | 0.113972s / 0.132116s / 0.8626x / MATCH |
| `recommender` | WORK=fixed(BOUND ignored) REPS=5 CAP=120s | 0.014094s / 0.013172s / 1.0699x / MATCH | 0.014623s / 0.015357s / 0.9522x / MATCH |
| `ws_frame` | WORK=fixed(BOUND ignored) REPS=5 CAP=120s | 0.060730s / 0.061617s / 0.9856x / MATCH | 0.064962s / 0.064635s / 1.0050x / MATCH |
| `fsm_dispatch` | BOUND=50000000 REPS=5 CAP=120s | 0.160230s / 0.171502s / 0.9342x / MATCH | 0.168778s / 0.172616s / 0.9777x / MATCH |
| `arena_bump` | BOUND=50000000 REPS=5 CAP=120s | 0.369103s / 0.168626s / 2.1888x / MATCH | 0.381510s / 0.173122s / 2.2036x / MATCH |
| `spsc_ring` | BOUND=50000000 REPS=5 CAP=120s | 0.192080s / 0.086314s / 2.2253x / MATCH | 0.196680s / 0.089003s / 2.2098x / MATCH |
| `bridge_glue` | CLASS=bridge | PASS | PASS |
| `bridge_multi` | CLASS=bridge | UNAVAILABLE | UNAVAILABLE |

## 18:02 CET · Width work and evidence boundaries

Free Agnes 3.0 Flash workers proposed separating productive and unchanged ownership work, using local cursors, testing discarded output and tracking only the changed facts. Their proposals needed integration. In particular, recording new keys alone misses overwrites and nested rollback. The implementation records the first prior value of each affected register in the active fragment. A discarded match probe restores those facts. The parent of an accepted insertion resumes at its original cursor and reads the appended text in the ordinary way. The same code handles a nested fragment.

A debugger trace of the baseline caught 1,795 cursor shrinks. Of the limited stacks, 950 included arrow assignment and another 282 included match emission. The controlled source uses a function adding one to its argument, a runtime integer and repeated list insertions or match arms calling the function. Before implementation, the [work regressions](../../tests/frontend_timings.rs) failed at 2,654,447 bytes parsed for 209,661 output and 2,491,237 for 188,582 respectively. The tests require actual calls, positive work and no more than twice the output volume. A separate [backend test](../../src/backend/llvm/tests.rs) checks the fresh read against the incremental result at successive prefixes. This tests cursor equivalence with a shared line parser. LLVM verification and hand-authored expected widths supply independent controls.

| Workload | Original parsed bytes | After fragment isolation | After helper boundary |
|---|---:|---:|---:|
| Retained AssemBLOCK input | 18,999,647,004 | 2,131,522,652 | 59,136,890 |
| Two-list wasm fixture | Unmeasured | 177,176 | 54,994 |

The second trace found 72 starts at offset zero on buffers over 500,000 bytes. All were view materializers, accounting for 2,072,401,106 bytes. This exactly matches the reduction from the second change. The two-list test failed before that change at 177,176 bytes for 60,879 emitted. Start new helper contexts at the known complete prefix just before writing their header. The ordinary parser still consumes the header, keeping register namespaces independent. Applied to all three fresh-context sites including closures and definition bridges.

On AssemBLOCK the final output was 29,839,959 LLVM bytes. The single remaining shrink and 1,498 starts at zero include legitimate small buffers. The HTML matched SHA-256 `ca23315ad53d7b00b1431858a5abf7f60b5e147898acb58c54204bf90af9bd4f` and all four Chromium interactions passed. Across both emission modes, eight small sources each produced byte-identical LLVM against the baseline. llvm-as and opt O3 verification passed on all 16 comparisons. Sixteen focused tests passed. The two-list fixture also produced identical LLVM across the helper change.

## Ownership attribution

The same 2,030 roots produced 316,955,775 unions and 43,557,771 changes. Empty sources accounted for 27,490,499 unions. Unchanged unions received 13,396,996,122 of 13,708,683,564 source pages. Of 76,344,604 pending extensions, 33,882,010 had empty sources and 1,080,714 added nodes. Unchanged extensions received 2,273,052,922 of 2,298,920,892 pages. Page volume counts inputs, including clone paths. It does not measure CPU time. Attribute these pages to specific solver edges before testing delta propagation. Solver decisions and propagation are unchanged.

## Provisional paired compilation measurements

On the Xeon E5-2697A v4 host, compare the detached release baseline with the release candidate built from the same revision plus the changes in this record. Baseline SHA-256 was `cae19eaf8033fcb7f5370c4343302f5e8aaaf0074c238b901d52e2a80c78e0e7`, candidate `5c5d8a227899d97978606e55d7b42e45966709cfba098a804b8429f3f41db9ec`. Use the same retained input and resource root, a fresh output directory per invocation, ordinary shared caches and no phase logging. Python monotonic elapsed time and child peak RSS replaced the unavailable GNU time executable. Each output had to match the reference HTML before continuing.

| Pair in execution order | Baseline seconds | Candidate seconds | Baseline peak KiB | Candidate peak KiB |
|---|---:|---:|---:|---:|
| 1 · baseline first | 327.716 | 145.116 | 1205868 | 1481208 |
| 2 · candidate first | 329.039 | 142.780 | 1497584 | 1493888 |
| 3 · baseline first | 338.996 | 140.589 | 1492776 | 1493192 |
| 4 · candidate first | 339.546 | 142.537 | 1485468 | 1491312 |
| 5 · baseline first | 325.621 | 144.190 | 1347464 | 1439800 |

Median elapsed time fell from 329.04 to 142.78 seconds. The median paired saving was 186.26 seconds. No memory win is claimed. On the 64-insertion case, median elapsed time over five pairs with a fresh XDG cache location was 0.592 versus 0.449 seconds, then 0.594 versus 0.440 on immediate reuse. This does not flush operating system caches. The small case parsed 336,060 bytes instead of 15,508,652 and emitted identical LLVM.

These measurements remain provisional. Other sessions used the host, including another application build. At 17:48 CET, after three complete application pairs, local main advanced to `71020af98`, changing graphics and tensor resources. The original measured executable hashes were unchanged. The final two pairs used the same updated resource tree for both arms. Do not treat this sample as isolated timing for the merged compiler. The runtime register above predates this merge. Both arms covered 44 rows, with 43 successful and the optional Node koffi dependency unavailable for bridge_multi. Requalify the merged compiler separately.

## 18:33 CET · Combined verification

Local main advanced again to `6498e6909` while the first integration rebuild was compiling. Rebuilt the release executable again and checked freshness and SHA-256 `f19f8a916e033763d132d4431f68d2fab0072a43bc687d43f23443f069327e36`. Repeated AssemBLOCK on this executable. The parsed and emitted byte counts, ownership counters, HTML checksum and four browser outcomes all matched the candidate. Cross-target checks covered 217 programs per target. AArch64 reported zero failures. wasm32 matched the declared one failure for the physical register fixture. Its diagnostic rejects registers unavailable on that target.

Quick passed 5,046 checks, complementary conformance passed and the build retained the previous warning counts. The full combined workspace passed 5,869 tests with 26 skipped. Praetor still reports existing findings. The directory comparisons found no new diagnostics from this change. No GPU addressing changes or Kani runs were part of the width work. The next performance investigation should attribute unchanged union page volume to propagation edges. No ownership optimization is authorized by the counts alone.
