---
schema: "codex-work-plan/v1"
created_at: "2026-11-29T23:10:52+01:00"
timezone: "Europe/Amsterdam"
status: "active"
baseline_commit: "7589298fd2171e566161bf6185ebf02b21d6b88c"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-11-29-221726-cuda-written-field-readback.md", "benchmarks/results/2026-11-29-cuda-written-field-readback.md"]
---

# gpu-correctness-effects-and-performance

## Purpose

Make Accelerator Briev correct across CUDA and Vulkan, then use exact emitted kernel effects to retain scratch on the device and establish repeatable end-to-end gains against matched references.

## Approach and alternatives

First contain the confirmed float lowering of integer projections by rejecting unsupported array representations before PTX emission and retaining the Vulkan image in dual-image builds. Then implement typed data and index values through PTX lowering, including exact memory widths, signedness, conversions and rejection of unsupported operations. Carry logical read/write effects and the emitted physical write set through each lane and the split/fusion plan. Omit scratch transfers only when proofs show host observations and downstream launches cannot require them. Keep conservative staging for authored images without effect contracts.

- Immediately adding integer opcodes to the floating emitter would leave unchecked load widths, index/value conversions and mixed graphs. Inferring effects from output names or from a single source node after split or fusion can omit observable writes.

## Scope and documentation

PTX admission and typed lowering, runner device selection, GPU effect contracts and matched numeric/device evidence. Update the architecture and bug ledger alongside each relevant implementation. Baseline 7589298fd has CUDA incorrect integer outputs but Vulkan parity, native runtime 41 passing and three existing build failures, and measured Float readback gains on two RTX 3060s.

## Verification

- CUDA-only target must diagnose unsupported arrays before emitting an image. Dual-image builds must preserve the valid SPIR-V path and exact integer results on Vulkan. After typed lowering require CUDA and Vulkan comparison against independent expected arrays for signed and unsigned data, widths, casts, boundaries, guards and mixed graphs. Guard generated addressing with on-device checks. Require actual emitted-effect controls for scratch and iterative host/device coherence. Count all outputs, include a negative control, and match geometry, precision, transfers, dispatch and synchronization for performance. A gain is refuted by an incorrect output, hidden transfer difference or inconsistent paired timings. Run the required compiler gates and retain the full native and GPU baselines before performance changes.

## Results and evidence

The previous [readback benchmark](../../benchmarks/results/2026-11-29-cuda-written-field-readback.md)
records the native suite and the two-card CUDA baseline. Its fused runner
pulled 330 KiB, including 320 KiB of declared scratch. The FP32 PTX reference
pulled the 10 KiB result. The endpoint-only diagnostic motivates a proof
about scratch observability. It leaves the performance claim open.

The declared-zero scratch probe sharpened this hypothesis. On the same
FP32 fused replay and inputs, both CUDA and Vulkan passed all 2,560 final
outputs. Vulkan changed 2,560 scratch elements and CUDA showed zero
changed elements. A result-only check therefore leaves an observable-state
question unresolved. Exact emitted effects must be compared with logical
effects before either skipping a download or licensing register promotion.

An independent oracle for the macro's unnormalized accumulator checked all
81,920 scratch elements. Vulkan passed and CUDA missed the 2,560 elements
the source updates. The generated CUDA image retains the accumulator in
registers through the normalization tail. Adding its four per-lane stores
in a local copy of that emitted PTX passed both oracles, including unchanged
scratch outside the written slice. The production fix must derive the
addresses and materialization from the lowered effect. Preserve the written
slice when it is visible, and use its exact extent for readback. Require a
non-observability proof before keeping the whole value device-resident.

### Acceptance milestones

1. **Reject incorrect derived PTX.** Reproduce the integer discrepancy in
   the emitted image. An explicit PTX build rejects unsupported array
   storage. The same source compiles and produces the correct arrays through
   the generated portable runner. Preserve eligible Float CUDA images.
2. **Qualify typed PTX.** Resolve width, signedness and value kind from the
   type universe and casting graph. Carry representation with each emitted
   value and derive address arithmetic from the projection. Require
   independently checked results for wide signed values, casts, wraparound,
   indexed reads and writes, and mixed integer/Float pipelines. A wrong
   value or a missing legal device operation keeps its affected surface out
   of selection. Apply the same oracle to explicit CUDA, Vulkan and default
   device selection.
3. **Carry effects through lowering.** Each emitted image records the
   projection ranges it can write and the logical buffers they belong to.
   Compare the result with the scheduler's effects for ordinary, fused,
   split and raw images. Use these facts with host observation and
   cross-launch liveness to keep scratch on the device. A deliberate hidden
   write or a host read of omitted scratch must fail the gate or select
   conservative staging.
4. **Measure matched end-to-end work.** Repeat the independent row-dot and
   FP32 attention oracles, then add a workload with a host-visible
   intermediate. Compare the same input updates, published results and
   synchronization boundaries against a tuned reference. Keep transfer
   bytes, cold startup, warm p50 and warm p90 visible. Require repeatable
   gains across multiple workloads and configurations before publishing a
   broader claim.

## Change history

- 2026-11-29T23:10:52+01:00 — Plan created before implementation.

- 2026-11-29T23:12:05+01:00 — The baseline CUDA image disassembles to LDG, FADD, and a 32-bit STG on the guarded Int buffer. The first increment checks analyzed array effects against PTX storage support before any strategy gets selected. Direct PTX builds diagnose unsupported storage; the dual-image runner preserves portable kernels. Verify with the guarded fixture, byte-equivalence controls for supported floating images, quick and complementary conformance, Praetor, device validation and backend determinism/toolchain checks. Evidence: target/gpu-qualification/. Typed integer PTX and per-image effects remain subsequent deliverables.

- 2026-11-29T23:23:23+01:00 — First increment verified. Explicit PTX rejected the guarded integer fixture. Default Vulkan execution checked all 64 output slots with signed values beyond the binary32 exact range and ran both nodes of a mixed integer/Float graph. The two attention runners and row-dot runner were byte-identical and passed their CUDA oracles. The 4096 cubed half-precision GEMM gate passed patterned and all-ones runs on both CUDA and Vulkan. Debug and release builds, 4,190 quick checks, complementary conformance, 13 IR determinism comparisons and the three clang matrix cases passed. Praetor reported no new diagnostics. The scratch materialization experiment is a correctness control for the next implementation, with all generated artifacts and logs under target/gpu-qualification/.

- 2026-11-30T07:56:30+01:00 — The [typed PTX and accumulator increment](2026-11-30-073346-typed-ptx-and-observable-accumulators.md) qualifies direct signed 64-bit array operations and preserves the observable unsplit binary32 accumulator. Remaining work includes other integer representations, typed casts and operations, split workspace ownership and exact per-image write extents for narrower readback.
