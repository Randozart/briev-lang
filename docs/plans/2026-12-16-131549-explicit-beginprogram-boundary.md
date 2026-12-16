---
schema: "codex-work-plan/v1"
created_at: "2026-12-16T13:15:49+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "061d5a1b4c3ee663cea796960755632333a45a8c"
supersedes: []
superseded_by: []
related: []
---

# explicit-beginprogram-boundary

## Purpose

Implement the approved #292 file-scope script boundary.

## Approach and alternatives

Retain the standalone marker through formatting and consume it in the Parsed script plugin. Reuse the BeginProgram expression in the file-scope statement position, disjoint from node contract guards. Validate duplicate and misplaced markers at their parsed locations. A new AST variant would make the boundary explicit in the type but would spread a script-only construct across unrelated consumers.

- No alternative selected yet; record any material tradeoff before implementation.

## Scope and documentation

Identify affected files, contracts and documentation before implementation.

## Verification

- Baseline 061d5a1b4. Check plain and formatted native scripts, preserved module declarations, body locals, formatter round trip, duplicate and misplaced diagnostics, implicit and reactor controls, quick gate, conformance, build and Praetor.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-16T13:15:49+01:00 — Plan created before implementation.

Related decision: [#292 and #293](2026-12-16-121744-script-entry-and-print-decisions.md).

2026-12-16 implementation note: parse the explicit suffix with the ordinary
statement grammar so assignments and calls can open the body. The canonical
formatter retains the boundary as a standalone statement. The Parsed plugin
removes it when it builds the one-shot node. Test the runnable example,
formatted-source round trip and placement diagnostics.
