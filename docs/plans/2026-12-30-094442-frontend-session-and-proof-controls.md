---
schema: "codex-work-plan/v1"
created_at: "2026-12-30T09:44:42+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "5ceac71b8fcf07c48764bd04da4cd99e4a4368db"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-30-064249-incremental-hir-annotations.md", "docs/plans/2026-12-30-092330-policy-annotations.md"]
---

# frontend-session-and-proof-controls

## Purpose

Resume F1–F5 and H4/H6 with cold comparisons and investigate policy consumers, test cost and runtime opportunities.

## Approach and alternatives

Measure first. Opt into session-local parser reuse only for identical source and path, repeat resolution and downstream work. Test HIR lifetime proof refusals. Use typed policy descriptors only where enforceable.

Avoid whole resolved graph reuse without live absence evidence. Keep one previous root of successful module parses, never disk verdicts. Reject a warm mismatch or a slower measured default. Compare runtime outputs before any proposed optimization.

## Scope and documentation

Scope import_resolver, HIR lifetime and policy boundaries with regression tests. Preserve existing rationale. Update incremental-compilation, hir-authority, policy-annotations and ROADMAP as applicable. Baseline 5ceac71b8 differs from d63c9d8b5 only in documentation. Retain all other session changes.

## Verification

- Differential negative controls, cargo build, gate quick, complementary conformance, full, Praetor delta, release determinism, runtime comparison, local links. Evidence ~/.cache/briev-session-5ceac.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-30T09:44:42+01:00 — Plan created before implementation.
