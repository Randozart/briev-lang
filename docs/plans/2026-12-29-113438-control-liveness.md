---
schema: "codex-work-plan/v1"
created_at: "2026-12-29T11:34:38+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "1884fd927ccf5f9c28e73ca3193a155f83e10a5a"
supersedes: []
superseded_by: []
related: []
---

# control-liveness

## Purpose

In Ars Mutandi 90be110 and 62e4a52 state read by guards was reported as never read. Waiting for the next wake also required a sentinel after a bare RBV trigger argument became an unresolved browser variable.

## Approach and alternatives

Reproduce each problem. Track observable control dependencies and global scalar trigger reads while preserving item and browser expressions. Prefer shared existing analysis over diagnostic exceptions.

- Avoid marking all writes observable or translating arbitrary JavaScript. No new GPU control-flow syntax in a correctness repair.

## Scope and documentation

Check AST and HIR transition analysis, RBV top-level bindings, BUGS and related tests. Separate supported graphics semantics from new syntax.

## Verification

- Run regression tests, inspect emitted code, quick, complementary conformance, cargo build, Praetor, determinism and applicable verified-development checks. Evidence in /scratch/briev-builds/ars-smooth/compiler.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-29T11:34:38+01:00 — Plan created before implementation.
