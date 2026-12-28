---
schema: "codex-work-plan/v1"
created_at: "2026-12-28T11:26:37+01:00"
timezone: "Europe/Amsterdam"
status: "completed"
baseline_commit: "56f6a5d918e50e88fa28741e8ddac4c36fa91db2"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-27-170102-inferred-graphics.md"]
---

# intrinsic-interpretation

## Purpose

Document shared mathematical intent and domain-specific interpretations in SPEC §17.5 and an architecture ledger. Baseline 56f6a5d91, concurrent compiler edits excluded.

## Approach and alternatives

Extend the lane inventory with a staged design. Avoid a universal operation table that conflates domain meaning with instruction selection. Reject shared entries if shapes, effects or numerical contracts cannot be reconciled. No compiler changes.

- No alternative selected yet; record any material tradeoff before implementation.

## Scope and documentation

Identify affected files, contracts and documentation before implementation.

## Verification

- Check the prose diff, links and graphics sources, then run changed-scope evidence on an isolated checkout under /scratch/briev-builds/intrinsic-docs. No new executable examples.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-28T11:26:37+01:00 — Plan created before implementation.

- 2026-12-28T11:28:30+01:00 — SPEC and initial ledger distinguish graphics primitives, domain interpretations and proposed shared helpers. Checked links and source dispatch. Final diff, links and evidence in /scratch/briev-builds/intrinsic-docs.
