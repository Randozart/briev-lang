---
schema: "codex-work-plan/v1"
created_at: "2026-12-19T21:17:07+01:00"
timezone: "Europe/Amsterdam"
status: "completed"
baseline_commit: "08e9211b6"
supersedes: []
superseded_by: []
related:
  - "docs/plans/2026-12-19-201824-stability-batch-317-325-324-316-315-312.md"
---

# issue315-selective-alias

## Purpose

Fix #315: a selective import alias (`memoryFault: oneFault`) must not corrupt
the type identity of same-origin public declarations or cause the compiler to
recurse into a stack overflow.

## Scope and approach

- Reproduce with a minimal multi-module fixture (`memory.bv` exporting both
  `memoryFault` and `oneFault`, an importer aliasing `memoryFault: oneFault`,
  and a downstream module importing the aliased module).
- Audit `ImportResolver::filter_items_with_origins`,
  `renamed_public_origins`, and `coalesce_private_with_public`: the alias
  table is a resolver-wide accumulator keyed by `(module, local)`, so an alias
  recorded at one import site can be applied to a different declaration of the
  same origin/name. Public aliases also share the flat namespace with the
  original exported public declaration, so the alias can shadow/merge with the
  real declaration and create self-recursion.
- Fix identity handling in the import resolver generically (no per-name
  special cases), diagnosing a genuine collision instead of recursing.

## Affected contracts and documentation

`src/import_resolver.rs`, `docs/architecture/agent-reference.md` +
`spec/SPEC.md` section 7.2/7.3 if the public alias contract wording needs
clarification, `BUGS.md` entry for the mechanism. Preserve existing comments.

## Verification

- Focused import-resolver tests: alias + same-origin public name does not
  corrupt references; unused alias changes nothing; genuine alias collision
  diagnosed; downstream import preserves types.
- Compiler-level check/test of the minimal reproducer.
- `cargo test -p briev-compiler --lib import_resolver`, `git diff --check`,
  changed-directory `praetor validate`, quick gate as required.

## Results and evidence

- Reproduced the issue on the AssemBLOCK mini extraction: `brievc test
  root4.bv` aborted with a stack overflow, and a minimal fixture produced
  `type mismatch: expected List<Int> ... found List<List<Int>>`.
- Root cause: `renamed_public_origins` was a resolver-wide map keyed by
  `(origin module, local alias)`. A downstream import of `map` saw the public
  alias `memoryFault` (originally `oneFault`) and alpha-renamed it with the
  current local name, colliding with the real `memoryFault` private identity.
- Fix: carry selective-alias provenance with each resolved module's cached
  items, key private identities by the origin-stable exported name, and treat
  two different originals bound to one local name (or an alias shadowing a
  public import) as an explicit import-name conflict.
- Verification: `cargo test -p briev-compiler --lib import_resolver::tests`
  passes 63/63 including four #315 regressions; conformance sweep passes
  (4416 filtered, 1 passed); rebuilt `brievc` passes `brievc test root4.bv`
  and `brievc test mini_academy.bv` on the AssemBLOCK extraction.

## Change history

- 2026-12-19T22:20:00+01:00 — Implemented scoped alias provenance, collision
  guard, regressions, SPEC/agent-reference/BUGS updates; verified import
  resolver suite, conformance sweep and the AssemBLOCK reproducer.

- 2026-12-20T00:01:09+01:00 — Completed #315. Selective alias provenance is now per resolved scope and travels with cached module items; private identities use the origin-stable exported name, and genuine collisions (two originals to one local, alias shadowing a public import) are diagnosed instead of recursing or retyping. Evidence: four focused `issue_315_*` import-resolver tests plus the 65-test import-resolver suite passed; quick gate 4704/4704 and full gate 5342 passed / 22 skipped.
