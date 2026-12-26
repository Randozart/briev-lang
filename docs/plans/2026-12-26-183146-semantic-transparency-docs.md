---
schema: "codex-work-plan/v1"
created_at: "2026-12-26T18:31:46+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "47fb8268adad42911fed98280bcb4d1279a4c0b3"
supersedes: []
superseded_by: []
related: []
---

# semantic-transparency-docs

## Purpose

Consolidate the approved Briev semantic and physical transparency design before roadmap discussions.

## Approach and alternatives

Write a standalone architecture reference first. Reconcile SPEC and active guides, separating obligations, proposed spellings and observed compiler support.

- Prefer a normative SPEC plus worked architecture examples over duplicating tutorial claims about unfinished syntax. Preserve dated history and existing rationale.

## Scope and documentation

Update spec/SPEC.md, architecture guides, README and the contracts lesson. No parser, grammar tooling, source comments or runtime changes. Related: [Blood adoption](2026-12-26-blood-adoption-plan.md). The debug compiler accepts single preconditions but rejects both asymmetric defn forms.

## Verification

- Probe contracts in brievc, review cross-references, offline links, diff and documentation consumers.

## Results and evidence

SPEC is a vocab test fixture. Run quick, complementary conformance, Cargo build and link validation with logs under the local cache in briev-transparency-183146.

## Change history

- 2026-12-26T18:31:46+01:00 — Plan created before implementation.
