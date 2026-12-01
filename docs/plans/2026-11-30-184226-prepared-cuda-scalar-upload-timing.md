---
schema: "codex-work-plan/v1"
created_at: "2026-11-30T18:42:26+01:00"
timezone: "Europe/Amsterdam"
status: "completed"
baseline_commit: "e1803d351fdb4d7ccdf9512cc7c188e58032ac9c"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-11-30-180742-ptx-image-scalar-effects.md"]
---

# prepared-cuda-scalar-upload-timing

## Purpose

Measure the throughput and observation latency of the prepared CUDA scalar-copy optimization on the RTX 3060.

## Approach and alternatives

Run 24 randomized paired rounds of the prior and current release-built streaming hosts at periods 1 and 10; rerun the hand-written CUDA Graphs comparator alongside them. Measure the hosts' built-in monotonic intervals with tracing disabled. Preserve raw timings and record the result in the GPU streaming research log.

- Separate the effect from launch order and GPU drift by interleaving instead of comparing the previous research medians directly.

## Scope and documentation

Measurement and documentation only. Same workload, 31 frames, hardware, compiled device images and correctness oracles. Trace-checked baseline is two dispatches plus two scalar uploads per batch, versus two dispatches after the change. Prior timings are context only.

## Verification

- Check byte identity of generated CUDA images, assert the selected CUDA device and complete oracle for both cadences on each binary, and check every timed run. Zero or negative paired improvement falsifies a speedup for that cadence. Verify documentation diff and links.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-11-30T18:42:26+01:00 — Plan created before implementation.

## RTX 3060 results

2026-11-30. The stock release-built host used compiler `37a6b6f58`,
whose compiler, config, library, and streaming example trees match
the parent of `e1803d351`. Both Briev hosts embedded the same CUDA
images. Trace-checked qualification ran on driver 620.73.04 with four
commands per compute batch before the change and two after it.

The host timers cover 31 frames from the first frame through the last
summary readback, including any lazy first-frame work. The program
checks the summaries and all 256 final background cells on every run.
Timers exclude setup before the frame loop, final background readback
and teardown. The hand-written comparator records its graphs before
the timer starts. All runs use synchronous completion and disable
tracing during timing. P95 excludes the first interval and a partial
final interval at period ten, leaving 720 and 48 full steady
observations respectively across 24 rounds.

| Readback cadence | Implementation | Median frames/s | Steady interval p95 |
| --- | --- | ---: | ---: |
| Every 1 frame | Briev CUDA before | 35,815 | 25.0 µs |
| Every 1 frame | Briev CUDA with scalar effects | 41,412 | 22.5 µs |
| Every 1 frame | Hand-written CUDA Graphs | 59,735 | 17.4 µs |
| Every 10 frames | Briev CUDA before | 44,965 | 138.9 µs |
| Every 10 frames | Briev CUDA with scalar effects | 52,924 | 107.0 µs |
| Every 10 frames | Hand-written CUDA Graphs | 106,094 | 92.4 µs |

The median paired throughput gain was 1.161× at period one and
1.183× at period ten. Each won all 24 pairs. Bootstrap 95% intervals
were 1.146–1.187× and 1.155–1.194×. The trace qualification, timing
harness, data, and binary hashes are under
`target/ptx-image-scalar-effects/timing/`.

- 2026-11-30T18:44:25+01:00 — Completed 24 randomized paired rounds at both observation cadences. Both paired improvements held in all 24 rounds. Recorded device and oracle qualification, scope limits and raw evidence.
