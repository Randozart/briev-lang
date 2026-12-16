---
schema: "codex-work-plan/v1"
created_at: "2026-12-16T16:53:21+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "227bd632e98227650ab187296635f6c879ecc992"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-16-163907-concurrency-gpu-first-integration.md"]
---

# native-element-atomic-qualification

## Purpose

Qualify the native AtomicAddAt# boundary for #276 without changing pointer atomics.

## Approach and alternatives

Reuse checked array element address derivation and the pointer atomic ordering mapper. Carry the array binding, element width and bounds proof through checked lowering. Reject unsupported shapes before LLVM emission; implement one RMW as the first slice.

- No alternative selected yet; record any material tradeoff before implementation.

## Scope and documentation

Identify affected files, contracts and documentation before implementation.

## Verification

- The positive runtime test must return the old element, update only the selected element, and pass LLVM verification with relaxed and default orderings in both modes. Reject invalid operand shapes and trap negative and upper-bound runtime indices before an access. Check that the pointer atomic and worker tests still pass.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-16T16:53:21+01:00 — Plan created before implementation.
