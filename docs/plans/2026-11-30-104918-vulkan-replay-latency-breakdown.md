---
schema: "codex-work-plan/v1"
created_at: "2026-11-30T10:49:18+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "d9a9ac8ed78fe257389c1526586e662459db8095"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-11-30-101451-vulkan-replay-cuda-graph.md"]
---

# vulkan-replay-latency-breakdown

## Purpose

Localize the Vulkan replay gap against the CUDA Graph on the same RTX 3060 and test an intervention against the measured bottleneck.

## Approach and alternatives

Measure host staging, submission, completion wait and publication with a common clock. Collect upload, dependent dispatches and readback as separate device intervals in an instrumented pass. Compare against an uninstrumented latency control and avoid summing overlapping host and device time. Choose an intervention after profiling. Candidate controls include bounded fence polling and different legal staging placements; preserve serial completion and caller-visible outputs.

- No alternative selected yet; record any material tradeoff before implementation.

## Scope and documentation

Extend the existing benchmark and record results. Keep production compiler and runtime behavior unchanged during attribution. Run both existing work sizes and keep Vulkan-only operation available.

## Verification

- Run native baseline and after sweeps. Match hardware UUID, generated shader bytes, copy sizes and CPU oracle. Require finite positive timestamp intervals and both omission controls. Use interleaved clean A/B runs to test the chosen intervention. Refute a gain that requires weaker completion, invalid results, different work, or timing instrumentation. Run build, quick, conformance and Praetor.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-11-30T10:49:18+01:00 — Plan created before implementation.
