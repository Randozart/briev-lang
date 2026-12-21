---
schema: "codex-work-plan/v1"
created_at: "2026-12-21T15:56:54+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "595267cbd928fdf52521c971acb6df6158638d21"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-21-151239-sixteen-checked-compiler-lanes.md"]
---

# checked-consumers-and-feedback

## Purpose

Delegate 16 parallel assignments on 595267cbd. Move validated HIR decisions to consumers and identify measured performance changes.

## Approach and alternatives

Tool-free DeepSeek Flash implementation drafts and independent reviews during frozen full gate. Integrate validated changes after pushing parent. Reject stale, guessed or divergent results. Separate timed experiments from concurrent builds.

- Avoid speculative optimization. Require clean complete before and after tables and IR experiments before production speed changes. Baseline 168 programs, 7 concrete route gaps and 1344 deferred cases. Prior runtime 25 wins of 42 at d6333372d is historical only.

## Scope and documentation

Width and representation routes, specialization, checked consumers, aggregate ABI, frontend work, dependencies, scheduling, interpreter, receiver and lifetime proofs, liveness, loops, C gaps, version tracking and GPU transfers. Update relevant contracts and bug records. Preserve rationale and prior controls.

## Verification

- Force failures, inspect emitted IR, run focused controls, build, quick, complementary conformance, Praetor delta, docs and full before pushing. Device correctness before any GPU optimization. Keep private logs outside repo.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-21T15:56:54+01:00 — Plan created before implementation.
