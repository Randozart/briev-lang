---
schema: "codex-work-plan/v1"
created_at: "2026-12-15T23:14:09+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "1ee56ea13d88a7d1cd89db1bc8ce9044566ac3c3"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-15-231249-rbv-document-publishing.md"]
---

# rbv-directive-identifiers

## Purpose

Repair #264 where instance field qualification corrupts click targets such as enlarge.

## Approach and alternatives

Replace whole identifiers in directive values and read field and transaction substitutions from the original expression in one pass. Preserve string literals, projection suffixes and ordinary HTML text.

- No alternative selected yet; record any material tradeoff before implementation.

## Scope and documentation

View compiler mount and top-level directive rewrites, regression tests and BUGS.

## Verification

- Baseline two mounted Reader instances with large and enlarge. Check prefix, suffix and interior overlaps and quoted data. In Chromium each button should reveal its own Done and leave the other instance alone. Run library and repository gates.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-15T23:14:09+01:00 — Plan created before implementation.
