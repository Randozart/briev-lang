---
schema: "codex-work-plan/v1"
created_at: "2026-11-29T20:35:41+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "6d395c387c96eeb05e8d58e5adf76e5d7014f36a"
supersedes: []
superseded_by: []
related: []
---

# mermaid-reactor-export

## Purpose

Export Briev's checked native reactor as Mermaid through brievc mermaid program.bv.

## Approach and alternatives

Reuse check's configured frontend and the existing transaction and identifier analysis. Emit deterministic standalone Mermaid to stdout with separate diagnostics.

- A build flag ties inspection to artifact production. A runtime trace answers which nodes fired on one input and cannot represent all static relationships.

## Scope and documentation

Native .bv top-level reactor, including wrapped nodes, guards, goals, triggers, and direct named references and assignments. Document static coverage in the CLI and README. Keep rendering independent of execution, LLVM, and diagram tools.

## Verification

- Assert graph edges for a checked fixture, reject bad input and unsupported variants, verify deterministic stdout and no build artifacts. Validate generated Mermaid with the renderer when available. Run build, quick gate, complementary conformance and Praetor.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-11-29T20:35:41+01:00 — Plan created before implementation.

## Implementation decisions and evidence

The output uses the same checked AST as the default check subcommand. The
existing identifier visitors describe direct references by name, including
assignment targets. Scope the diagram to top-level nodes and document how
shadowing and calls limit that view. Keep stable numeric node identifiers and
escape copies of source expressions inside labels. Route compile-time
informational diagnostics to stderr alongside warnings so the text on stdout
can go directly to Mermaid. Add CLI tests and document the command in the README.

Retain build, focused test, grammar render, quick gate, complementary
conformance and Praetor results under /tmp with the briev-mermaid prefix.
