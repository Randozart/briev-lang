---
schema: "codex-work-plan/v1"
created_at: "2026-11-30T14:14:32+01:00"
timezone: "Europe/Amsterdam"
status: "active"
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
