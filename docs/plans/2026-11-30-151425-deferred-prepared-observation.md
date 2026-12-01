---
schema: "codex-work-plan/v1"
created_at: "2026-11-30T15:14:25+01:00"
timezone: "Europe/Amsterdam"
status: "active"
baseline_commit: "df7c03166c91f2d508bb4efa87848f1dc87eb4b5"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-11-30-145124-streaming-frame-baseline.md", "docs/plans/2026-11-30-144935-stateful-gpu-streaming.md"]
---

# deferred-prepared-observation

## Purpose

Queue prepared reactor steps until a host observation and validate the streaming workload.

## Approach and alternatives

Reuse the generated prepared command order on Vulkan. Snapshot uploads into the command sequence, drain on observations and capacity or unsupported operations, and latch failures. Keep replay restricted to synchronous batches.

Use bounded inline uploads over the existing Vulkan command recorder. A background thread or asynchronous publication adds session ownership and lifetime concerns. The first implementation can avoid both by doing GPU submission at an observation boundary.

## Scope and documentation

Extend the prepared import bridge and Vulkan recorder. Document enqueue, wait, error publication and early completion. Preserve existing operation IDs.

## Verification

- Verify both observation periods, overwrite and failure controls, actual completion counts, paired comparator, quick gate, conformance, build, backend determinism and Praetor.

## Results and evidence

The device gate records the synchronous and deferred counts for the same 31-frame geometry. A reduction in completions without a throughput improvement would direct the next experiment to device work and transfer costs.

## Change history

- 2026-11-30T15:14:25+01:00 — Plan created before implementation.

## Completion contract

The [streaming baseline](2026-11-30-145124-streaming-frame-baseline.md)
establishes the CPU oracle and synchronous comparator. The first deferred
implementation supports Vulkan prepared sessions. The existing bridge owns
a bounded queue under its session lock. Upload commands own byte snapshots.
Vulkan barriers order uploads and dispatches over the resident projection.
Read, wait, synchronous execute and close drain queued work. Device guard,
capacity and transfers that exceed the inline update limit can drain early.
A failed submit is never retried. A read publishes only after both the drain
and the readback succeed. The fault-injection control wraps the real submit
symbol in an example-only test binary.

The opt-in wait trace names read ports and forced completion reasons. Timing
samples exclude the trace, setup, final state read and teardown. The
independent CUDA Graph comparator uses distinct pinned input slots during a
deferred interval and waits before reusing them.

## Verification commands

Run the streaming device gate with the current compiler, both CUDA Graph
observation policies, explicit wait and failure controls, and the forced
capacity boundary. Save outputs under `target/deferred-observation/`.
Run quick, source conformance, build, Praetor, full IR determinism and the
installed Clang matrix before the commit. Compare timed intervals only after
the oracle passes and pin both implementations to one physical GPU.

## RTX 3060 results

The native workload and the independent CUDA Graphs workload passed the
summary and final-state oracles in every configuration. In the deferred
ten-frame case, the 31 frames completed in four batches. The prepared
bridge trace counted 10 total completion points, including input seed and
output transfers, down from 67 with synchronous execution. The corresponding
period-one counts were 64 and 94.

The timings below use 12 randomized paired rounds on one physical RTX
3060, pinned by device UUID in the measurement build. Each process
timed 31 frames. Throughput is the median over processes of 31 divided
by the sum of their observation intervals. Tail latency is the nearest-rank
95th percentile over full, noninitial observation intervals. The ten-frame
tail uses 24 intervals and excludes the final single-frame partial group.
The trace and setup were outside the timed intervals.

| Implementation | Frames per observation | Deferred | Median frames/s | First interval median | Steady interval p95 |
|---|---:|---|---:|---:|---:|
| Briev Vulkan | 1 | No | 8,872 | 979 µs | 108 µs |
| Briev Vulkan | 1 | Yes | 11,837 | 873 µs | 92 µs |
| Briev Vulkan | 10 | No | 10,849 | 1,570 µs | 751 µs |
| Briev Vulkan | 10 | Yes | 18,762 | 1,114 µs | 285 µs |
| CUDA Graphs | 1 | No | 60,205 | 29 µs | 17 µs |
| CUDA Graphs | 1 | Yes | 60,300 | 29 µs | 17 µs |
| CUDA Graphs | 10 | No | 106,446 | 103 µs | 105 µs |
| CUDA Graphs | 10 | Yes | 89,085 | 109 µs | 135 µs |

Deferred Vulkan delivered 1.73× the synchronous Vulkan throughput at
period ten. The corresponding CUDA Graphs comparator remained 4.75×
faster than deferred Vulkan. CUDA Graphs in this comparator launches one
graph per frame and uses a pinned slot per in-flight deferred frame.
The results describe this 256-pixel workload and these implementations.
The raw samples are in
`target/deferred-observation/measurement/timings.json`; the CUDA and
Briev sources and timing output contract are in the streaming example.
