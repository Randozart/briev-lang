---
schema: "codex-work-plan/v1"
created_at: "2026-12-14T09:09:46+01:00"
timezone: "Europe/Amsterdam"
status: "completed"
baseline_commit: "fac855563aaf020c7529f9d376fb09a94795599b"
supersedes: []
superseded_by: []
related: []
---

# representation-freedom

## Purpose

Clarify what a Briev program can rely on when storage varies or disappears.

## Approach and alternatives

At fac855563 the spec already rejects canonical layout. Make per-value compatibility, observation and elimination explicit.

- A uniform layout per type would simplify projections but prevent independent choices for separate values.

## Scope and documentation

SPEC §2.1, architecture type facts and AGENTS.md. Preserve source comments and behavior.

## Verification

- Review against §§2.1 and 17.2, check the targeted diff and local links with git diff --check and offline Lychee. Keep logs in /tmp/briev-representation-review.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-14T09:09:46+01:00 — Plan created before implementation.

- 2026-12-14T09:10:28+01:00 — Clarified the existing semantics in SPEC §2.1, AGENTS.md and type-facts.md. Checked the observation rule against src/analysis/coll_storage.rs and tests/storage_class_reflection.rs. Both new links passed offline Lychee. No compiler behavior or runnable examples changed.
