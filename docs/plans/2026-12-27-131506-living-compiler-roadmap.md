---
schema: "codex-work-plan/v1"
created_at: "2026-12-27T13:15:06+01:00"
timezone: "Europe/Amsterdam"
status: "completed"
baseline_commit: "bcb8d8e85df83dabe91af4bf7f78e2ce7811e4d3"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-26-195257-native-stability-hir-programme.md", "docs/plans/2026-12-27-091939-hir-lifetime-proofs-and-resource-demand.md"]
---

# living-compiler-roadmap

## Purpose

Make docs/ROADMAP.md the current index for delivery and evidence. At bcb8d8e85 the opening snapshot predates the lifetime fixes and current batch.

## Approach and alternatives

Keep one status per existing ID, link syntax and qualification evidence and assign maintenance to the integrator in AGENTS.md. Retain dated plans as history. A second tracker or automated inference from test counts would invite drift. No language, compiler or source comment changes.

Retain the original programme for rationale. The living queue takes precedence for scheduling.

## Scope and documentation

Update docs/ROADMAP.md, the two undated plan indexes and AGENTS.md. Preserve dated records, the SPEC and all acceptance criteria.

## Verification

- Compare all 66 IDs and acceptance criteria with HEAD, check 16 assignments and syntax coverage, verify local links and inspect scoped diff.

## Results and evidence

Use git diff --cached --check, a comparison with the previous tables and the offline Lychee gate. Keep verification logs outside the repository under ~/.cache/briev-roadmap-131506.

## Change history

- 2026-12-27T13:15:06+01:00 — Plan created before implementation.

- 2026-12-27T13:17:24+01:00 — Linked both indexes to the roadmap, added per-ID status and the 16 proposed slots, recorded evidence and assigned maintenance. Validate the isolated documentation diff against bcb8d8e85 to exclude unrelated local edits.
