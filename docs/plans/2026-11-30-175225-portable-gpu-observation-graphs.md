---
schema: "codex-work-plan/v1"
created_at: "2026-11-30T17:52:25+01:00"
timezone: "Europe/Amsterdam"
status: "completed"
baseline_commit: "bedf562d05f37a4d19d7b9f4b420229c5f2b900d"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-11-30-173441-cuda-streaming-transfer-graph.md", "docs/plans/2026-11-30-151425-deferred-prepared-observation.md"]
---

# portable-gpu-observation-graphs

## Purpose

Specify which CUDA Graph scheduling capabilities Briev can reproduce and test one submission per observation interval.

## Approach and alternatives

Run the same generated and hand-written CUDA kernel chains with one launch per frame and one launch per observation group. Use graph-owned input slots and preserve device state order.

Use one ordered stream and a shared device projection in all variants. Compare waiting every frame, launching each frame with a wait only when observed, and recording the entire interval as one graph. The second variant separates wait elimination from launch grouping.

## Scope and documentation

This plan documents the runtime direction and a standalone comparison. Existing CUDA and Vulkan session contracts remain the baseline for an eventual implementation. No runtime API change is required to measure the opportunity.

## Verification

- Qualify both observation cadences and the final partial group, use CPU and bad-reference controls, verify launch counts, and measure paired throughput and latency.

## Results and evidence

See the measured results below. The source and raw samples are in `target/portable-gpu-observation-graphs/`.

## Change history

- 2026-11-30T17:52:25+01:00 — Plan created before implementation.


## What Briev can reproduce

A command graph represents an ordered set of transfers, kernel launches
and barriers with explicit completion points. Briev can derive that
schedule from reactor dependencies and host observations, then submit
the plan using each backend's native primitives. The prepared Vulkan
path already records ordered work into command buffers, and the prepared
CUDA path already has compute graph replay. The earlier prototype
showed parity on the frame processor when the CUDA graph also included
its transfers and the generated kernels received only the scalar copies
they actually needed. [Transfer graph experiment](2026-11-30-173441-cuda-streaming-transfer-graph.md)

An execution schedule can carry across vendors while kernel images,
matrix instructions, subgroup geometry, memory management and queue
capabilities remain target-specific. Briev's CUDA lane can use NVIDIA
features directly. Its Vulkan lane can lower the same source to SPIR-V
and choose from capabilities the device exposes. The same semantics
allow per-target lowering and prepared graph policies.

## Production work in order

1. Derive scalar copy effects from the emitted kernel image and keep
   them alongside its layout and launch requirements. A scheduler
   counter can govern dispatch without occupying a device input.
   A raw BAD kernel or opaque image needs declared effects or a
   conservative copy path. Qualify the change with poisoned counter
   slots, differing values across frames and real reads that must
   retain their updates.
2. Record frame transfers with their graph. The session owns pinned
   staging until completion and can hand the caller's input buffer
   back after taking a snapshot. Device state advances in source
   order. A read publishes only after completion succeeds. Failure
   and capacity controls must cover partial submission, stale
   bindings and reuse before completion.
3. Derive the largest safe interval from host observations, device
   guards, staging capacity and each backend's capabilities. A guard
   that consumes device state on the host ends the current interval.
   Replay requires a compatible image, geometry and binding set.
   Verify the full and partial observation groups and record how
   many submissions and waits actually occurred.
4. Qualify the result on a latency-sensitive stream, a memory-heavy
   stencil and a compute-heavy reduction. On NVIDIA use equivalent
   observation and batching rules in the hand-written baseline. Run
   the portable source on Intel or AMD hardware before making a
   second-vendor claim. Track throughput, tail latency, bytes moved,
   actual waits, and the output oracle for each geometry.
5. Render the derived effects and barriers in the reactor diagram.
   A wait should name its reason and the relevant source operation.
   A trace should distinguish the recording from a fresh batch and
   show which copies crossed the device boundary.

## Follow-up hypothesis

At period ten the first graph experiment reduced host waits but lost
throughput. Test a separate variant that keeps every background update
and omits the summary nodes whose results are overwritten before any
host observation. In this fixture the summary node only reads the
change flags and writes the summary. Neither the background update
nor any intervening guard consumes the summary. Keep both kernel
images and every input copy. Apply the same freedom to the
hand-written comparator. This tests observation-dependent liveness
separately from changing launch count.


## RTX 3060 results

Each experiment ran 16 randomized paired rounds on the same physical
RTX 3060. Each process advanced 31 frames with new inputs, checked every
observed summary against the CPU reference and checked all 256 final
background cells. The ten-frame schedule observed frames 10, 20, 30
and 31. Every variant passed both cadences and rejected a deliberately
wrong reference. Generated modes used the exact `37a6b6f58` device images
from the earlier transfer experiment. Hand-written modes had the same
freedom to group transfers and dispatches and to elide unobserved
summaries. All modes used the same projection layout and pinned input
slots. The generated variant retained the poisoned unused counter slots.

| Schedule at period ten | Generated frames/s | Hand-written frames/s | Generated steady p95 |
|---|---:|---:|---:|
| Launch and wait every frame | 101,097 | 102,292 | 109.2 µs |
| Launch every frame, wait at observation | 91,958 | 89,341 | 142.2 µs |
| Launch and wait once per group | 80,697 | 85,051 | 141.0 µs |
| Group with only observed summaries | 104,156 | 108,281 | 98.8 µs |

The table is from the second experiment, which included summary elision.
The first experiment also found ordinary grouping slower than synchronous
per-frame replay in all 16 generated and all 16 hand-written pairs.
In the second experiment it lost in 14 pairs for each implementation.
The p95 uses 32 full, noninitial observation intervals and excludes the
one-frame tail. Setup and the final background verification were outside
the timing windows.

The separate Nsight traces below checked actual API calls and device
work. All rows performed 31 input uploads and four summary readbacks.
Ordinary grouping did the same 62 kernels in the same total kernel time
as synchronous replay. The traced host-to-device copy time rose from
14.3 µs over the run to 36.7 µs. This identifies a change in transfer
behavior in the traced run. The trace does not establish why the longer
graph loses throughput in the uninstrumented benchmark.

| Generated schedule | Graph launches | Stream waits | Kernel launches | Total GPU kernel time |
|---|---:|---:|---:|---:|
| Sync | 31 | 31 | 62 | 78.8 µs |
| Per-frame launches with grouped waits | 31 | 4 | 62 | 78.6 µs |
| Ordinary grouping | 4 | 4 | 62 | 78.8 µs |
| Grouping with summary liveness | 4 | 4 | 35 | 44.7 µs |

Once the 27 overwritten summaries were removed, generated grouping
improved 1.29× in all 16 pairs compared with the same graph executing
every summary. It was 1.03× faster by the median paired ratio than
the synchronous generated baseline, and won 11 of 16 pairs. The hand
baseline also improved 1.29× against its unpruned grouped graph. With
identical summary pruning, generated throughput was 0.95× the hand
baseline by the median paired ratio. That puts them close on this
fixture and leaves a measurable difference under equivalent scheduling.

Prioritize proof of which work is observable and keep both submission
schedules available to each backend. Choose a larger graph when it
removes device work or its cost is justified by measured results at the
target geometry. This experiment did not change the production
scheduler. Both installed devices report NVIDIA's vendor ID. Intel and
AMD device qualification remains open.

The source, generated images, raw samples, and trace summaries are in
`target/portable-gpu-observation-graphs/reproduction.tar.gz`. Archive
SHA-256 `3ac886733466b440dd611253a184e2e82b5eadfa6dc516cac721973bcd4a5765`.
