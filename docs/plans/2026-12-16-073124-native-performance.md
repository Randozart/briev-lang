---
schema: "codex-work-plan/v1"
created_at: "2026-12-16T07:31:24+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "cf4ef75176a4dac53524e9523596a20d33bf816f"
supersedes: []
superseded_by: []
related: []
---

# native-performance

## Purpose

Explain how reactive semantics permit C-level native performance

## Approach and alternatives

Explain direct loop lowering separately from benchmark outcomes. Avoid universal speed or causal claims.

- Use a near tie, a win and a loss from the existing suite. A speed ranking would overstate single measurements.

## Scope and documentation

README and design philosophy. Existing suite b901da4e8, unchanged code and benchmark table.

## Verification

- Check recorded timings, native compiler path, page links and generated site.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-16T07:31:24+01:00 — Plan created before implementation.
2026-12-16T07:32:40+01:00 — Verified all three timing pairs and percentages against the existing report, checked direct SSA selection in src/backend/llvm/mod.rs and tested 65 pages and 1535 links. No new timings.
