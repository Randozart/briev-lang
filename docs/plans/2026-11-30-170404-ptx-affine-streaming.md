---
schema: "codex-work-plan/v1"
created_at: "2026-11-30T17:04:04+01:00"
timezone: "Europe/Amsterdam"
status: "active"
baseline_commit: "dbab2e42cb92e45910be02d187eea00713eefe34"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-11-30-151425-deferred-prepared-observation.md"]
---

# ptx-affine-streaming

## Purpose

Run the portable streaming reactor on CUDA by qualifying signed affine reads and constant arithmetic right shifts.

## Approach and alternatives

Keep direct writes. Prove affine endpoint bounds against the actual projection and refuse cross-item reads from writable buffers. Preserve existing direct addressing and limit shifts to proven counts 0 through 63.

Reject uncertain accesses at the PTX lowering boundary. Existing eligibility establishes the work-item domain and written fields. Derive checked affine coefficients only over the static launch and qualify against the actual array projection. Retain the direct fast path and avoid changing scheduling or introducing run-time predicates.

## Scope and documentation

The typed PTX emitter and the accelerator guide describe the new subset. The streaming device gate checks both derived images against the same CPU oracle. The acceptance criterion is equivalent output. Performance timings are a separate measurement.

## Verification

- Check unsafe and non-affine rejection, run streaming on CUDA and Vulkan, then run quick, conformance, build, Praetor, IR determinism and Clang matrix.

## Results and evidence

At baseline dbab2e42c, the complete streaming fixture refuses the reduction index. The isolated detection node refuses the arithmetic shift. The prior logs are under target/llvm-182-181/ptx-next-baseline/. Candidate verification is under target/ptx-affine-streaming/.

## Change history

- 2026-11-30T17:04:04+01:00 — Plan created before implementation.

## Evidence boundaries

The hardware gate checks actual driver selection, both observation periods
and the final resident state. The negative compiler test covers both
bounds, non-affine expressions, reads across work items in a writable
projection, and out-of-range and dynamic shifts. The standalone Kani
harness takes its bounds predicate from the emitter and checks signed
8-bit strides, signed 16-bit offsets, up to 16 work items and 256 elements.
The timing comparison uses synchronous observation on all three paths.

## RTX 3060 comparison

Both generated paths executed both nodes and matched the CPU reference,
including all 256 final background cells. The timing build selected the
same physical RTX 3060 for all three implementations and used 12
randomized paired rounds. It used the synchronous observation contract
throughout. The timing trace was off. Samples exclude setup, final
background verification and teardown, as in the earlier streaming plan.
The ten-frame p95 uses 24 full steady intervals.

| Implementation | Frames per observation | Median frames/s | Steady interval p95 |
|---|---:|---:|---:|
| Briev CUDA | 1 | 36,530 | 27.6 µs |
| Briev CUDA | 10 | 45,086 | 137.7 µs |
| Briev Vulkan | 1 | 10,250 | 86.4 µs |
| Briev Vulkan | 10 | 13,747 | 520.6 µs |
| CUDA Graphs | 1 | 59,475 | 17.4 µs |
| CUDA Graphs | 10 | 107,718 | 89.8 µs |

The ten-frame Briev CUDA path reached 3.28× synchronous Briev Vulkan's
throughput. CUDA Graphs reached 2.39× Briev CUDA's throughput. The raw
data and harness are under `target/ptx-affine-streaming/measurement/`.
