---
schema: "codex-work-plan/v1"
created_at: "2026-11-30T19:00:26+01:00"
timezone: "Europe/Amsterdam"
status: "completed"
baseline_commit: "242db7d59fa0d19be9b2a78dd6dac196a90b61a7"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-11-30-185120-prepared-cuda-eager-frame-replay.md", "docs/plans/2026-11-30-175225-portable-gpu-observation-graphs.md"]
---

# gpu-parity-and-derived-replay

## Purpose

Turn the GPU parity proposal into measured release criteria and ship the first reusable CUDA replay-plan primitive.

## Approach and alternatives

Derive a candidate dispatch list from the existing reactor order, constant extents, and emitted CUDA scalar effects. With an experimental eager-policy A/B switch, record before the frame loop without executing reactor work. Require exact runtime command equality, and drop the candidate on mismatch so the existing lazy path can learn. Keep the default policy until setup and reuse tradeoffs are qualified.

- An unconditional eager default can move hundreds of microseconds onto short-session startup. The eager-split prototype already supplies the generated-image pre-build A/B; report setup as well as the frame window. Never pre-run reactor guards or dispatches to build a graph.

## Scope and documentation

First slice is compute-only, flat fixed-extent derived CUDA images with proven empty scalar reads. Ports and host state keep existing behavior. Document the next increments for graph-owned transfers, observation effects and target-specific scheduling; qualify on the RTX 3060 first. No new Briev syntax.

## Verification

- Check two-node order, real scalar reads and authored images, then run positive and guard-mismatch device tests and streaming on CUDA and Vulkan. Compare the same source with eager on/off where qualified; a meaningful loss with setup included or a guard/order mismatch invalidates an automatic eager policy. Run quick, conformance, build, Praetor, LLVM determinism and toolchain gates.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-11-30T19:00:26+01:00 — Plan created before implementation.

## GPU parity qualification

Qualify individual workloads on named hardware and driver versions.
Start with launch-bound reactors, bandwidth-bound pipelines, and
compute-bound kernels. Include small, medium and large inputs, sessions
that execute once and repeatedly, and both frequent and sparse host
observations. Keep several shapes outside any policy calibration.

On NVIDIA, use tuned CUDA Graphs or the relevant CUDA library as the
reference. On AMD and Intel, compare against a tuned baseline for the
actual device. Match precision, inputs, observable outputs, persistent
state, and host observation rules. If a transformation is legal on both
sides, give the baseline the same opportunity.

Report cold time to first result, steady throughput and p95 observation
latency separately. Include seeding and graph setup in the cold
measurement. Interleave repeated pairs and report uncertainty. The
proposed acceptance band is 5% on each declared workload and metric.
For rates use Briev throughput divided by the reference throughput. For
latency use reference latency divided by Briev latency. Treat a lower
confidence bound of at least 0.95 as parity within the band. A bound
above 1 qualifies as a measured win. More samples or a narrower claim
are needed when the interval crosses the threshold.

## Implementation sequence

1. Derive a compute replay candidate from scheduled kernel order,
   dispatch extent and emitted effects. In this increment the CUDA
   runner can pre-record it under the eager A/B control. Exact command
   equality and uninterrupted execution are required at launch.
2. Extend the plan across transfers and observation boundaries. A
   graph owns pinned input snapshots and output staging until
   completion. Publish output only after success. Qualify changing
   inputs, partial batches, observed guards, alternate ports, device
   errors and session close.
3. Select direct, compute-only, or transfer-inclusive execution by
   measured setup cost, expected reuse, transfer volume and observation
   cadence. Run held-out workloads before changing defaults. The
   every-frame result and short-session setup cost are counterexamples
   to an unconditional eager transfer graph.
4. Derive proof-licensed reductions in work. Elide copies, materialized
   intermediates or dispatches only when all live observations and
   persistent writes are preserved. Lower the same ordering and
   resource obligations to CUDA graphs and reusable Vulkan command
   buffers. Keep backend policy and hardware experiments separate from
   the correctness proof.

Baseline evidence is in the linked frame replay and observation graph
plans. Same-source timing and release qualification logs are retained
under `target/abv-derived-replay/`.

## First increment results

The release-built A/B used the same generated host and CUDA images with
eager recording enabled or disabled. The host generated fresh pixels at
each frame and checked every observed summary and its final background.
Sixteen randomized pairs per case varied the session length and readback
cadence. The table shows median paired eager-to-observed throughput,
with higher values favoring eager recording.

| Frames | Readback every | Frame loop | Including prepare |
| ---: | ---: | ---: | ---: |
| 1 | 1 | 1.185× | 0.993× |
| 1 | 10 | 1.142× | 0.993× |
| 31 | 1 | 1.387× | 0.976× |
| 31 | 10 | 1.635× | 0.971× |
| 310 | 1 | 1.001× | 0.979× |
| 310 | 10 | 1.062× | 1.022× |

The RTX 3060 ran driver 620.73.04 and hosted another resident compute
process. The reported pass ran after local compiler qualification.
Prepare included CUDA initialization and took roughly 140 ms. At the
ten-frame cadence, bootstrap 95% intervals for ratios including prepare
were 0.951–0.997× for 31 frames and 0.964–1.093× for 310 frames. The
eager A/B control stays opt-in. The measurements qualify neither a
default policy nor a new comparison against CUDA Graphs.

The GPU regression confirmed that recording occurs before projection
seeding, replays use newly uploaded input, and a guard suppressing a
candidate dispatch triggers fallback without modifying its output.
Authored images and images with actual scalar reads were excluded from
the candidate. The streaming gate passed on CUDA and Vulkan, and both
Vulkan images passed SPIR-V validation.

Quick passed 4,195 checks. The active-source conformance sweep and all
13 LLVM determinism cases passed. The ABV suite passed 13 tests, with
nine hardware tests excluded by default, and the new targeted hardware
test passed separately. All three toolchain workloads passed with Clang
23.1.5 using the local ratings fixture and generated similarity data.
Debug and release builds completed with existing warnings, and Praetor
reported no new diagnostics in the edited source.

- 2026-11-30T19:13:21+01:00 — Completed first production increment and parity roadmap. Kept eager recording as an opt-in comparison after the matched session-length measurements.
