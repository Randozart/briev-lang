---
schema: "codex-work-plan/v1"
created_at: "2026-12-12T13:31:48+01:00"
timezone: "Europe/Amsterdam"
status: "active"
baseline_commit: "76b0cc79cb19265a47a6971b10eab573d294faf5"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-11-30-190026-gpu-parity-and-derived-replay.md", "docs/plans/2026-11-30-175225-portable-gpu-observation-graphs.md", "docs/plans/2026-11-30-185120-prepared-cuda-eager-frame-replay.md"]
---

# accelerated-briev-opportunities

## Purpose

Improve accelerated Briev by fixing the measured CUDA submission defect and sequencing compiler-owned replay, observation pruning, device profiling, and multi-GPU work.

The immediate deliverable is a verified first increment in an isolated worktree. Later increments are specified here so the improvement does not stop at a local patch. No unmeasured optimization is promoted to a default.

## Current evidence and decision

The GPU path has not received a substantive post-2026-11-30 change in this checkout. The current opportunities are grounded in the existing CUDA/PTX and prepared-replay experiments:

- `cuda_launch_grid` synchronizes the stream before checking its `sync` argument, so `BRIEV_ACCEL_ASYNC=1` still waits after every launch. The defect is recorded as open in `BUGS.md`.
- Prepared CUDA replay improves the frame loop by 1.635x for a 31-frame session observed every ten frames, but including preparation reduces the ratio to 0.971x. The 310-frame case reaches 1.062x in the loop and 1.022x including preparation.
- Grouping work at observation boundaries without pruning reduced throughput from 101,097 to 80,697 frames/s. Pruning overwritten summaries restored it to 104,156 frames/s with 35 kernels instead of 62.
- `GpuHardware::SM86`, PTX `.target sm_86`, and the first-compatible-device CUDA selection are static. The architecture record defers a per-device table.
- The runtime owns one CUDA context and one device. It has no peer-access probe or peer-copy path.
- The recent compiler work adds destination ownership, storage-class facts, and reclamation facts that are not yet consumed by GPU scheduling or memory planning.

Decision: fix the async defect first, then use the existing measured reactor fixture to build compiler-derived replay and pruning policies. Device profiles and peer access follow only after the single-device submission path is trustworthy.

## Scope

### Included in this plan

1. Fix `cuda_launch_grid` so asynchronous submission does not synchronize before checking the flag.
2. Preserve result correctness by keeping synchronization at the download and range-readback boundaries.
3. Add or extend regression coverage that distinguishes sync and async behavior.
4. Re-run the current CUDA reactor benchmark with exact-output and synchronization checks.
5. Specify compiler-derived replay selection from session length, observation cadence, transfer volume, and setup cost.
6. Specify observation-driven pruning from reactor write sets and host observation points.
7. Specify a probed GPU target profile and PTX target selection.
8. Specify a staged multi-GPU peer-access investigation.

### Not included

- No new source-level GPU keyword or per-vendor pragma.
- No unconditional eager replay default.
- No retry of the measured-negative persistent-tile, warp-specialization, or deeper-pipeline GEMM work.
- No claim that CUDA Graphs, P2P, or read-only loads improve a workload until the matched A/B passes.
- No change to the existing uncommitted ownership work on the current branch.

## Approach and alternatives

### P0: Correct CUDA async submission

Change `cuda_launch_grid` to enqueue first, synchronize only when `sync != 0`, and report the synchronization result only on the synchronous path. The enqueue result remains the first failure boundary. The existing `download_dev`, `download_ranges`, and prepared-I/O paths already synchronize before reading device memory and remain the completion boundary.

Alternative: leave the defect as a documented control. Rejected because the public `BRIEV_ACCEL_ASYNC` setting currently promises behavior it does not provide and poisons every performance measurement that relies on it.

Acceptance:

- `BRIEV_ACCEL_ASYNC=1` produces fewer stream synchronizations than the synchronous mode for the same resident workload.
- The CPU oracle and exact output comparison pass.
- No CUDA error is hidden by the asynchronous branch.
- A synchronous mode remains available and unchanged in behavior.
- If the fix does not improve end-to-end time, record the negative result and retain the correctness fix.

### P1: Derive replay policy from reactor facts

The compiler should emit a replay plan only when the expected reuse justifies recording and preparation. Inputs to the policy:

- expected session length or replay count,
- host observation cadence,
- number of dispatches and transfers per interval,
- graph preparation cost,
- measured per-iteration saving,
- command equality guard,
- scalar effects and authored-opaque-image exclusions,
- failure behavior and fallback.

The policy chooses direct eager submission, compute-only replay, or transfer-inclusive replay. It must be based on structural facts and measured cost, not a fixture name or fixed iteration threshold.

Alternative: make eager replay the default. Rejected by the measured short-session and every-frame cases.

Acceptance:

- Exact output and final state for every selected policy.
- Guard mismatch and partial-group fallback are tested.
- Held-out workloads include a short session, a long session, frequent observations, sparse observations, and a non-streaming compute kernel.
- The policy does not regress the cases where direct execution is already better.

### P2: Observation-driven device-work pruning

Add a compiler pass that computes which device writes can reach a host observation or a persistent state requirement. Device work whose result is overwritten before any observation can be removed when all dependencies remain ordered.

The pass must use the same emitted effects record as replay and scalar-upload selection. Opaque images and unknown effects take the conservative path.

Alternative: rely only on graph grouping. Rejected by the 101,097 to 80,697 frames/s measurement.

Acceptance:

- The same background state and every observed output remain exact.
- A deliberately observed intermediate prevents pruning.
- A host guard on a device value ends the live interval.
- The streaming fixture shows the expected kernel-count reduction and no p95 regression.

### P3: Probed GPU target profile

Replace the single hard-coded `GpuHardware::SM86` path with a config-backed device profile selected from a runtime probe. The profile must carry compute capability, SM count, peak tensor throughput, DRAM bandwidth, L2 bytes, shared-memory limits, register file size, and any backend capability flags.

The runtime probe supplies facts. The frontend plan chooses the PTX target and strategy. The backend does not independently re-probe or infer a different device.

Alternative: keep SM86 fixed. Acceptable only while the supported hardware is exactly the RTX 3060 class. Rejected as a durable language contract because the runtime already claims cross-device selection and the PTX target is hard-coded.

Acceptance:

- A second compute capability produces a compatible image or a clear unsupported diagnostic.
- The selected target, profile, and strategy are visible in diagnostics.
- No source-level device annotation is required.

### P4: Consume ownership and storage facts in GPU memory planning

Use `destination_ownership`, `StorageClass`, write sets, and reclamation facts to prove read-only buffers, non-overlap, and residency boundaries. The first consumer should be a narrow, testable lowering such as read-only global loads or avoiding an unnecessary copy. A source keyword is not allowed.

This is a research hypothesis until measured. The compiler must retain a conservative path for `Unknown` ownership and opaque images.

Alternative: use ad-hoc pointer pragmas. Rejected by the type-fact and derivation doctrine.

### P5: Multi-GPU peer access

Start with a runtime capability probe and integrity test, not a language feature. The probe records whether a pair can use direct peer copies, whether BAR1 is large enough, and whether direct copies beat host staging on the actual topology. Only then add device placement and a reactor partition plan.

This is the largest effort and the least certain. The `nvdriver` dual-3060 evidence is a reason to test, not a reason to promise a Briev gain.

## Contracts and documentation

- Runtime ABI: `lib/runtime/briev_accel_rt.h`.
- CUDA launch and readback: `lib/runtime/briev_dev_cuda.c`.
- Prepared replay and observation bridge: `src/backend/spirv/abv_prepared.inc`.
- Runner candidate generation: `src/backend/spirv/runner.rs`.
- Cost model and device facts: `src/analysis/gpu_strategy.rs`, `src/analysis/kernel_plan.rs`, `src/compile.rs`.
- Existing evidence: `BUGS.md`, `docs/research/gpu-streaming-log.md`, and the three 2026-11-30 GPU plans.
- Update `docs/architecture/gpu-backend-strategy.md` and `docs/architecture/gpu-strategy-selection.md` only when behavior or measured status changes.

## Implementation sequence

1. Create an isolated worktree from the plan commit.
2. Fix the CUDA async branch and add a regression check.
3. Build the release compiler and the reactor benchmark.
4. Run sync and async modes with exact-output checks and compare synchronization counts, p50, p95, and throughput.
5. Record the result in this plan and in the GPU research log.
6. If the runtime result is sound, implement the replay-policy skeleton as a separate increment with held-out qualification.
7. Do not promote any policy or device assumption beyond the evidence gathered.

## Verification

- `cargo build --release --locked --bin brievc`.
- The focused Rust tests for the accelerator runtime and runner.
- `bash benchmarks/gpu/reactor_batch.py --cuda` on the selected RTX 3060 UUID, with sync and async modes.
- Exact-output oracle, omission control, and synchronization-count trace.
- Repository-required quick, conformance, build, and formatting gates.
- Record any unavailable hardware or gate explicitly instead of treating it as a pass.

## Evidence and falsification

- The async change is falsified if outputs differ, errors are hidden, or no synchronization-count reduction occurs.
- The replay policy is falsified if any selected policy loses to direct execution on a held-out workload after setup is included.
- Observation pruning is falsified if an observed value, persistent state, or guard changes.
- The device profile is falsified if a probed device receives an incompatible PTX target or the strategy model selects a worse measured kernel.
- The ownership hypothesis is falsified if the narrowed lowering does not improve the target workload or weakens the conservative path.
- Multi-GPU P2P is falsified if direct transfers do not beat host staging on the measured topology.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-12T13:31:48+01:00 — Plan created before implementation.

- 2026-12-12T14:05:19+01:00 — 2026-12-12 first increment: commit 3eaad8fd1 made CUDA launch synchronization conditional, centralized counted completion waits, and added a CUDA runtime compile regression. Verified: clang compile, tests/vendored_c_libs (4 passed), accel_rt unit tests (6 passed), abv_runner_parity test target builds. Hardware timing is pending because nvidia-smi cannot communicate with a driver and /dev/nvidia* is absent in this environment. Release brievc build exceeded a 300-second local timeout and was not claimed as complete.

- 2026-12-12T14:12:58+01:00 — 2026-12-12 release verification completed later: timeout 900 with CARGO_BUILD_JOBS=2 succeeded in 7m06s and produced target/release/brievc. Hardware timing remains pending because this environment has no reachable NVIDIA driver/device.
