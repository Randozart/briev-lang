# RTX 3060 attention decode and output-only readback

The runner repair in the [implementation plan](../../docs/plans/2026-11-29-215210-abv-runner-parity-attention-performance.md)
shares the generated schedule. These timings compare existing kernel strategies
and a temporary readback experiment. They do not measure a shipping readback
optimization.

## Matched decode case

FP32 grouped-query decode on the RTX 3060 with the NVIDIA 620.73.04 driver.
There are 20 query heads, 5 KV heads, 4,096 KV positions and 128 elements per
head. Each arm uses the same pseudorandom seed and fixed Q, K and V inputs.
The hand-written reference is the checked-in FP32 flash-decode gate. A timed
warm step pushes Q, executes the schedule and pulls the result. Initialization
and first execution are timed separately. The warm timings comprise two
interleaved sets of 40 steps per arm after five warm-up steps per process.

Every arm reproduced all 2,560 outputs within the 2e-5 absolute tolerance
against the same independent double-precision calculation. Max absolute
errors were 4.03e-8 for the chain, 4.49e-9 for the Briev composite and
4.51e-9 for the hand-written reference. The temporary driver variant changed
one transfer in the checked runtime and kept the generated kernels intact.
The full CUDA path copies the roughly 21 MB GPU projection. The experiment
copies the 10 KiB output span instead. The probe reads back only the final
result in all timed arms, including the three-node chain.

| Arm | Full projection, p50 across runs | Output span, p50 across runs | Output span, p90 across runs |
|---|---:|---:|---:|
| Briev three-node attention | 6.44–8.71 ms | 4.69–4.78 ms | 4.80–4.89 ms |
| Briev one-node composite | 4.26–6.58 ms | 2.35–2.45 ms | 2.56–2.72 ms |
| Hand-written FP32 PTX | 3.87–4.49 ms | 2.55–2.92 ms | 2.78–3.97 ms |

Process-level timings varied. The range A/B identifies a repeatable cost on
this workload. The fused arm was competitive with this specific hand-written
reference. Establishing a reliable lead requires longer interleaved trials at
controlled clocks and a matched comparison with a tuned vendor or library
kernel. Cold first-step costs varied from about 37 to 60 ms, in addition to
roughly 181–359 ms of initialization in this A/B. These are process timings
on this machine, not latency guarantees.

A follow-up with a changing Q on each step verified all 2,560 results for
the final query. It showed the same timing variability. Full-readback
medians were 4.29 and 4.53 ms, and output-only medians were 2.42 and
4.64 ms. Host submission was below 0.24 ms in all four runs. Most elapsed
time fell in the synchronized pull, which includes queued GPU work as
well as the copy. These measurements do not assign all of that time to
the transfer.

## Independent workload

A separate 1,024-row dot program with 4,096 elements per row produced all
1,024 expected results exactly. The same temporary CUDA change copied a
4 KiB output span in place of the full projection. Interleaved warm medians
were 5.20 and 8.54 ms for full readback and 3.95 and 4.40 ms for output-only.
The tails varied substantially. This supports testing the mechanism on
more workloads and devices before making it the default.

## Implication for a production implementation

Derive copy ranges from the existing exported field descriptors and preserve
aliasing, current-state visibility, image handling, and synchronization.
Check range bounds and driver failures. Keep the full-copy implementation for
drivers without a range operation. Recheck exact outputs and compare cold and
warm timings with the emitted production runner before promoting it.

Local inputs, the harness generator, probe driver source and measurements
are retained under `target/abv-decode-race/`.

## Clean pre-change runtime baseline

A separate clean build at `b9a86cdbf097739a312cf3cabcfb268919ab0969` ran
`bash benchmarks/build_and_bench.sh --runtime`. This is the repository-wide
baseline inventory. Three pre-change build failures caused a nonzero
suite result. The complete log is in `target/abv-decode-race/briev-gpu-race-baseline-runtime.log`.
This round changes runner correctness, and its experimental GPU timings
are the matched comparisons above.

| Benchmark | Briev | C | Ratio | Verdict |
|---|---:|---:|---:|---|
| `ring_buffer` | BUILD-FAIL | — | — | SKIP |
| `float_math` | 0.0426s | 0.0458s | 0.93x | MATCH |
| `float_math_nonzero` | 0.1421s | 0.1381s | 1.03x | MATCH |
| `sparse_dispatch` | 0.0451s | 0.0403s | 1.12x | MATCH |
| `print_loop` | 0.0276s | 0.0462s | 0.60x | MATCH |
| `nbody_newton` | 12.7993s | 6.1081s | 2.10x | MATCH |
| `nbody_newton_accel` | 1.2688s | 0.0913s | 13.90x | MATCH |
| `nbody_sqrt` | 2.6611s | 2.3885s | 1.11x | MATCH |
| `nbody_sqrt_idio` | 2.9980s | 2.5538s | 1.17x | MATCH |
| `fasta` | 0.1966s | 0.2554s | 0.77x | MATCH |
| `fannkuch_redux` | 0.0476s | 0.0476s | 1.00x | MATCH |
| `mandelbrot` | 0.6112s | 0.5687s | 1.07x | MATCH |
| `kalman_filter_runtime` | 0.4017s | 0.1434s | 2.80x | MATCH |
| `knucleotide` | 0.1827s | 0.1871s | 0.98x | MATCH |
| `cancel_math` | 0.0412s | 0.0507s | 0.81x | MATCH |
| `bit_clear` | 0.0001s | 0.0003s | 0.33x | MATCH |
| `queue_drain` | 0.0261s | 0.0452s | 0.58x | MATCH |
| `queue_drain_sym` | 0.0256s | 0.0447s | 0.57x | MATCH |
| `queue_drain_idio` | 0.0008s | 0.0464s | 0.02x | MATCH |
| `stack_push_pop` | 0.0206s | 0.0411s | 0.50x | MATCH |
| `interval_step` | 0.0519s | 0.0529s | 0.98x | MATCH |
| `telemetry_stream` | 0.1322s | 0.1223s | 1.08x | MATCH |
| `pid_control` | 0.3133s | 0.3069s | 1.02x | MATCH |
| `matrix_pipeline` | 0.2449s | 0.4611s | 0.53x | MATCH |
| `accumulator_flush` | 0.0811s | 0.1109s | 0.73x | MATCH |
| `sweep_sparse` | 0.1520s | 0.1306s | 1.16x | MATCH |
| `sweep_mid` | 0.1428s | 0.2797s | 0.51x | MATCH |
| `sweep_dense` | 0.3006s | 0.3498s | 0.86x | MATCH |
| `sweep_arr` | 0.3046s | 0.3590s | 0.85x | MATCH |
| `series_converge` | 0.0005s | 0.0003s | 1.67x | MATCH |
| `global_lifetime` | BUILD-FAIL | — | — | SKIP |
| `deep_recursion` | 0.0002s | 0.0003s | 0.67x | MATCH |
| `arena_churn` | 0.0340s | 0.0585s | 0.58x | MATCH |
| `linked_list` | 0.8404s | 1.6001s | 0.53x | MATCH |
| `hash_ops` | BUILD-FAIL | — | — | SKIP |
| `hash_ops_idio` | 1.6801s | 0.6131s | 2.74x | MATCH |
| `enemy_swarm` | 0.0896s | 0.1051s | 0.85x | MATCH |
| `recommender` | 0.0149s | 0.0133s | 1.12x | MATCH |
| `ws_frame` | 0.0132s | 0.0128s | 1.03x | MATCH |
| `fsm_dispatch` | 0.1314s | 0.1506s | 0.87x | MATCH |
| `arena_bump` | 0.3176s | 0.0490s | 6.48x | MATCH |
| `spsc_ring` | 0.1511s | 0.0713s | 2.12x | MATCH |
| `bridge_glue` | done | — | — | MATCH |
| `bridge_multi` | done | — | — | PASS |
