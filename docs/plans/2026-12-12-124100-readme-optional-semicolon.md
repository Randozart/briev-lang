---
schema: "codex-work-plan/v1"
created_at: "2026-12-12T12:41:00+01:00"
timezone: "Europe/Amsterdam"
status: "completed"
baseline_commit: "407b7ec138f7cb6ac6915f53c6985b8ea648815f"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-12-122224-readme-writing-briev.md"]
---

# readme-optional-semicolon

## Purpose

Show both accepted endings for a brace-delimited function in the README and explain the style choice.

## Approach and alternatives

Place a short, copyable pair directly beneath the brace and indentation screenshots. Change only the trailing semicolon between the two snippets.

- Use text snippets for the one-character difference so the reader can copy and inspect them directly.

## Scope and documentation

Root README and this plan. No syntax, screenshot or compiler changes.

## Verification

- Extract both exact README snippets, append the same caller, build them with the current compiler and assert equal native output of 42. Check the README diff and local links.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-12T12:41:00+01:00 — Plan created before implementation.

- 2026-12-12T12:41:26+01:00 — Extracted both exact README snippets, attached the same caller and verified both native binaries print 42. The snippets differ only by the optional semicolon. Checked local links in the touched section and the staged diff.
