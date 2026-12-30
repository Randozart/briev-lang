---
schema: "codex-work-plan/v1"
created_at: "2026-12-30T09:23:30+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "d3b9d6a29a6d3d83e025d5c83ef24c386de6ee93"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-30-064249-incremental-hir-annotations.md"]
---

# policy-annotations

## Purpose

Record policy annotations, then specify the staged surface, then schedule delivery.

## Approach and alternatives

Use a structured DBV registry, deterministic module inheritance and compiler-validated authority. Include source-defined policies alongside external defaults and separate proposals from shipped syntax.

Use structured DBV for authored records and retain DBVL for flat tables. Avoid compiler switches keyed by policy name or last-import-wins precedence. Keep exact source constructor spelling illustrative pending grammar review.

## Scope and documentation

Write docs/architecture/policy-annotations.md first, spec/SPEC.md second and docs/ROADMAP.md third. Preserve strategy rationale and existing graphics work. No implementation, shipped examples, highlighter or live configuration changes.

## Verification

- Parse the illustrative registry with the existing DBV reader, check cross-links and anchors, roadmap IDs and staged grammar consistency, inspect the scoped diff.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-30T09:23:30+01:00 — Plan created before implementation.

### Decision · 2026-12-30T09:23:50+01:00

The language author confirmed in-source policy definitions via existing
compile-time facilities, with DBV supplying the external registry and
defaults. Preserve that decision independently of the illustrative API.

### Documentation results · $(date -Is)

Completed the [proposal](../architecture/policy-annotations.md), staged
[SPEC](../../spec/SPEC.md#26-policy-annotations-staged) and
[roadmap](../ROADMAP.md#iv-semantic-transparency) in that order. The
existing Data Briev reader parsed four schemas and fourteen records
with matching field counts. This checks data syntax only. Policy
semantics and the source examples remain staged. The first offline link
check reported zero broken links. All 72 objective IDs were unique and
the 19 queue slots referenced existing IDs. Verification records are
local under ~/.cache/briev-policy-d3b9.
