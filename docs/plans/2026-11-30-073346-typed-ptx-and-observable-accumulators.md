---
schema: "codex-work-plan/v1"
created_at: "2026-11-30T07:33:46+01:00"
timezone: "Europe/Amsterdam"
status: "completed"
baseline_commit: "d661a34a278d96fa552123893552948dec662cb5"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-11-29-231052-gpu-correctness-effects-and-performance.md"]
---

# typed-ptx-and-observable-accumulators

## Purpose

Qualify exact signed-integer CUDA array kernels and restore the observable accumulator of unsplit promoted reductions.

## Approach and alternatives

Add a typed PTX path for flat signed 64-bit integer expressions and direct per-work-item array access. Resolve representation through the existing SPIR-V shape query and keep the refusal for shapes outside this path. Materialize the unsplit accumulator from the original indexed assignment, including its prior value, before normalization consumes the promoted register.

- Rewriting the floating emitter in one step would risk changing qualified GPU workloads. The existing floating path stays separate from the exact integer surface. Split reductions share partial workspace and require a separate proof before publishing their accumulator.

## Scope and documentation

CUDA node selection and PTX lowering, output parity tests, GPU architecture and bug ledger. Baseline d661a34a2 refuses integer arrays. The saved scratch oracle has 2,560 mismatches of 81,920 on stock CUDA and zero on Vulkan or the local store experiment. Prior results contain the native suite inventory. This increment corrects behavior and does not make a throughput claim.

## Verification

- Require exact signed wide and wrapping values on CUDA and Vulkan, guarded launch behavior, a refusal for unsupported operations, numeric attention output and all scratch slots, including the unwritten region. Compare unchanged GPU images where applicable and run compiler gates, Praetor, full determinism and on-device checks. The correction is falsified by an oracle mismatch, unexpected writes, or acceptance of an unsupported form.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-11-30T07:33:46+01:00 — Plan created before implementation.

- 2026-11-30T07:47:38+01:00 — The mixed graph previously ran entirely on Vulkan and now exposes a legacy CUDA Float value read of the virtual work-item counter. The counter is an unsigned work-item register, so convert that bound register to Float32 before value use. Verify against the mixed CUDA and Vulkan control. The unsplit accumulator race was independently eliminated by electing one publishing warp.

- 2026-11-30T07:56:30+01:00 — The guarded CUDA and Vulkan oracles pass all 64 output slots at signed boundaries with wraparound. A second oracle covers negation, subtraction, multiplication and a named constant. The mixed graph passes on both lanes. The unsplit accumulator on each lane matches all 81,920 cells and 2,560 output values for a zero seed, a nonzero seed and a second resident launch. CUDA elects one publishing warp before rejoining the block. The guarded and attention artifacts matched the final build byte for byte. The existing three-node attention and row-dot runners stayed byte-identical. Debug and release builds, 4,190 quick checks, conformance, 13 IR determinism comparisons, three clang matrix workloads and the 4096 cubed Float16 gate passed. Praetor has zero new issues. Both Kani geometry harnesses passed under their stated bounds. Evidence is retained in target/typed-ptx/.
