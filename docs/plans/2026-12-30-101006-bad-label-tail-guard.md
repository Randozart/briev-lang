---
schema: "codex-work-plan/v1"
created_at: "2026-12-30T10:10:06+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "22f5ae4c030dd6036a3e0d59dcc665da5b318841"
supersedes: []
superseded_by: []
related: []
---

# bad-label-tail-guard

## Purpose

Prevent loss of instructions or malformed contracts following a code label before the target migration.

## Approach and alternatives

Require complete consumption of code label contracts. Reject other text rather than adding an undocumented inline instruction syntax. Preserve data directives, raw text and valid labels.


## Scope and documentation

Related [BAD-000](2026-12-30-100347-bad-v2-implementation.md). Update src/parser/bad.rs and tests, BUGS, dialect reference, SPEC and roadmap. Label tails outside the documented production must diagnose. No new syntax.

## Verification

- Exercise ordinary and selector-shaped tails, malformed contracts and valid forms. Run focused tests, quick, complementary conformance, build, scoped Praetor and offline link checks.

## Results and evidence

Evidence in local cache bad2.l5TbQ2. Include bash benchmarks/ll_determinism_check.sh --quick and compare Praetor to the pre-change baseline.

## Change history

- 2026-12-30T10:10:06+01:00 — Plan created before implementation.

- 2026-12-30T10:12:08+01:00 — Consume the complete suffix after dispatching data directives. Regression cases cover stray selectors, discarded instructions, malformed groups and valid comments and data. Scoped Praetor comparison shows the same 16 existing diagnostics. Final logs kept in the evidence directory.
