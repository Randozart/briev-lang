---
schema: "codex-work-plan/v1"
created_at: "2026-12-14T11:46:51+01:00"
timezone: "Europe/Amsterdam"
status: "completed"
baseline_commit: "07ad74167c5c2b9c3eed98b469a58958d90efd3c"
supersedes: []
superseded_by: []
related: []
---

# record-rbv-reactive-node-bugs

## Purpose

Record the two Rendered Briev node failures found while building the thermal monitor.

## Approach and alternatives

Add one open BUGS.md entry with a standalone reproducer, a top-level variation, observed results and acceptance checks.

- Keep both symptoms in one entry because the same component and browser interaction reproduce them. Track the dispatch and code-generation behavior separately within that entry.

## Scope and documentation

BUGS.md and this documentation plan. The compiler and its contracts are unchanged.

## Verification

- Build both minimal files, click Next sample in Chromium, confirm the top-level diagnostic, and check links and the staged diff.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-14T11:46:51+01:00 — Plan created before implementation.

- 2026-12-14T11:47:15+01:00 — The member reproducer built and Chromium confirmed that the reading changed from 61 to 82 while the latch stayed hidden. The top-level variation exited 101 with the recorded field access panic. The BUGS.md entry includes both sources and preserves the concurrent stdlib entry.
