# CUDA written-field readback on RTX 3060

The [readback plan](../../docs/plans/2026-11-29-221726-cuda-written-field-readback.md)
follows the [initial transfer experiment](2026-11-29-abv-decode-readback.md).
The new runtime derives transfer ranges from the written arrays. Ordinary
generated runners get the per-node write set from the compiler. Kernels with
uncertain write effects retain conservative staging.

## Device result

One RTX 3060, NVIDIA driver 620.73.04, with default graphics clocks. The
same compiled runner and device images served both arms. The full-copy
control disables the optional range callback, keeping the same correct
write set and host scatter. Fifteen emitted image arrays (SPIR-V, OpenCL
and CUDA) matched the corresponding baseline bytes.

Attention uses FP32 grouped-query decode with 20 query heads, 5 KV heads,
4,096 positions and width 128. The row dot has 1,024 rows of 4,096 elements.
Both arms upload and dispatch the same inputs. A timed step includes input
update, dispatch and synchronized readback. Each cell is the median of eight
process percentiles, measured over 40 warm steps per process after five
warmups, with the full-first versus range-first order alternated.

| Replay | Full p50 | Ranged p50 | Full p90 | Ranged p90 |
|---|---:|---:|---:|---:|
| Three-node Briev attention, all kernel readbacks | 8,776 µs | 3,747 µs | 9,979 µs | 4,061 µs |
| Three-node Briev attention, final result readback | 5,274 µs | 3,601 µs | 5,762 µs | 3,814 µs |
| One-node Briev attention | 1,816 µs | 190 µs | 1,859 µs | 207 µs |
| Hand-written FP32 PTX | 1,827 µs | 140 µs | 1,845 µs | 144 µs |
| Briev row dot | 1,372 µs | 80 µs | 1,626 µs | 85 µs |

The table uses asynchronous dispatch. On the synchronous path, the
three-node all-readback p50 went from 9,284 to 3,711 µs, the fused p50 from
1,812 to 190 µs and row dot from 1,592 to 96 µs. Process tails varied. The
synchronous fused ranged p90 was 1,464 µs. This is a warm resident
measurement. Context creation and first dispatch are recorded separately.

The transfer audit observed 650 KiB over three pulls in the three-node
all-readback arm, against 61.9 MiB for three full projections. The fused
kernel pulled 330 KiB including its declared scratch, against a 20.3 MiB
projection. The dot pulled 4 KiB from a 16.0 MiB projection. For the
hand-written reference, the replay marks the Q/K/V input buffers read-only.
The reference is still faster with ranged readback enabled on both arms.

Every timing process checked all 2,560 attention outputs against an
independent double-precision CPU oracle or all 1,024 row-dot outputs
exactly. Maximum attention absolute errors were 4.03e-8 for the chain,
4.49e-9 for the fused composite and 4.50e-9 for the hand-written reference.
A changing-input run checked all outputs on eight successive queries
for each Briev attention runner and verified the host query bytes remained
unchanged. The transfer audit also exercised full-copy fallback, an empty
read set, and an out-of-bounds request. An injected transfer failure
returned failure with the host output unchanged. A retry passed the oracle.

The timing harnesses, generated runners and logs are retained locally under
`target/abv-readback/generated/`. The optional async dispatch mode was
enabled with `BRIEV_ACCEL_ASYNC=1`.

Six additional interleaved trials on the second RTX 3060 gave 9,129 to
3,700 µs for three-node attention, 1,862 to 215 µs for fused attention,
and 1,365 to 76 µs for row dot. These timings use the same artifacts and
oracle. The hand-written reference reached 135 µs on that card. An
endpoint-only diagnostic pulled the same 10 KiB as the reference and
put the Briev composite at 130 µs there. It excludes the declared scratch
from the benchmark's observations. Higher process variance on the first
card leaves a reliable lead unconfirmed.

## Correctness checks

Vulkan runner parity passed, and the two attention replays and row-dot
replay passed their numeric oracles on Vulkan. The authored PTX copy
gate reproduced its stale-offset failure on both the baseline and
candidate. A temporary fixture using the emitted offsets passed on CUDA
and Vulkan. The guarded CUDA integer fixture now preserves the unfired
node's array. The enabled kernel's numeric discrepancy remains open.
See the [bug log](../../BUGS.md) for the two existing discrepancies.

The range test checked exact byte coverage across 262,144 combinations of
three field offsets, lengths and write flags. Kani attempts reached their
limits in the standard-library sort. They produced no proof result.

The quick gate passed 4,190 tests, and its complementary compiler
conformance test passed. The complete IR determinism corpus passed all
13 comparisons. Clang 23.1.5 passed all three matrix workloads with the
retained local input fixture. Praetor reported the same 2,061 Rust
diagnostics on the baseline and candidate, with zero new findings.

## Native runtime comparison

Both revisions were built with `cargo build --release --locked` and run
through `bash benchmarks/build_and_bench.sh --runtime`. The baseline is
`0a603ae593feff32574ad26475481986d426543f`. Both suites finished all 44
rows, with 41 matching or passing and the same three build failures
(`ring_buffer`, `global_lifetime`, and `hash_ops`). The logs are under
`target/abv-readback/`. These are suite coverage and correctness checks.
The timing claims above use the separate paired RTX 3060 replay.

| Workload | Baseline Briev | Baseline C | Baseline ratio | Candidate Briev | Candidate C | Candidate ratio | Baseline / candidate verdict |
|---|---:|---:|---:|---:|---:|---:|---|
| `ring_buffer` | BUILD-FAIL | — | — | BUILD-FAIL | — | — | SKIP / SKIP |
| `float_math` | 0.0429s | 0.0467s | 0.92x | 0.0437s | 0.0490s | 0.89x | MATCH / MATCH |
| `float_math_nonzero` | 0.1462s | 0.1393s | 1.05x | 0.1433s | 0.1405s | 1.02x | MATCH / MATCH |
| `sparse_dispatch` | 0.0527s | 0.0432s | 1.22x | 0.0527s | 0.0483s | 1.09x | MATCH / MATCH |
| `print_loop` | 0.0270s | 0.0509s | 0.53x | 0.0248s | 0.0471s | 0.53x | MATCH / MATCH |
| `nbody_newton` | 11.1071s | 5.6201s | 1.98x | 10.6381s | 5.4420s | 1.95x | MATCH / MATCH |
| `nbody_newton_accel` | 1.5422s | 0.1119s | 13.78x | 1.2202s | 0.0778s | 15.68x | MATCH / MATCH |
| `nbody_sqrt` | 3.5983s | 3.0593s | 1.18x | 2.6039s | 2.3164s | 1.12x | MATCH / MATCH |
| `nbody_sqrt_idio` | 3.9951s | 3.2609s | 1.23x | 3.0114s | 2.5789s | 1.17x | MATCH / MATCH |
| `fasta` | 0.1932s | 0.3099s | 0.62x | 0.2056s | 0.2594s | 0.79x | MATCH / MATCH |
| `fannkuch_redux` | 0.0830s | 0.0774s | 1.07x | 0.0509s | 0.0472s | 1.08x | MATCH / MATCH |
| `mandelbrot` | 0.7376s | 0.6687s | 1.10x | 0.6071s | 0.5672s | 1.07x | MATCH / MATCH |
| `kalman_filter_runtime` | 0.4845s | 0.1578s | 3.07x | 0.4027s | 0.1499s | 2.69x | MATCH / MATCH |
| `knucleotide` | 0.1991s | 0.2098s | 0.95x | 0.1837s | 0.1831s | 1.00x | MATCH / MATCH |
| `cancel_math` | 0.0659s | 0.0757s | 0.87x | 0.0439s | 0.0501s | 0.88x | MATCH / MATCH |
| `bit_clear` | 0.0002s | 0.0005s | 0.40x | 0.0003s | 0.0002s | 1.50x | MATCH / MATCH |
| `queue_drain` | 0.0352s | 0.0743s | 0.47x | 0.0295s | 0.0425s | 0.69x | MATCH / MATCH |
| `queue_drain_sym` | 0.0373s | 0.0724s | 0.52x | 0.0263s | 0.0434s | 0.61x | MATCH / MATCH |
| `queue_drain_idio` | 0.0005s | 0.0693s | 0.01x | 0.0005s | 0.0441s | 0.01x | MATCH / MATCH |
| `stack_push_pop` | 0.0373s | 0.0759s | 0.49x | 0.0224s | 0.0440s | 0.51x | MATCH / MATCH |
| `interval_step` | 0.0755s | 0.0763s | 0.99x | 0.0540s | 0.0533s | 1.01x | MATCH / MATCH |
| `telemetry_stream` | 0.1386s | 0.1870s | 0.74x | 0.1340s | 0.1232s | 1.09x | MATCH / MATCH |
| `pid_control` | 0.3036s | 0.3006s | 1.01x | 0.3103s | 0.3004s | 1.03x | MATCH / MATCH |
| `matrix_pipeline` | 0.2425s | 0.5474s | 0.44x | 0.2478s | 0.4599s | 0.54x | MATCH / MATCH |
| `accumulator_flush` | 0.1301s | 0.1901s | 0.68x | 0.0764s | 0.1115s | 0.69x | MATCH / MATCH |
| `sweep_sparse` | 0.1564s | 0.1363s | 1.15x | 0.1563s | 0.1359s | 1.15x | MATCH / MATCH |
| `sweep_mid` | 0.1639s | 0.2782s | 0.59x | 0.1432s | 0.2814s | 0.51x | MATCH / MATCH |
| `sweep_dense` | 0.2947s | 0.3579s | 0.82x | 0.3052s | 0.3522s | 0.87x | MATCH / MATCH |
| `sweep_arr` | 0.3001s | 0.3512s | 0.85x | 0.3062s | 0.3598s | 0.85x | MATCH / MATCH |
| `series_converge` | 0.0007s | 0.0002s | 3.50x | 0.0004s | 0.0004s | 1.00x | MATCH / MATCH |
| `global_lifetime` | BUILD-FAIL | — | — | BUILD-FAIL | — | — | SKIP / SKIP |
| `deep_recursion` | 0.0003s | 0.0003s | 1.00x | 0.0001s | 0.0003s | 0.33x | MATCH / MATCH |
| `arena_churn` | 0.0520s | 0.0728s | 0.71x | 0.0367s | 0.0583s | 0.63x | MATCH / MATCH |
| `linked_list` | 1.2724s | 2.6258s | 0.48x | 0.8159s | 1.5553s | 0.52x | MATCH / MATCH |
| `hash_ops` | BUILD-FAIL | — | — | BUILD-FAIL | — | — | SKIP / SKIP |
| `hash_ops_idio` | 2.7438s | 0.9125s | 3.01x | 1.6222s | 0.6157s | 2.63x | MATCH / MATCH |
| `enemy_swarm` | 0.1504s | 0.1857s | 0.81x | 0.0910s | 0.1082s | 0.84x | MATCH / MATCH |
| `recommender` | 0.0124s | 0.0111s | 1.12x | 0.0125s | 0.0125s | 1.00x | MATCH / MATCH |
| `ws_frame` | 0.0177s | 0.0147s | 1.20x | 0.0156s | 0.0122s | 1.28x | MATCH / MATCH |
| `fsm_dispatch` | 0.2137s | 0.2528s | 0.85x | 0.1336s | 0.1543s | 0.87x | MATCH / MATCH |
| `arena_bump` | 0.3292s | 0.0618s | 5.33x | 0.3042s | 0.0485s | 6.27x | MATCH / MATCH |
| `spsc_ring` | 0.2635s | 0.1266s | 2.08x | 0.1530s | 0.0667s | 2.29x | MATCH / MATCH |
| `bridge_glue` | done | — | — | done | — | — | MATCH / MATCH |
| `bridge_multi` | done | — | — | done | — | — | PASS / PASS |
