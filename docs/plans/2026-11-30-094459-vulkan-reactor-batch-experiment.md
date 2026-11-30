---
schema: "codex-work-plan/v1"
created_at: "2026-11-30T09:44:59+01:00"
timezone: "Europe/Amsterdam"
status: "active"
baseline_commit: "8ae6c3cd2b10172be100a6bfdb40bb4d15b35e60"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-11-29-231052-gpu-correctness-effects-and-performance.md"]
---

# vulkan-reactor-batch-experiment

## Purpose

Measure whether Vulkan can beat the current Briev CUDA path on the same NVIDIA device by batching a proof-compatible reactor segment. Make the same SPIR-V experiment runnable on Intel and AMD without CUDA installed.

## Approach and alternatives

Run a controlled benchmark-only experiment with one emitted multi-node reactor, an independent CPU oracle, identical Vulkan shaders and observable results, eager and final-readback controls, and one Vulkan submission with explicit memory dependencies. Use the current CUDA runner as a measured reference. Preserve production scheduling and host ABI. Prefer measured capability selection over vendor-name kernel selection. Compare with a CUDA Graph in a subsequent qualification before claiming a win over tuned CUDA.

- No alternative selected yet; record any material tradeoff before implementation.

## Scope and documentation

Benchmark fixture, harness, reproducibility and result record. Follow with device/capability and portability qualification for Intel Level Zero and Mesa ANV, and AMD Vulkan/RADV and HIP/ROCm as available. Keep core Vulkan compute as the floor and report optional FP16, subgroup, cooperative matrix and memory capabilities and restrictions. Update no production compiler contracts during the experiment.

## Verification

- Baseline and after reports use the existing native runtime harness. Pair timings on one physical GPU by verified identity, vary inputs, check every exposed element and test a missing-producer negative control. Record submits, bytes moved, warm p50/p95 and setup separately. Gains are refuted by unequal outputs, incomparable transfers/observations, undeclared changes to kernel bytes, or inconsistent paired wall-time results. Record unavailable devices explicitly.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-11-30T09:44:59+01:00 — Plan created before implementation.

## Portable execution milestones

1. **Run the same fixture on independent drivers.** Start with an Intel
   Vulkan device using ANV and an AMD Vulkan device using RADV. Record the
   hardware UUID, driver, memory properties, subgroup size, optional
   arithmetic features and the numeric oracle. The experiment launcher selects
   by UUID and runs Vulkan without the CUDA SDK or CUDA tools. The initial
   shader floor is Vulkan 1.3 with shaderInt64 and a 256-invocation compute
   group. It uses ordinary storage buffers, a compute queue and two memory
   allocations. Collect an explicit unsupported result when that floor
   cannot be met.
2. **Lower compiler-proven regions.** Carry guard dependencies, actual
   emitted read and write effects, first and last use, and caller-visible
   buffers into a backend-independent batch description. Generate Vulkan
   command buffers from that description. Flush at host-dependent guards
   and preserve an output before its physical slot is reused. Qualify
   repeated calls and failed readback with caller outputs unchanged.
   Compare against a CUDA Graph on the same NVIDIA UUID. Compare
   cached staging, host-visible device-local placement and explicit copy
   on each available memory topology before choosing defaults.
3. **Use the fast path each GPU exposes.** Query real subgroup sizes and
   operation support. Query supported cooperative-matrix shape, precision,
   scope and accumulator combinations before selecting a lowering.
   Compare Vulkan command buffers with Briev's existing Intel Level Zero
   path using command lists and events. Use matched HIP/ROCm and rocWMMA
   references on supported AMD hardware to locate gaps in the SPIR-V
   lowering. Preserve the same input, output, precision, failure and
   visibility contracts across the portable and vendor-specific paths.

### Primary references

- Vulkan defines dependencies for commands and exposes queryable matrix
  types and dimensions. [Synchronization](https://docs.vulkan.org/spec/latest/chapters/synchronization.html) · [Cooperative matrices](https://docs.vulkan.org/refpages/latest/refpages/source/VK_KHR_cooperative_matrix.html)
- Mesa documents both driver families. [Intel ANV](https://docs.mesa3d.org/drivers/anv.html) · [AMD RADV](https://docs.mesa3d.org/drivers/radv.html)
- Intel's Level Zero specification covers command-list recycling and
  completion events. [Level Zero programming guide](https://oneapi-src.github.io/level-zero-spec/level-zero/latest/core/PROG.html)
- AMD documents matrix-core tile requirements by wave size and
  architecture. [rocWMMA API guide](https://rocm.docs.amd.com/projects/rocWMMA/en/latest/api-reference/api-reference-guide.html)
- CUDA Graphs are the tuned launch-overhead reference for the next
  comparison. [CUDA programming guide](https://docs.nvidia.com/cuda/cuda-programming-guide/04-special-topics/cuda-graphs.html)

- 2026-11-30T09:56:07+01:00 — The experiment replays one legal three-node trace from the generated runner. All Vulkan modes use the same shared projection, validated SPIR-V and pipelines. Split eager and split deferred isolate the intermediate copies. Split deferred and batched deferred isolate submission count. CUDA references use current Briev resident dispatch in synchronous and asynchronous modes, both with the same endpoint-only readback.

- 2026-11-30T10:12:35+01:00 — The benchmark-only experiment is complete. On one RTX 3060 UUID the final replay reduced Vulkan warm p50 from 128.8 to 59.5 microseconds at 4,096 elements and from 292.2 to 188.9 at 65,536. Current async CUDA reached 48.2 and 144.2. The staging control found a large penalty when the driver selected uncached CPU-visible memory. Both measured sizes, the 258-element partial workgroup and the missing-producer negative control exercised the numeric oracle. Quick passed 4,190 tests, the conformance retry passed, and Praetor passed on benchmarks/gpu. The native runtime sweeps matched 41 entries with the same three baseline build failures. See the [results and reproduction](../../benchmarks/results/2026-11-30-vulkan-reactor-batch.md). Intel and AMD device qualification and the CUDA Graph comparison remain open.

- 2026-11-30T10:29:41+01:00 — The [CUDA Graph and recorded Vulkan comparison](2026-11-30-101451-vulkan-replay-cuda-graph.md) completes the NVIDIA replay experiment. Vulkan replay reduced warm median time on the 4,096-element case, and CUDA Graph led on both shapes. The Intel and AMD device matrix and proof-derived production batches remain open.
