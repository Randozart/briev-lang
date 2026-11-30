---
schema: "codex-work-plan/v1"
created_at: "2026-11-30T10:14:51+01:00"
timezone: "Europe/Amsterdam"
status: "completed"
baseline_commit: "3636722a2734bf3eb467d7ea0d64ae4ae810a0e4"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-11-30-094459-vulkan-reactor-batch-experiment.md"]
---

# vulkan-replay-cuda-graph

## Purpose

Compare one-time Vulkan recording and CUDA Graph capture for the same fixed Briev reactor trace on the same NVIDIA UUID.

## Approach and alternatives

Keep previous controls and add benchmark-only Vulkan command-buffer replay, CUDA Graph replay and a direct CUDA stream control with identical asynchronous copies and kernel submissions. Include upload and final readback in both recorded graphs. Fence one call before updating the pinned input for the next. Report preparation, warm end-to-end latency and tails separately. Use generated device images and preserve all-element oracle and omission controls. A kernel-only graph would undercount work relative to the caller-visible benchmark.

- No alternative selected yet; record any material tradeoff before implementation.

## Scope and documentation

Extend the existing harness and record paired results. Keep the production compiler, runtime and portable Vulkan-only lane unchanged. Document setup, command-resource lifetime and diagnostic limitations.

## Verification

- Take the full native runtime baseline before changes and rerun after. Compare the existing workload on one verified GPU at both shapes. Require stable shader hashes across modes, changing inputs, positive sample counts, final readback, and separate omission controls for recorded Vulkan and captured CUDA. Verify cold/setup costs, p50/p95 and reuse counts. If measurements vary in their ordering across paired runs, report the uncertainty. Run quick, conformance and Praetor.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-11-30T10:14:51+01:00 — Plan created before implementation.

- 2026-11-30T10:21:14+01:00 — CUDA async copies failed with invalid device context when paired with the legacy context and allocations. The new CUDA arms use the same primary context, full-width allocations, emitted PTX and pinned staging. Graph capture and the matched direct stream take the same upload, three launches and download. The current-runtime controls retain their original context and behavior. Vulkan records the same batched commands using reusable usage flags, waits before changing the staging bytes, and checks one recording for all submissions. Default timing disables per-kernel timestamp instrumentation on both APIs.

## Replay acceptance

The graph must contain three kernel nodes and two copy nodes. An otherwise
identical graph with the first kernel omitted must fail the full-array
oracle. The Vulkan omission uses the recorded command buffer too. Every
normal call checks the newly published output before the input changes
again. Report setup time, one-time preparation and the first launch
separately from warm p50 and p95. Keep the matched direct stream alongside
CUDA Graph so capture overhead can be evaluated separately from the
legacy dispatch path.

Preparing a reusable command buffer assumes stable physical addresses,
descriptor bindings, dispatch dimensions and dependency order. A future
compiler lowering must check those facts for a region and rebuild the
recording when any change. A host-dependent guard or an observable output
before slot reuse still creates a completion boundary.

- [Vulkan command-buffer lifecycle](https://docs.vulkan.org/spec/latest/chapters/cmdbuffers.html)
- [CUDA stream capture](https://docs.nvidia.com/cuda/cuda-driver-api/cuda_driver_api/group__CUDA__STREAM.html)
- [CUDA Graph instantiation and launch](https://docs.nvidia.com/cuda/cuda-driver-api/cuda_driver_api/group__CUDA__GRAPH.html)

- 2026-11-30T10:32:47+01:00 — The [paired results](../../benchmarks/results/2026-11-30-vulkan-replay-cuda-graph.md) show warm Vulkan replay at 33.2 and 155.3 microseconds and CUDA Graph at 19.5 and 93.1 microseconds for 4,096 and 65,536 elements on the same RTX 3060. The matched stream lead at 4,096 shows that capture adds no p50 advantage to this short CUDA trace. In each process both replay paths prepared once and made 72 checked calls. Both omission controls failed the oracle and the partial-workgroup controls passed. Debug build, 4,190 quick checks, conformance and Praetor passed. Native runtime sweeps matched 41 entries and the same three baseline build failures. Raw logs and verified source hashes are under target/vulkan-graph-replay/.
