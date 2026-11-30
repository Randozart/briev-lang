---
schema: "codex-work-plan/v1"
created_at: "2026-11-30T17:34:41+01:00"
timezone: "Europe/Amsterdam"
status: "completed"
baseline_commit: "37a6b6f58dd5774178a1012c771604e64e3374bc"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-11-30-170404-ptx-affine-streaming.md", "docs/plans/2026-11-30-151425-deferred-prepared-observation.md"]
---

# cuda-streaming-transfer-graph

## Purpose

Measure the effect of moving frame transfers inside the CUDA graph while holding Briev kernel images and geometry constant.

## Approach and alternatives

Compare separate synchronous copies around compute replay with a frame graph that includes the same copies. Use the same generated kernel bytes, scalar updates, GPU and host observation cadence. Keep the experiment outside the production runtime pending evidence.

Use split copies from both pageable and pinned memory to distinguish buffer staging from the graph boundary. Measure a separate scalar-elision variant only after establishing the controlled transfer comparison.

## Scope and documentation

Qualify a standalone benchmark against the generated Briev images. A runtime integration needs to preserve per-port buffer lifetime, ordered state, and error publication at readback. This experiment uses one completed graph per frame.

## Verification

- Check both summary schedules and final resident state, inject a wrong-reference control, interleave randomized pairs, and record kernel, device-span, and host timings.

## Results and evidence

See the two paired comparisons below. The harness, images, raw timings, and profiler reports are retained under `target/cuda-streaming-transfer-graph/`.

## Change history

- 2026-11-30T17:34:41+01:00 — Plan created before implementation.

## Follow-up variant

The controlled transfer comparison keeps the two scalar updates emitted
by the prepared bridge. Qualify a separate variant that removes those
copies from the fused graph. Seed their device slots with nonzero values
and hold the kernel images constant. The fixture's PTX uses a hardware
work-item ID. A mismatch with the CPU oracle rules out removing the
copies on this workload. This experiment only informs a future proof of
device scalar liveness for the compiler.


## Results on the RTX 3060

Each of the two experiments used 16 randomized paired rounds on the same
physical GPU. Every case advanced 31 identical frames and checked all
observed tile counts and all 256 final background cells. A deliberately
wrong oracle failed in every experimental mode. The device images were
extracted from the release-generated runner at `37a6b6f58`. The split and
fused modes replay identical compiled kernels with the same launch
geometry and scalar writes. In the scalar-elision mode only the two
eight-byte scheduler counter copies were removed. Their device slots were
seeded with nonzero byte patterns before timing.

These medians are from the second experiment, which included all six
modes. Throughput is the per-process frame count divided by the sum of
its observation intervals, then summarized across processes. The first
measurement includes the first completed frame. The experimental graphs
are set up before the interval starts. The stock Briev path does work
such as lazy seed and recording during the first interval, so its
comparison with the standalone prototype includes host and runtime
differences. P95 uses full, noninitial observation intervals.

| Synchronous implementation | Frames/s at period 1 | Frames/s at period 10 | Period-10 p95 |
|---|---:|---:|---:|
| Stock Briev CUDA | 35,831 | 44,194 | 142.7 µs |
| Split copies | 50,664 | 66,757 | 138.9 µs |
| Split copies with pinned buffers | 47,809 | 59,387 | 189.7 µs |
| Fused graph with pinned buffers | 52,331 | 76,852 | 134.9 µs |
| Fused graph with scheduler copies removed | 59,940 | 105,919 | 91.0 µs |
| Hand-written CUDA Graphs | 59,955 | 106,022 | 105.9 µs |

At period ten, moving the transfers into the graph improved throughput
1.28× by the median paired ratio against the pinned split mode. It
improved throughput 1.15× against pageable split, with a win in 16 of 16
pairs for each comparison. The first experiment independently measured
a 1.14× gain against pageable split. Omitting the scheduler counter
copies improved the fused graph by another 1.38× by the median paired
ratio and won all 16 pairs. The resulting prototype and hand-written
graph were effectively tied on this workload. The prototype won seven
pairs, with a median paired throughput ratio of 0.996×.

## Where the time went

Separate Nsight Systems runs traced 31 frames with four observations.
The split harness made 66 stream synchronization calls plus 35 standalone
blocking frame copies. The fused harness made 31 synchronization calls
and captured the same copies. Both traced runs executed 62 generated
kernels in about 79 µs total, or about 2.5 µs per frame of kernel time.
The GPU copy time also stayed near 40 µs over the 31 frames. The timing
gain therefore came with fewer host completion boundaries and essentially
the same GPU work. Trace overhead makes the profiled API times unsuitable
as throughput samples.

The prepared bridge's reflected field table includes scheduler counters
`i` and `j`. It copies these scalar fields before dispatch even though
the two generated kernels take their work-item indices from hardware.
Removing these updates reduced the traced host-to-device copies from 93
to 31. The production path needs emitted-kernel scalar effects to prove
which updates can be removed. It also needs graph-owned pinned staging so
a caller's input can be reused safely and results are published only after
successful completion. A new result can be measured against the same
images and cadence before changing kernel geometry.

The local reproduction bundle is
`target/cuda-streaming-transfer-graph/reproduction.tar.gz`.
It contains the harness, raw timing data, the two kernel images and their
hashes, and instructions. Archive SHA-256
`5eacfd117e7eff891e093c35c846b08773150a6f4d424492024e33b79e079379`.
