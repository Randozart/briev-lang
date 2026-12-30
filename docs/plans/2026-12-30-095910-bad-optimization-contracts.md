---
schema: "codex-work-plan/v1"
created_at: "2026-12-30T09:59:10+01:00"
timezone: "Europe/Amsterdam"
status: "completed"
baseline_commit: "00f367e7de974ec4b3f57e6b976508bd1dc061ed"
supersedes: []
superseded_by: []
related: []
---

# bad-optimization-contracts

## Purpose

Extend the progressive specialization draft with the agreed low-level controls, optimization objectives and verifiable resource budgets.

## Approach and alternatives

Keep one design document. Separate hints, semantic effects, exact instructions, compiler goals and checked bounds. Avoid implying new compiler support or benchmark results.


## Scope and documentation

Extend [the proposal](../architecture/bad-progressive-specialization.md) following [the data and machine surface plan](2026-12-30-095350-bad-data-and-machine-surface.md). Preserve other work. No implementation, SPEC or scheduling changes.

## Verification

- Check all proposed topics, illustrative budget arithmetic and failure cases, Markdown structure, local links and scoped diff.

## Results and evidence

Save checks in /tmp/bad-optimization-095910. Run Python consistency checks, scoped git diff --check and Lychee offline with fragments.

## Change history

- 2026-12-30T09:59:10+01:00 — Plan created before implementation.

- 2026-12-30T10:00:39+01:00 — Extended the draft through hardware controls, goals, evidence rules and Academy applications. Illustrative numbers and syntax are marked as such. No compiler or benchmark claims.
