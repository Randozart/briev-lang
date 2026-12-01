# Recorded Vulkan commands versus CUDA Graph replay

A single Vulkan command buffer replayed the three-node Briev reactor
with changing inputs. Reuse cut warm p50 by 24% at 4,096 elements and
left the 65,536-element median effectively unchanged. CUDA Graph replay
had a lower p50 in every paired trial at both sizes.
[Experiment plan](../../docs/plans/2026-11-30-101451-vulkan-replay-cuda-graph.md)

## Reproduce

Use a release `brievc`, a Vulkan driver and loader, Vulkan development
headers, a C compiler, Python 3 and SPIR-V Tools with
`--trim-capabilities`. The Vulkan fixture requires Vulkan 1.3 with
`shaderInt64` and 256 workgroup invocations. CUDA comparison requires
an NVIDIA driver with Graph capture and `nvidia-smi`. The benchmark
resolves the driver API at runtime and uses no CUDA SDK headers.

```sh
cargo build --release --locked --bin brievc
python3 benchmarks/gpu/reactor_batch.py --list
python3 benchmarks/gpu/reactor_batch.py --device "<UUID>" --cuda --elements 4096 --output target/replay-4096
python3 benchmarks/gpu/reactor_batch.py --device "<UUID>" --cuda --elements 65536 --output target/replay-65536
```

Choose the UUID printed by `--list`. Omit `--cuda` for the Vulkan-only
experiment. The default disables device timestamp queries for host
latency measurements. Add `--timestamps` for an instrumented Vulkan
diagnostic. The launcher writes raw trials and hashes to its output
directory. [Launcher](../gpu/reactor_batch.py)

## Paired measurements

One NVIDIA RTX 3060 at PCI `03:00.0`, driver 620.73.04, default clocks,
UUID `c00ac391-7cb7-eac6-47b0-e42fa5dbcbff`. The CUDA trace endpoints
queried the hardware UUID and matched it to the Vulkan device. Each
arm took 64 timed samples after eight warmups in each of ten rotated
and reversed process rounds. Each cell is the median of the per-process
percentile.

| Execution | 4,096 p50 | 4,096 p95 | 65,536 p50 | 65,536 p95 |
|---|---:|---:|---:|---:|
| Vulkan split with eager copies | 113.6 µs | 123.5 µs | 257.4 µs | 306.8 µs |
| Vulkan split with final copy | 96.8 µs | 107.8 µs | 187.6 µs | 244.9 µs |
| Vulkan batch recorded per call | 43.5 µs | 50.5 µs | 155.4 µs | 200.3 µs |
| **Vulkan replay** | **33.2 µs** | **35.7 µs** | **155.3 µs** | **191.2 µs** |
| Current Briev CUDA | 48.1 µs | 52.1 µs | 144.7 µs | 160.1 µs |
| Current Briev CUDA with async setting | 47.8 µs | 52.0 µs | 145.8 µs | 153.4 µs |
| CUDA stream, matched asynchronous transfers | 15.9 µs | 20.6 µs | 97.9 µs | 101.4 µs |
| **CUDA Graph replay** | **19.5 µs** | **20.4 µs** | **93.1 µs** | **97.7 µs** |

Vulkan replay was 1.70× and 1.67× the CUDA Graph p50 at the two sizes.
The direct CUDA stream had the lowest p50 at 4,096 elements. Its
matched graph had a modest p50 advantage at 65,536.

| Recorded arm | Setup at 4,096 | Prepare | First call | Setup at 65,536 | Prepare | First call |
|---|---:|---:|---:|---:|---:|---:|
| Vulkan replay | 160.8 ms | 381.0 µs | 98.0 µs | 162.2 ms | 392.0 µs | 288.3 µs |
| CUDA Graph | 121.3 ms | 193.6 µs | 31.7 µs | 121.4 ms | 201.7 µs | 191.2 µs |

Setup covers context, resources and pipeline creation or PTX JIT.
Prepare records or captures and instantiates once. First call includes
the first submission with input and output copies. Warm time includes
CPU staging, the two device transfers, three dispatches, completion
and publication into the caller's array. The replay arms each transfer
16 KiB in and 16 KiB out at 4,096 elements, and 256 KiB each way at
65,536. Input generation and the CPU oracle stay outside the timer.

The Vulkan arms use the same shaders, cached coherent staging, and
fixed physical projection. The replay arm recorded once and submitted
72 times per process. The CUDA arms using direct asynchronous operations
share a primary context strategy, pinned buffers, the same emitted PTX,
transfer sizes and one completion wait per call. The graph contains
three kernel nodes and two copy nodes, and it also launched 72 times
from one capture. [Vulkan command-buffer lifecycle](https://docs.vulkan.org/spec/latest/chapters/cmdbuffers.html) · [CUDA Graph API](https://docs.nvidia.com/cuda/cuda-driver-api/cuda_driver_api/group__CUDA__GRAPH.html)

The current-runtime CUDA controls use legacy allocation and dispatch.
Its async setting still waits inside each kernel launch. The matched
modern stream control distinguishes the effect of graph capture from
the benefit of moving the waits and copies out of the launch loop.
[Runtime bug record](../../BUGS.md#2026-11-30--the-cuda-async-launch-branch-still-waits-for-its-stream-open)

## Correctness and scope

Every warmup and timed result passed an independent elementwise CPU
oracle with changing inputs. Both Vulkan and CUDA replay rejected a
recording with the first producer deliberately omitted. The
258-element partial workgroup passed on both APIs. The Vulkan-only
path also passed with timestamp queries enabled.

The experiment covers one fixed legal trace with stable descriptors,
sizes and buffer addresses. Each call finishes before those addresses
are used for the next input. This changes the benchmark only.
Production scheduling and device runtime code are unchanged.
The raw evidence is under `target/vulkan-graph-replay/`.

## Verification and native continuity

Debug build, 4,190 quick checks, and the complementary conformance sweep
passed. Praetor reported zero unproven diagnostics in the benchmark
directory. The release native runtime harness recorded 41 matching
or passing cases before and after the experiment, with the same three
baseline build failures (`ring_buffer`, `global_lifetime`, and
`hash_ops`). The after run used a separate CPU affinity from the compiler
test gates. These native numbers record coverage under different host
load. The paired GPU runs above finished before those gates started.

<details>
<summary>All 44 native baseline and after readings</summary>

| Benchmark | Before Briev | Before C | Before ratio | After Briev | After C | After ratio | Verdict |
|---|---:|---:|---:|---:|---:|---:|---|
| ring_buffer | BUILD-FAIL | — | — | BUILD-FAIL | — | — | SKIP |
| float_math | 0.0476s | 0.0468s | 1.02x | 0.0444s | 0.0441s | 1.01x | MATCH |
| float_math_nonzero | 0.1470s | 0.1439s | 1.02x | 0.1433s | 0.1383s | 1.04x | MATCH |
| sparse_dispatch | 0.0466s | 0.0428s | 1.09x | 0.0470s | 0.0444s | 1.06x | MATCH |
| print_loop | 0.0282s | 0.0511s | 0.55x | 0.0244s | 0.0460s | 0.53x | MATCH |
| nbody_newton | 10.2328s | 5.3586s | 1.91x | 10.4044s | 5.3783s | 1.93x | MATCH |
| nbody_newton_accel | 1.0225s | 0.0738s | 13.86x | 1.0269s | 0.0962s | 10.67x | MATCH |
| nbody_sqrt | 2.5456s | 2.3031s | 1.11x | 2.5345s | 2.3021s | 1.10x | MATCH |
| nbody_sqrt_idio | 2.8700s | 2.5346s | 1.13x | 2.9975s | 2.5526s | 1.17x | MATCH |
| fasta | 0.2056s | 0.2525s | 0.81x | 0.1972s | 0.2548s | 0.77x | MATCH |
| fannkuch_redux | 0.0488s | 0.0493s | 0.99x | 0.0484s | 0.0454s | 1.07x | MATCH |
| mandelbrot | 0.5748s | 0.5441s | 1.06x | 0.5990s | 0.5633s | 1.06x | MATCH |
| kalman_filter_runtime | 0.3882s | 0.1464s | 2.65x | 0.3930s | 0.1419s | 2.77x | MATCH |
| knucleotide | 0.1857s | 0.1801s | 1.03x | 0.1793s | 0.1780s | 1.01x | MATCH |
| cancel_math | 0.0419s | 0.0546s | 0.77x | 0.0387s | 0.0497s | 0.78x | MATCH |
| bit_clear | 0.0003s | 0.0001s | 3.00x | 0.0001s | 0.0004s | 0.25x | MATCH |
| queue_drain | 0.0280s | 0.0463s | 0.60x | 0.0268s | 0.0422s | 0.64x | MATCH |
| queue_drain_sym | 0.0292s | 0.0457s | 0.64x | 0.0248s | 0.0415s | 0.60x | MATCH |
| queue_drain_idio | 0.0009s | 0.0449s | 0.02x | 0.0007s | 0.0444s | 0.02x | MATCH |
| stack_push_pop | 0.0185s | 0.0440s | 0.42x | 0.0194s | 0.0411s | 0.47x | MATCH |
| interval_step | 0.0527s | 0.0495s | 1.06x | 0.0494s | 0.0521s | 0.95x | MATCH |
| telemetry_stream | 0.1295s | 0.1262s | 1.03x | 0.1294s | 0.1197s | 1.08x | MATCH |
| pid_control | 0.3036s | 0.3015s | 1.01x | 0.3020s | 0.2935s | 1.03x | MATCH |
| matrix_pipeline | 0.2496s | 0.4559s | 0.55x | 0.2441s | 0.4641s | 0.53x | MATCH |
| accumulator_flush | 0.0758s | 0.1146s | 0.66x | 0.0748s | 0.1111s | 0.67x | MATCH |
| sweep_sparse | 0.1535s | 0.1291s | 1.19x | 0.1522s | 0.1275s | 1.19x | MATCH |
| sweep_mid | 0.1405s | 0.2785s | 0.50x | 0.1369s | 0.2750s | 0.50x | MATCH |
| sweep_dense | 0.3050s | 0.3529s | 0.86x | 0.3006s | 0.3481s | 0.86x | MATCH |
| sweep_arr | 0.3055s | 0.3594s | 0.85x | 0.3010s | 0.3552s | 0.85x | MATCH |
| series_converge | 0.0005s | 0.0002s | 2.50x | 0.0003s | 0.0004s | 0.75x | MATCH |
| global_lifetime | BUILD-FAIL | — | — | BUILD-FAIL | — | — | SKIP |
| deep_recursion | 0.0004s | 0.0004s | 1.00x | 0.0002s | 0.0003s | 0.67x | MATCH |
| arena_churn | 0.0373s | 0.0614s | 0.61x | 0.0336s | 0.0525s | 0.64x | MATCH |
| linked_list | 0.8142s | 1.5289s | 0.53x | 0.7872s | 1.4963s | 0.53x | MATCH |
| hash_ops | BUILD-FAIL | — | — | BUILD-FAIL | — | — | SKIP |
| hash_ops_idio | 1.5906s | 0.5967s | 2.67x | 1.5930s | 0.5969s | 2.67x | MATCH |
| enemy_swarm | 0.0918s | 0.1054s | 0.87x | 0.0832s | 0.0980s | 0.85x | MATCH |
| recommender | 0.0121s | 0.0106s | 1.14x | 0.0118s | 0.0116s | 1.02x | MATCH |
| ws_frame | 0.0143s | 0.0112s | 1.28x | 0.0123s | 0.0101s | 1.22x | MATCH |
| fsm_dispatch | 0.1314s | 0.1442s | 0.91x | 0.1221s | 0.1372s | 0.89x | MATCH |
| arena_bump | 0.2914s | 0.0490s | 5.95x | 0.2860s | 0.0429s | 6.67x | MATCH |
| spsc_ring | 0.1544s | 0.0683s | 2.26x | 0.1480s | 0.0642s | 2.31x | MATCH |
| bridge_glue | done | — | — | done | — | — | MATCH |
| bridge_multi | done | — | — | done | — | — | PASS |

</details>
