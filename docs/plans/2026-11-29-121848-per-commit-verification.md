---
schema: "codex-work-plan/v1"
created_at: "2026-11-29T12:18:48+01:00"
timezone: "Europe/Amsterdam"
status: "completed"
baseline_commit: "bc4ded69cb8751c13d1520f34b274c3ad241fd66"
supersedes: []
superseded_by: []
related: []
---

# per-commit-verification

## Purpose

Cut local verification time for prose and remove duplicate library execution for code commits.

## Approach and alternatives

Document explicit change-based selection in the active contributor instructions and reuse the existing quick gate and exact conformance test.

Use the same name filter as quick’s exclusion so future active tests in that family are covered. Keep a Cargo fallback for machines without nextest.

## Scope and documentation

Active per-commit instructions in AGENTS.md and SOUL.md. CI, push and release procedures retain their existing gates. Baseline: the last quick manifest ran 4,047 compiler library cases; full library ran 4,048.

## Verification

- Compare the quick manifest with Cargo library discovery, verify exact selection and the zero-match failure path, and check edited Markdown links and instructions.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-11-29T12:18:48+01:00 — Plan created before implementation.

- 2026-11-29T12:27:13+01:00 — During verification the checkout picked up PR 173. Against a4f4658ca, the quick selector covers 4,050 compiler library tests and nextest selects exactly one complementary test, together matching all 4,051 active Cargo library tests with no overlap (two ignored). The sweep passed in 442.17 seconds; an empty nextest selection exited 4. The checklist link resolves offline.
