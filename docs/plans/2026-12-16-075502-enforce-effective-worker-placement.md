---
schema: "codex-work-plan/v1"
created_at: "2026-12-16T07:55:02+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "c9dfff0c3824c52360e11d9fa475761a13e6130c"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-16-073116-ordered-threaded-eligibility.md"]
---

# enforce-effective-worker-placement

## Purpose

Close the issue #270 worker-zero race-check gap while eligibility still samples live state.

## Approach and alternatives

Compare every reactive node using the same effective worker lookup as native emission. Preserve explicit pin metadata. Replace the smoke reporter with a worker-local output and verify the worker pool and guards still execute.

- Treating implicit worker zero as exempt permits equivalent programs to evade the same race check by removing a pin. Moving the existing reporter to worker one just moves its cross-worker read.

## Scope and documentation

Frontend ThreadPlan, native dispatch placement, SPEC §12.1a, BUGS and threaded fixture rationale.

## Verification

- Baseline c9dfff0c3 accepts both default and explicit-any worker-zero conflicts. Both must fail with the explicit-worker diagnostic; disjoint and same-worker controls must pass. Check generated worker ticks and runtime output, quick, complementary conformance, build, Praetor, HIR and deterministic LLVM.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-16T07:55:02+01:00 — Plan created before implementation.

### Initial qualification

Both baseline programs compiled on c9dfff0c3. Evidence and final gate logs are in `/tmp/briev-worker-zero.xA0nZ1`. The smoke now checks a worker-local observable result and the emitted placement of the unpinned worker-zero node. The ordered eligibility phase remains in the parent plan.
