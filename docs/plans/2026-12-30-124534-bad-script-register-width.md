---
schema: "codex-work-plan/v1"
created_at: "2026-12-30T12:45:34+01:00"
timezone: "Europe/Amsterdam"
status: "completed"
baseline_commit: "b4b5ee4ba543622707e83d371e7b2084902e6fb2"
supersedes: []
superseded_by: []
related: []
---

# bad-script-register-width

## Purpose

Stage BAD-002 through BAD-004 and exercise their boundary cases before grammar changes.

## Approach and alternatives

Make flat entry unambiguous without a mandatory symbol. Separate value width from target location and specify pin transfers at joins. Stage choices in SPEC instead of changing current strict lowering.


## Scope and documentation

Update [SPEC §20.1](../../spec/SPEC.md), the [design draft](../architecture/bad-progressive-specialization.md) and [roadmap](../ROADMAP.md). Follow [BAD-002 through BAD-004](2026-12-30-100347-bad-v2-implementation.md). Main e137b4617 changed unrelated contracts and shared roadmap text. Keep this branch isolated. No parser changes in this slice.

## Verification

- Check explicit versus implicit completion, branch joins, stack-free refusal and integer boundary vectors independently. Review compiler source, check whitespace, anchors and offline links.

## Results and evidence

Evidence in the private bad2.l5TbQ2/stage2 cache. Run git diff --cached --check, offline Lychee with fragments, arithmetic reference checks and native plus emulated strict equivalents. The staged syntax itself remains unavailable.

## Change history

- 2026-12-30T12:45:34+01:00 — Plan created before implementation.

- 2026-12-30T12:47:22+01:00 — DeepSeek V4.1 Flash reviewed entry and width edge cases. Kept flat entry without an extra directive and preserved mutation under pins. Staged default width, merge and fault rules for review. Independent numeric checks passed. Strict assembly equivalents of the two scripts returned 18 and 52 on native x86-64 and emulated AArch64 and RV64. This does not execute the proposed grammar.
