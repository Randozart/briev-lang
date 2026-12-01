---
schema: "codex-work-plan/v1"
created_at: "2026-11-30T18:51:20+01:00"
timezone: "Europe/Amsterdam"
status: "completed"
baseline_commit: "6c7aef2820d5e3fb32e515c14c68a111372e50f5"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-11-30-184226-prepared-cuda-scalar-upload-timing.md"]
---

# prepared-cuda-eager-frame-replay

## Purpose

Measure eager preparation and transfer-inclusive replay independently on the actual release-generated Briev frame host.

## Approach and alternatives

Relink the same generated host LLVM, CUDA kernel images and bridge with a fixture-specific experiment. Cross lazy and eager setup with split and graph-owned transfers. Record graph variants with and without the summary copy. Compare with the unchanged release and hand-written CUDA on the same RTX 3060.

- The previous standalone generated-image harness isolated device work but skipped the generated host and prepared bridge. Hold both constant here.

## Scope and documentation

Experiment first. Keep scheduler execution and validate its real command list against the recorded fixture on every replay. Preserve caller input snapshots, successful-completion publication, state across all 31 frames and final CPU oracle. Record startup separately to expose cost moved out of the frame loop. Production integration requires general metadata and safety across arbitrary host control flow.

## Verification

- Compare both cadences using randomized paired trials with the same embedded CUDA images. Validate output and final state on each run and require the corrupted oracle to fail. Profile synchronization counts. A paired ratio at or below one refutes a throughput gain for that cadence.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-11-30T18:51:20+01:00 — Plan created before implementation.

## RTX 3060 results

2026-11-30. The experiment relinked the release-generated `host.ll`
from `e1803d351` with a local bridge and CUDA runtime. The embedded CUDA
images are byte-identical. The unmodified release and the relinked
control had paired throughput ratios of 1.011× and 1.003×. Each Briev trial
ran the original generated scheduler and CPU oracle. The fused modes
checked the ordered dispatch list at every replay and published the
summary only after a successful wait. The deliberately corrupted
input failed at the first summary with exit 7.

The table reports median frame-loop throughput over 24 randomized
pairs per cadence. All modes execute synchronously.

| Implementation | Read back each frame | Read back every ten frames |
| --- | ---: | ---: |
| Current Briev release build | 42,238 fps | 55,019 fps |
| Relinked control | 42,658 fps | 55,990 fps |
| Eager preparation, split transfers | 61,887 fps | 89,849 fps |
| Lazy preparation, transfers in graph | 41,001 fps | 57,656 fps |
| Eager preparation, transfers in graph | 59,498 fps | 102,657 fps |
| Hand-written CUDA Graphs | 59,871 fps | 106,251 fps |

At period ten, eager fused replay sped up the frame loop by a median
paired 1.875× over the relinked control and 1.138× over eager split.
Both comparisons won all 24 pairs. It reached 0.971× the paired
throughput of the hand-written comparator. The remaining 21 frames
after the first observation improved 1.057× over the relinked control.
Full steady interval p95 was 93.0 µs, compared with 109.0 µs for the
current release build and 92.4 µs for hand-written CUDA. At period one,
eager split had better throughput than eager fused, while eager fused
had lower steady p95.

Eager fused preparation took a median 248.2 µs at period ten. Including
that setup, the 31-frame run took 550.9 µs, compared with 563.4 µs
for the release build and 553.7 µs for the relinked control. These are
partial startup measurements that cover seeding, staging and graph
recording. Context creation and final readback are outside them, and
the hand-written graph's setup was outside its timer.

Nsight Systems observed 68, 34 and 31 stream synchronizations in the
current Briev, eager fused and hand-written processes, respectively.
Current Briev and eager fused spent about 77 and 76 µs executing 62 GPU
kernels. Both generated paths used the same device code. Profiled API
durations were excluded from throughput calculations.

## Production implications

The experiment specializes the fixture's port layout, dispatch geometry
and observation cadence. The production design needs an ordered plan
derived from device effects and host-visible dependencies. Capture may
move before first execution when that plan is known without running
reactor effects. Graph-owned pinned staging must outlive the replay,
preserve the input snapshot, and publish output only on success.
Cost-based selection should account for expected reuse and for the
period-one result.

The local rebuild script, bridge and runtime adjustments, timing runner,
raw results, and profiler reports are under
`target/ptx-image-scalar-effects/frame-replay-experiment/`.

- 2026-11-30T18:56:39+01:00 — Completed 288 timed runs and four separate profiles. Eager full-frame replay approached the hand-written result at period ten. Including setup leaves the short-run total essentially unchanged.
