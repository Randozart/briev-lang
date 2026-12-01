# Vulkan reactor batching on an RTX 3060

Batching three Briev dispatches and deferring scratch readback cut median
Vulkan latency by 54% at 4,096 elements and 35% at 65,536 elements.
The best Vulkan arm remained slower than both current Briev CUDA arms
on the same device. [Experiment plan](../../docs/plans/2026-11-30-094459-vulkan-reactor-batch-experiment.md)

## Run it on Linux

Build the release compiler and install the Vulkan loader, Vulkan development
headers, a hardware Vulkan driver, a C compiler, Python 3, and SPIR-V Tools
with `--trim-capabilities`. The compiled fixture requires Vulkan 1.3,
`shaderInt64`, and a workgroup of 256 invocations. Listing works before
the capability check so it can show why a device cannot run the fixture.

```sh
cargo build --release --locked --bin brievc
python3 benchmarks/gpu/reactor_batch.py --list
python3 benchmarks/gpu/reactor_batch.py --device <UUID>
```

Replace `<UUID>` with the UUID printed for the Intel, AMD, or NVIDIA GPU you
want to test. The Vulkan-only command needs no CUDA SDK, CUDA device or
NVIDIA tools. Add `--cuda` on NVIDIA to measure both current Briev CUDA
controls on that UUID. This option uses `nvidia-smi` to verify the UUID and
restricts CUDA to the matching device. Use `--elements 4096` for the
smaller shape, or `--coherent-first` to compare staging memory choices.
Use even element counts. The 258-element partial-workgroup control
passed. Odd counts currently hit a
[projection alignment issue](../../BUGS.md#2026-11-30--odd-float32-array-lengths-misalign-fields-in-spir-v-projections-open).
The launcher records the chosen device, available FP16 and FP64 features,
subgroup size, cooperative-matrix extension presence, memory flags and
artifact hashes. Individual logs and `results.json` go under
`target/vulkan-reactor-batch/run` unless `--output` is supplied.

## Warm call latency

One RTX 3060 at PCI `03:00.0`, NVIDIA driver 620.73.04, default clocks,
Vulkan UUID `c00ac391-7cb7-eac6-47b0-e42fa5dbcbff`. Each value is the
median of ten process percentiles, with 64 changing inputs per process
after eight warmups. Process order rotates and reverses between rounds.
Wall time includes input staging, transfer, dispatch, synchronization,
final readback and output publication. Input generation and oracle
checks are outside the timer.

| Execution | 4,096 p50 | 4,096 p95 | 65,536 p50 | 65,536 p95 |
|---|---:|---:|---:|---:|
| Vulkan split, eager copies | 128.8 µs | 138.8 µs | 292.2 µs | 343.1 µs |
| Vulkan split, final copy only | 109.1 µs | 115.0 µs | 244.2 µs | 274.5 µs |
| Vulkan batched, final copy only | **59.5 µs** | **65.2 µs** | **188.9 µs** | **220.5 µs** |
| Briev CUDA, synchronous | 48.7 µs | 51.1 µs | 144.4 µs | 158.4 µs |
| Briev CUDA, asynchronous | 48.2 µs | 51.2 µs | 144.2 µs | 159.6 µs |

All Vulkan arms use one shared projection and exactly the same three
validated SPIR-V images and pipelines. The split arms make three
submissions and the batched arm makes one. On the larger shape, the
eager arm copies 768 KiB back and the other arms copy 256 KiB. Each arm
uploads 256 KiB. CUDA warm calls use Briev's resident dispatch and
final-result readback, plus any scalar synchronization required by that
runtime. CUDA GPU timestamps and command-submission counts were not
collected. These controls do not use CUDA Graphs.

The current Briev Vulkan driver uses per-kernel projections. The
shared-projection controls above isolate copies and submissions within the
experimental executor. A separate check of the unmodified runner verifies
the fixture's semantics.

On the larger shape, the Vulkan device timestamp span fell from
117.4 µs with three final-copy submissions to 14.4 µs with one. The
interval starts at the first dispatch marker and ends at the last, so
it includes GPU idle gaps and excludes host publication. The first
large call after device and pipeline setup took 704.3 µs in the batch
arm and 2,717.7 µs in synchronous CUDA. Setup medians were 160.4 ms
and 103.7 ms respectively. Wall time including setup still favored
CUDA in this experiment.

## Host memory mattered

In the staging-control run at 65,536 elements, batched Vulkan measured 163.3 µs p50
using host-visible, coherent, cached staging (`0xe`). Selecting the
first coherent type instead chose uncached staging (`0x6`) and measured
964.2 µs p50 across five processes of 64 samples. The GPU span stayed
near 14 µs. This locates most of that difference outside the measured
dispatch interval. The launcher prefers cached coherent memory when
the device exposes it.

Two earlier runs of the same C executor placed batched Vulkan at
157.1 µs and 163.3 µs for the larger case, against 145.2 µs and
144.4 µs for asynchronous CUDA. Vulkan had a lower p50 in four of
ten paired trials in the latter run. CUDA led in all ten paired
trials at each size in the final run above.

## Correctness and scope

The [fixture](../gpu/reactor_batch.abv) declares a three-node chain.
The [launcher](../gpu/reactor_batch.py) refuses a generated program
whose trace ceases to be three plain dispatches in the expected order.
SPIR-V Tools removes unused capability declarations and validates each
image for Vulkan 1.3. All Vulkan arms use the same trimmed artifacts.
This replay uses the generated images and layout for one fixed firing
trace. Production reactor scheduling, device selection and host APIs
are unchanged.

Every measured result was checked element by element against an
independent CPU formula. Eager copies also checked both scratch arrays.
Omitting the first dispatch gave a wrong final value and the oracle
rejected it. A separate check of the unmodified generated reactor
passed three calls with changing inputs on both backend families.
Device enumeration on this host exposed two NVIDIA GPUs. Intel and
AMD hardware runs remain open.

Full raw measurements, positive and negative controls, compiler and
shader hashes are under `target/vulkan-reactor-batch/`. The next
comparison pairs pre-recorded Vulkan command buffers with CUDA Graphs
and starts the same correctness gate on ANV and RADV.

## Native runtime continuity

The native harness ran before and after the benchmark-only changes with
`cargo build --release --locked` and
`bash benchmarks/build_and_bench.sh --runtime`. Both runs recorded
41 matching or passing entries and the same three build failures
(`ring_buffer`, `global_lifetime`, and `hash_ops`). Production sources
are identical across these runs. The native timings are coverage records
with different host load, and the GPU experiment uses the controlled
comparisons above.

<details>
<summary>All 44 native baseline and after readings</summary>

| Benchmark | Before Briev | Before C | Before ratio | After Briev | After C | After ratio | Verdict |
|---|---:|---:|---:|---:|---:|---:|---|
| ring_buffer | BUILD-FAIL | — | — | BUILD-FAIL | — | — | SKIP |
| float_math | 0.0440s | 0.0448s | 0.98x | 0.0461s | 0.0435s | 1.06x | MATCH |
| float_math_nonzero | 0.1465s | 0.1369s | 1.07x | 0.1449s | 0.1406s | 1.03x | MATCH |
| sparse_dispatch | 0.0463s | 0.0440s | 1.05x | 0.0450s | 0.0420s | 1.07x | MATCH |
| print_loop | 0.0286s | 0.0460s | 0.62x | 0.0241s | 0.0433s | 0.56x | MATCH |
| nbody_newton | 9.8847s | 5.3293s | 1.85x | 11.4777s | 5.5734s | 2.06x | MATCH |
| nbody_newton_accel | 1.0419s | 0.0866s | 12.03x | 0.9908s | 0.0794s | 12.48x | MATCH |
| nbody_sqrt | 2.5834s | 2.4311s | 1.06x | 2.5623s | 2.3126s | 1.11x | MATCH |
| nbody_sqrt_idio | 2.8069s | 2.5487s | 1.10x | 2.8632s | 2.5376s | 1.13x | MATCH |
| fasta | 0.2016s | 0.2516s | 0.80x | 0.1959s | 0.2549s | 0.77x | MATCH |
| fannkuch_redux | 0.0518s | 0.0488s | 1.06x | 0.0535s | 0.0496s | 1.08x | MATCH |
| mandelbrot | 0.5843s | 0.5408s | 1.08x | 0.5836s | 0.5622s | 1.04x | MATCH |
| kalman_filter_runtime | 0.3949s | 0.1389s | 2.84x | 0.3941s | 0.1431s | 2.75x | MATCH |
| knucleotide | 0.1882s | 0.1806s | 1.04x | 0.1883s | 0.1757s | 1.07x | MATCH |
| cancel_math | 0.0414s | 0.0544s | 0.76x | 0.0429s | 0.0537s | 0.80x | MATCH |
| bit_clear | 0.0004s | 0.0004s | 1.00x | 0.0004s | 0.0004s | 1.00x | MATCH |
| queue_drain | 0.0285s | 0.0409s | 0.70x | 0.0274s | 0.0448s | 0.61x | MATCH |
| queue_drain_sym | 0.0291s | 0.0441s | 0.66x | 0.0273s | 0.0434s | 0.63x | MATCH |
| queue_drain_idio | 0.0007s | 0.0442s | 0.02x | 0.0006s | 0.0464s | 0.01x | MATCH |
| stack_push_pop | 0.0215s | 0.0470s | 0.46x | 0.0227s | 0.0447s | 0.51x | MATCH |
| interval_step | 0.0531s | 0.0512s | 1.04x | 0.0536s | 0.0551s | 0.97x | MATCH |
| telemetry_stream | 0.1304s | 0.1277s | 1.02x | 0.1346s | 0.1265s | 1.06x | MATCH |
| pid_control | 0.3122s | 0.2990s | 1.04x | 0.3031s | 0.2905s | 1.04x | MATCH |
| matrix_pipeline | 0.2483s | 0.4605s | 0.54x | 0.2461s | 0.4593s | 0.54x | MATCH |
| accumulator_flush | 0.0735s | 0.1120s | 0.66x | 0.0752s | 0.1126s | 0.67x | MATCH |
| sweep_sparse | 0.1541s | 0.1343s | 1.15x | 0.1564s | 0.1314s | 1.19x | MATCH |
| sweep_mid | 0.1437s | 0.2795s | 0.51x | 0.1416s | 0.2789s | 0.51x | MATCH |
| sweep_dense | 0.3020s | 0.3551s | 0.85x | 0.3033s | 0.3516s | 0.86x | MATCH |
| sweep_arr | 0.3059s | 0.3602s | 0.85x | 0.3049s | 0.3584s | 0.85x | MATCH |
| series_converge | 0.0005s | 0.0005s | 1.00x | 0.0004s | 0.0005s | 0.80x | MATCH |
| global_lifetime | BUILD-FAIL | — | — | BUILD-FAIL | — | — | SKIP |
| deep_recursion | 0.0003s | 0.0003s | 1.00x | 0.0003s | 0.0001s | 3.00x | MATCH |
| arena_churn | 0.0368s | 0.0553s | 0.67x | 0.0374s | 0.0539s | 0.69x | MATCH |
| linked_list | 0.7935s | 1.5263s | 0.52x | 0.8205s | 1.5318s | 0.54x | MATCH |
| hash_ops | BUILD-FAIL | — | — | BUILD-FAIL | — | — | SKIP |
| hash_ops_idio | 1.6625s | 0.6057s | 2.74x | 1.5991s | 0.5946s | 2.69x | MATCH |
| enemy_swarm | 0.0869s | 0.1051s | 0.83x | 0.0868s | 0.1020s | 0.85x | MATCH |
| recommender | 0.0109s | 0.0110s | 0.99x | 0.0118s | 0.0125s | 0.94x | MATCH |
| ws_frame | 0.0130s | 0.0108s | 1.20x | 0.0129s | 0.0110s | 1.17x | MATCH |
| fsm_dispatch | 0.1370s | 0.1436s | 0.95x | 0.1336s | 0.1456s | 0.92x | MATCH |
| arena_bump | 0.3113s | 0.0467s | 6.67x | 0.3140s | 0.0512s | 6.13x | MATCH |
| spsc_ring | 0.1500s | 0.0693s | 2.16x | 0.1500s | 0.0656s | 2.29x | MATCH |
| bridge_glue | done | — | — | done | — | — | MATCH |
| bridge_multi | done | — | — | done | — | — | PASS |

</details>
