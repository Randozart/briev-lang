---
schema: "codex-work-plan/v1"
created_at: "2026-12-16T22:37:26+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "1819c0170dc85e928aa0dbc79e91f076f4d60a53"
supersedes: []
superseded_by: []
related: []
---

# bad-preservation-proof-golden

## Purpose

Reconcile the raw BAD assembly golden with the landed body-evidence proof change aef52521b, which blocks the full gate.

## Approach and alternatives

Generate into a temporary directory, require identical instructions on all four targets, then update only the proof comment. Existing negative contract tests preserve rejection coverage.

- No alternative selected yet; record any material tradeoff before implementation.

## Scope and documentation

Identify affected files, contracts and documentation before implementation.

## Verification

- Run the same assembled raw golden test against the baseline and proposed fixtures. Inspect all four outputs and run the existing body-evidence rejection test. Retain all other raw goldens byte-for-byte.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-16T22:37:26+01:00 — Plan created before implementation.

- 2026-12-16T22:38:13+01:00 — At cf493650c plus the reactor work, the raw golden test failed on the previous x86 proof comment. With the new proof comment it passes across x86-64, AArch64, RISC-V and Thumb. The diff changes only one assembly comment in each raw_contract fixture. Both existing preservation rejection tests pass. Logs are under /tmp/briev-atomic-276/bad-*.log.
