---
schema: "codex-work-plan/v1"
created_at: "2026-12-30T09:43:35+01:00"
timezone: "Europe/Amsterdam"
status: "completed"
baseline_commit: "5ceac71b8fcf07c48764bd04da4cd99e4a4368db"
supersedes: []
superseded_by: []
related: []
---

# bad-progressive-specialization

## Purpose

Preserve the progressive .bad design discussion for review before any language change.

## Approach and alternatives

Write a non-normative proposal in docs/architecture, link from the dialect reference and distinguish existing lowering from proposed contracts. A SPEC edit would prematurely commit to syntax. Leave compiler, schedule and other local changes alone.


## Scope and documentation

Add docs/architecture/bad-progressive-specialization.md and a discovery link in bad-dialect.md. Related decisions include the [ledger](2026-12-23-110125-bad-portability-ledger.md) and [operand constraints](2026-12-28-172155-bad-operand-constraints.md). Baseline has unrelated benchmark and fuzz changes.

## Verification

- Check current sources, whitespace, Markdown links and examples by inspection. Reject future specialization claims if observable behavior changes without permission or measured costs contradict the claim.

## Results and evidence

Review staged diff, run git diff --cached --check and Lychee offline with fragments. Keep logs outside the checkout in /tmp/bad-design-094335. All snippets are design sketches.

## Change history

- 2026-12-30T09:43:35+01:00 — Plan created before implementation.

- 2026-12-30T09:45:17+01:00 — Draft and dialect link written. No language decision adopted. Examples are hypothetical and reviewed as design cases only.
