---
schema: "codex-work-plan/v1"
created_at: "2026-12-14T15:25:46+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "e478e5e77b4d8ad450ccb53b85c40d80d7a9a864"
supersedes: []
superseded_by: []
related: []
---

# threaded-process-exit

## Purpose

Restore process-wide endprogram and fatal exits for threaded Linux programs.

## Approach and alternatives

At af39c08d3 three pinned fixtures printed 6/42/9 then timed out. Changing only exit_prog from thread to process exit in emitted IR produced identical outputs with status 0. Use the existing named syscall in the stdlib, preserve flush and status, bound test subprocesses. Update BUGS and affected IR pins after review.

- Changing barriers is contradicted by the single-syscall A/B; a harness timeout alone hides the runtime bug.

## Scope and documentation

Stdlib and threaded regression tests, no scheduler or language contract change.

## Verification

- Require three completed threaded executions, fatal and nonzero status checks, IR snapshot diff, quick, build, conformance and Praetor.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-14T15:25:46+01:00 — Plan created before implementation.
- 2026-12-14 — Staged stdlib: three linked fixtures completed with 6, 42 and 9. Both fatal paths printed their own diagnostic and returned 1. Compare snapshots against the exit-only change and run the paired enum regressions before committing.
- 2026-12-14 16:28 CET — Combined with #245/#247. Build, conformance, 4,226 library tests and 179 quick integrations passed. ABV passed serially after two failures under contention. Praetor still reports complexity debt. Three matched-stdlib binaries unchanged (ws_frame, fsm_dispatch, ring_buffer_runtime). Full validation remains separate.
