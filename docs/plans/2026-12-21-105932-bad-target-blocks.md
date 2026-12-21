---
schema: "codex-work-plan/v1"
created_at: "2026-12-21T10:59:32+01:00"
timezone: "Europe/Amsterdam"
status: "completed"
baseline_commit: "dea042ed64a6a5a8910fac335ae91db0832e8bf6"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-10-01-bad-site-blocks.md"]
---

# bad-target-blocks

## Purpose

Use targ for compile-time target dispatch with end targ or brace delimiters.

## Approach and alternatives

Parse both into the existing BadSite AST and keep site compatible. Diagnose crossed ends and preserve raw operand braces.

- Anonymous braces obscure dispatch and target is longer than the requested targ.

## Scope and documentation

Parser, tests, spec/SPEC.md §20.1, dialect tutorial, highlighter, references. No new lowering.

## Verification

- Parser edge cases, assembly equivalence, grammar validation, quick gate, conformance, determinism, Praetor, evidence /tmp/ab-run/briev.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-21T10:59:32+01:00 — Plan created before implementation.

- 2026-12-21T11:05:19+01:00 — Grammar validation also exposed missing :inferred in the BEAST grammar at baseline. Synchronize its token list separately and correct adjacent raw block closers in §20.1.

- 2026-12-21T11:10:13+01:00 — User supersedes compatibility. Remove site syntax and migrate owned programs, native fixtures, tests and docs. Keep internal AST and map tags stable. Check std and reject retired spelling.

- 2026-12-21T11:19:06+01:00 — Implemented targ and retired site. Updated SPEC §20.1, highlighter, user docs, programs and compiler fixtures. No old blocks in std or lib. All 23 isolated parser tests and grammar checks passed. Fresh debug compiler emitted identical assembly for both forms across three CPU families and rejected legacy syntax. Praetor diagnostics unchanged versus baseline. Gate logs under /tmp/ab-run/briev.

- 2026-12-21T11:45:37+01:00 — Release compiler verified matching outputs and legacy rejection. Quick gate 4750/4750, complementary sweep and focused .bad tests 190/190, raw golden and LLVM determinism passed. AssemBLOCK Chromium smoke passed including 38 fixture QEMU runs. The separate evidence wrapper received SIGTERM before collecting all ancillary checks.
