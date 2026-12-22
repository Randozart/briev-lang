---
schema: "codex-work-plan/v1"
created_at: "2026-12-22T10:48:29+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "7c315a8a00f22114d293a4dbe2084c4867b16c0f"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-22-100517-checked-liveness-nine.md"]
---

# hir-liveness-audit

## Purpose

Complete Batch 9 HIR liveness selection and enforce explicit reclamation audit.

## Approach and alternatives

Compare the complete liveness pair lazily with the existing selector. Preserve nonfatal release dumps while making explicit audits enforce plan equality.

- Keep independent AST controls for audit. Reject removing AST overwrite planning until proved equivalent. No runtime lowering change.

## Scope and documentation

Backend selection, focused tests and backend contracts. Preserve explanation of liveness roots, overwrite planning and diagnostic dumps. Record audit gap in BUGS.

## Verification

- Force keep_all and entry_region mismatches. Require focused tests, build, quick, complementary conformance, full before push, Praetor delta, release emission A/B and unchanged Tier 1 IR. Reject divergence. Private logs in dispatch26.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-22T10:48:29+01:00 — Plan created before implementation.

## 2026-12-22 10:52 CET — scope and controls

The [earlier runtime table](../../benchmarks/results/2026-12-22-hir-authority.md)
covers the parent compiler logic. This is a correctness and analysis
selection change. No runtime optimization or timing claim is made.
Caduceus returned DeepSeek Flash reviews for all fourteen remaining topics
after shortening prompts. Adapted the liveness tuple and assertion drafts
to real signatures. Forced mismatches of keep_all and entry_region each
triggered the intended assertion. Diagnostic-only mode wrote distinct plans
and equality wrote nothing. The other reviews are proposals only. Require
binding and escape evidence before moving overwrite loops, a value-specific
handle proof before changing casts, comparable extraction work before
queue timing and reuse traces before changing GPU residency. Retain all
existing synchronization and lifetime semantics.

Validate the frozen sources with cargo build, the quick gate and separate
conformance sweep, Praetor comparison, eight paired AST/HIR cases and
default and explicit release audits of all 168 Tier 1 programs. Evidence
uses suffix 27 in the private dispatch26 directory. The full workspace
gate is required before publishing shared analysis.
