---
schema: "codex-work-plan/v1"
created_at: "2026-11-30T10:57:25+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "d9a9ac8ed78fe257389c1526586e662459db8095"
supersedes: []
superseded_by: []
related: []
---

# reactor-fusion-four-way

## Purpose

Quantify the value of legal node fusion for the observable output of a closed reactor trace on the same RTX 3060.

## Approach and alternatives

Cross split and manually fused Briev with recorded Vulkan and captured CUDA. Hold caller-visible arrays, transfers, arithmetic, geometry and completion fixed. Rotate paired arms across processes at 4096 and 65536 elements. Compare clean wall time and separate instrumented host and GPU phases. A weak paired gain refutes fusion as the main lever for that size.

- No alternative selected yet; record any material tradeoff before implementation.

## Scope and documentation

Identify affected files, contracts and documentation before implementation.

## Verification

- Validate SPIR-V, dispatch counts, CUDA graph contents, device UUID, and every element against the existing changing-input oracle. Omit a producer on both paths. Record p50/p95 and overlapping wait, transfer and dispatch intervals. Compiler and language contracts stay unchanged.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-11-30T10:57:25+01:00 — Plan created before implementation.

## 2026-11-30 — executed comparison

The experiment used local copies of the [replay benchmark](../../benchmarks/gpu/reactor_batch.py) and the release compiler at the baseline revision. One fixture retained the original three nodes. The other evaluated `((input[i]+2)*(input[i]+2)+3)-5` in one Briev node. This establishes the cost of a manually fused observable-output trace. Automatic fusion requires a separate proof covering intermediate state and reactor observations. Both arms staged changing FP32 inputs and published all outputs to caller memory. Each dispatch used 256 threads per workgroup. One recorded command buffer or one captured graph executed each call.

RTX 3060 UUID `c00ac391-7cb7-eac6-47b0-e42fa5dbcbff`. Eight rotated process rounds per size, eight warmups and 64 clean timed samples per arm per round. Columns give the median of process medians or process p95s in microseconds. A further four diagnostic rounds captured host phase timings and Vulkan GPU markers. Nsight Systems captured CUDA graph-node activity in a separate process per geometry. Every output element was checked on every call. All eight omitted-producer controls failed the oracle as expected. All generated shaders passed spirv-val. CUDA capture had three or five nodes including the two copies. Each successful process replayed one recording 72 times.

| Elements | API | Split p50 / p95 | Fused p50 / p95 | Rounds with lower fused median |
|---:|---|---:|---:|---:|
| 4,096 | Vulkan | 36.01 / 38.21 | 30.48 / 33.65 | 6/8 |
| 4,096 | CUDA | 20.12 / 22.20 | 19.91 / 20.64 | 6/8 |
| 65,536 | Vulkan | 118.76 / 158.68 | 111.79 / 152.49 | 4/8 |
| 65,536 | CUDA | 93.19 / 106.69 | 93.45 / 107.84 | 4/8 |

| Elements | API | Dispatch span split → fused | Fused GPU upload / readback | Fused CPU stage / submit / wait / publish |
|---:|---|---:|---:|---:|
| 4,096 | Vulkan | 4.55 → 2.58 | 2.00 / 2.48 | 0.54 / 3.70 / 30.75 / 0.82 |
| 4,096 | CUDA | 3.10 → 1.12 | 1.76 / 1.86 | 0.43 / 6.77 / 12.07 / 0.73 |
| 65,536 | Vulkan | 5.12 → 2.05 | 26.51 / 21.50 | 13.94 / 4.27 / 97.89 / 15.44 |
| 65,536 | CUDA | 6.53 → 2.34 | 22.50 / 20.51 | 14.57 / 5.96 / 57.59 / 15.35 |

All phase values are microseconds. GPU work overlaps host completion waits. Vulkan intervals include command-stream dependencies and timestamp overhead. CUDA spans use hardware activity start/end, from the first kernel start to the last kernel end. Independently sampled medians and instrumented runs cannot be added to recover the clean median. The largest host-side difference lies in completion. The trace cannot distinguish scheduling delay, wakeup latency and GPU work inside that interval. At 65,536 elements transfers dwarf the fused arithmetic. A resident producer-consumer experiment is warranted where callers permit delayed publication. Preserve the present synchronous ABI and measure host fence behavior separately for callers that require immediate output.

The local evidence bundle is under `target/fusion-study/`. It contains prepare.py, run.py, summary.py, both fixtures and generated executors at each size, per-process samples and four Nsight SQLite exports. From the repository root the first two scripts prepare and run the experiment in sequence on the specified device. Use an empty output directory for the Nsight reports. No compiler or shipping runtime code changed. The native runtime baseline in `target/vulkan-replay-profile/runtime-before.log` recorded build failures for ring_buffer, global_lifetime and hash_ops. The GPU study exercises a separate benchmark path.

## Stdlib kernel variants

Use a typed callable as the ordinary Briev interface. Pair the portable node body with an optional authored [bad PTX variant](../../examples/gpu/bad_override.abv). Select an eligible backend for a whole resident region and require compatible images for every node in it. Today the runtime prioritizes CUDA when any descriptor has PTX. A future variant selector should check the full region, target ISA, buffer ABI and launch geometry, then use measured performance at the relevant size. Keep variant choice inspectable. GPU code authored in the stdlib can serve as a reference for improving general lowering and should be retired when generated code matches it.

The [native import fixture](../../tests/fixtures/abv_native_import.bv) shows a typed call on an imported receiver. Start with that surface. Consider an explicit prepared object only where repeated calls benefit from owning a device, buffers and a recording with a defined lifetime. Qualify repeated execution, aliasing, output visibility and failure cleanup before making residency part of a public contract. A raw assembly override needs device-side differential tests including tails, boundary values and numerics. Mixed Vulkan/CUDA execution within a region would additionally require interoperable allocations and explicit synchronization. Evaluate that only against the best single-backend execution of the same region.
