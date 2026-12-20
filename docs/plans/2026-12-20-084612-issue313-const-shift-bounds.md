---
schema: "codex-work-plan/v1"
created_at: "2026-12-20T08:46:12+01:00"
timezone: "Europe/Amsterdam"
status: "completed"
baseline_commit: "69b3f842d46bd12063c92cba0a6e092d89d5023b"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-20-080021-stability-batch-328-327-314-326.md"]
---

# issue313-const-shift-bounds

## Purpose

Restore identical --verify-bodies proof coverage when contract bounds are written with constant shift expressions such as 1 << 52.

## Approach and alternatives

Make the body prover's constant-word boundary fold the same pure integer operations already recognized by symbolic evaluation and SMT encoding, then consume that folded value when extracting comparison bounds. Keep out-of-range shifts, division by zero, and other unmodelled forms symbolic/undecidable rather than inventing a proof.

- Add a one-off shift match to literal_word only. Rejected because constant arithmetic appears in preconditions, guards, postconditions, and result-bound summaries; one site would leave the same representation-dependent gap elsewhere.

## Scope and documentation

briev-verify symbolic/SMT/verify constant folding and bound extraction; focused unit and compiler CLI regressions; verifier arithmetic architecture note and BUGS.md entry if applicable. Preserve unrelated concurrent verifier edits.

## Verification

- Reproduce issue #313 before/after with the exact probe_mantissa contract and compare --verify-report own-proof counts; add positive and negative controls for constant shifts in preconditions/posts and unmodelled shift counts; run briev-verify tests, cargo build, and the applicable quick/full gates.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-20T08:46:12+01:00 — Plan created before implementation.

- 2026-12-20T11:14:07+01:00 — Completed #313. A shared `const_eval` constant-word folder now feeds bound extraction, symbolic evaluation and SMT encoding with checked bitwise/shift arithmetic; unmodelled divide/remainder-by-zero, MIN/-1 and out-of-range shifts stay symbolic. Evidence: exact issue probe proves identically to decimal bounds (`tests/issue313_const_shift_bounds.rs`), verifier unit and SMT tests pass, quick gate 4726/4726, full gate 5388 passed / 22 skipped.
