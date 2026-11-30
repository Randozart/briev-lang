---
schema: "codex-work-plan/v1"
created_at: "2026-11-30T14:14:32+01:00"
timezone: "Europe/Amsterdam"
status: "completed"
baseline_commit: "7125326a3bd78e15101bbe01a11dbb90c5f368f0"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-11-30-134118-checked-prepared-replay.md"]
---

# prepared-reactor-application-crossover

## Purpose

Find whether Vulkan beats CUDA Graphs for complete prepared-reactor work on the same RTX 3060, and at which reuse counts.

## Approach and alternatives

Use the same native .bv host and two-stage stdlib dot images as the recorded replay benchmark. Time a whole update, N executes, and final readback. Measure first use and warm reuse, and report actual session acquisition and release separately. Run randomized paired trials and report a result only where the paired evidence supports it.

Time from first input upload to final readback return. Report one-job lifetime separately because initialization and teardown can dominate it. Use separate first-use and warm processes so the one-job lifetime reflects an actual single job.

## Scope and documentation

The experiment instruments generated native code only for timing and physical device selection. Production backend and compiler sources stay at the stated baseline. Preserve the host script, recorder and raw logs in a local reproducibility bundle.

## Verification

- At baseline 7125326a3, same physical device UUID and fixed result sizes on both APIs. Check exact results at every epoch, record actual replay counts in a separate qualification pass, run a bad-output control, and preserve raw logs. A Vulkan win requires lower paired latency with consistent direction at a declared reuse count.

## Results and evidence

Raw evidence is under `target/application-crossover/benchmark/`.

## Change history

- 2026-11-30T14:14:32+01:00 — Plan created before implementation.

- 2026-11-30T14:16:47+01:00 — Use one, two, four, sixteen, sixty-four, 256, and 1024 executions per job, with a pair on the identical RTX 3060 for each first-use and warm setting. Run twelve rounds. A warm process has twelve changing-input jobs and excludes the first three. Trace counting and deliberately incorrect output expectations run in separate qualification processes. A Vulkan advantage should appear in both the process medians and paired direction before making a workload-specific claim.

## Application results

The experiment ran the same native Briev host and two `dot!` stages on
Vulkan and CUDA Graphs on RTX 3060 UUID
`c00ac391-7cb7-eac6-47b0-e42fa5dbcbff`, driver 620.73.04. The two embedded
SPIR-V images and two PTX images matched the hashes from the preceding replay
experiment. The Vulkan images passed SPIR-V validation. Each job uploads
2,048 FP32 input values and 32 FP32 weights, executes the reactor the stated
number of times with those device-resident inputs, and reads two FP32
results. The host verifies both against an independent exact formula and
changes both inputs next time.

Timing begins at the first `gpu.upload_data` call and ends when
`gpu.read_result` returns. It includes the native script loop, synchronous
completion of each execution, and host readback. It excludes input
generation and the oracle. The timing recorder takes no timestamps in the
execute loop. The first job starts in a newly prepared session. Warm
processes run 12 jobs and exclude the first three. Single-job session
lifetime includes acquisition, script work and teardown.

Across 12 paired rounds, each mode and count ran on both APIs in randomized
order. There were 336 measured sessions and 2,184 measured jobs. The main
benchmark used the ordinary prepared scheduler and recording policy. A
separate qualification pass verified the physical UUID and actual submit,
record and replay counts. One execution in a new session used a fresh batch.
Two executions used one fresh batch, one recording and one replay. Longer
qualified processes retained that recording across changing input uploads.
The compiler-linked host passed the output oracle on both APIs. A
deliberately wrong reference failed on both.

| Executions per job | First Vulkan | First CUDA | Warm Vulkan | Warm CUDA |
|---:|---:|---:|---:|---:|
| 1 | 789 µs | 81.6 µs | 97.9 µs | 21.2 µs |
| 2 | 825 µs | 303 µs | 110 µs | 29.1 µs |
| 4 | 881 µs | 325 µs | 155 µs | 45.1 µs |
| 16 | 1.05 ms | 405 µs | 329 µs | 142 µs |
| 64 | 1.81 ms | 811 µs | 1.08 ms | 526 µs |
| 256 | 4.88 ms | 2.39 ms | 4.09 ms | 2.09 ms |
| 1,024 | 18.30 ms | 8.71 ms | 17.40 ms | 8.24 ms |

First-job values are medians across processes. Warm values are medians of
per-process warm medians. CUDA was faster in every pair for every reuse
count, for both job boundaries and for the single-job lifetime. In the
warm comparison the median paired CUDA advantage was 4.39× at one
execution, 2.05× at 64, and 2.11× at 1,024. Vulkan acquisition and close
were 160.07 ms and 39.76 ms by median across single-job sessions. CUDA
acquisition and close were 118.92 ms and 48.94 ms.

For a warm job with one execution, Vulkan spent about 53.5 µs on the two
input uploads, 16.9 µs in the execute span, and 28.7 µs on readback. CUDA
spent 7.4, 8.4, and 5.4 µs respectively. At 1,024 executions, the warm
execute span alone averaged about 16.9 µs per iteration on Vulkan and
8.0 µs on CUDA, using each backend's median span. Phase medians are
independently aggregated.

There was no Vulkan crossover for this shape and policy. Reducing
Vulkan's transfer submissions addresses the fixed cost paid by short
jobs. At large reuse counts, matching CUDA also requires reducing the
cost of repeated execution and completion. These results compare two
Briev backends on one workload using synchronous `gpu.execute()`; they
do not qualify performance against a vendor-tuned CUDA application.

### Reproduce

Build the release compiler at the baseline revision. Extract the local
bundle into `target/application-crossover/benchmark/`, then run
`bash target/application-crossover/benchmark/build.sh` and
`python3 target/application-crossover/benchmark/run.py` on the named GPU.

The bundle `target/application-crossover/reproduction.tar.gz` contains the
host, measurement code, per-process logs, verified image hashes, and timing
summary. SHA-256 `9eba578ab8ac2b5543248f84cad3a676c1a506808331ebd1d7062d15aeae98c6`.

- 2026-11-30T14:18:33+01:00 — All 12 randomized rounds and correctness controls completed at all seven reuse counts. The CUDA backend won all matched first-job, warm-job and single-job lifetime comparisons. Local logs, phase data, and the benchmark harness are archived with the plan.
