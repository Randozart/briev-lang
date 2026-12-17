---
schema: "codex-work-plan/v1"
created_at: "2026-12-16T22:14:52+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "f48da7c89b899f3579fb00fd07361f8c372ee75a"
supersedes: []
superseded_by: []
related: []
---

# explain-accelerator-eligibility

## Purpose

Start #282 with an opt-in accelerator eligibility report for counted kernel nodes.

## Approach and alternatives

Carry an explicit diagnostic option through BuildOptions and render the authoritative analysis once, before backend eligibility errors. Preserve the existing environment diagnostic for its existing callers. Keep thread and reclamation reports as subsequent slices.

- No alternative selected yet; record any material tradeoff before implementation.

## Scope and documentation

Identify affected files, contracts and documentation before implementation.

## Verification

- Compare exit statuses and ordinary diagnostics with and without --explain=accel on accepted and rejected .abv fixtures. Assert node identity, eligibility and proof reason in stderr, deterministic order and no default report. Run quick, compiler conformance, build and Praetor before publication.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-16T22:14:52+01:00 — Plan created before implementation.

- 2026-12-16T22:17:21+01:00 — The flag reports the frontend proof and file identity once per compilation unit, including imported accelerator modules. Preserve the existing environment flag. The focused CLI test checks eligible and rejected builds, unchanged exit statuses and silent defaults. Final gates and diagnostic comparison are recorded in /tmp/briev-explain-282/. Thread and reclamation explanation remain open.

- 2026-12-16T22:23:34+01:00 — DeepSeek V4.1 Flash confirmed the distinction between analysis eligibility and target capability and recommended comparing stdout bytes. The CLI test now compares stdout as well as exit status. Baseline CLI rejected the flag as unknown. Validate the isolated worktree target/accel-explain-frozen to exclude the concurrent RBV compiler changes.
