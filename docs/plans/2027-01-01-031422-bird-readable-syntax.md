---
schema: "codex-work-plan/v1"
created_at: "2027-01-01T03:14:22+01:00"
timezone: "Europe/Amsterdam"
status: "completed"
baseline_commit: "59e42e8cd1b59b52f1146a817890917533db3a56"
supersedes: []
superseded_by: []
related: ["docs/plans/2027-01-01-030647-bird-lowering-dialect.md"]
---

# bird-readable-syntax

## Purpose

Preserve the complete proposed BIRD textual surface and its semantics for discussion and implementation, based on 59e42e8cd.

## Approach and alternatives

Add a companion syntax reference linked from the BIRD architecture and roadmap. Preserve compact and expanded examples together. State open decisions and separate proposed forms from accepted language syntax.

- Keeping this in a design reference permits precise examples without making an unimplemented format normative in the SPEC.

## Scope and documentation

Document the proposed BIRD reading and writing conventions, verification boundaries, examples and CLI. Link the architecture and C1–C5 roadmap. No parser, backend, CLI, distribution or existing dialect changes.

## Verification

- Inventory every proposed spelling, check examples and control-flow edges, validate LLVM and x86 illustrations where tools permit, check Markdown fences, local anchors, diff and published revision. Save private evidence in bad-integrate35/bird-syntax.

## Results and evidence

Checked 20 proposed BIRD blocks for spelling coverage and balanced delimiters. Assembled three LLVM examples and the x86-64 fragment. The executable harness compared 49 input pairs and an indexed wrapping increment. BIRD execution awaits a parser.

## Change history

- 2027-01-01T03:14:22+01:00 — Plan created before implementation.

- 2027-01-01T03:17:22+01:00 — Linked the reference from the architecture and C1–C5 roadmap. DeepSeek Flash reviewed guard, edge and type ambiguity. The first offline link check returned zero errors. Preserve the proposed status until adoption.
