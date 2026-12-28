---
schema: "codex-work-plan/v1"
created_at: "2026-12-28T18:23:10+01:00"
timezone: "Europe/Amsterdam"
status: "implemented"
baseline_commit: "1168810b8cb947bce2f51487b3646418641e75fa"
supersedes: []
superseded_by: []
related: ["2026-12-28-102317-bad-portable-branches.md","2026-12-28-172155-bad-operand-constraints.md"]
---

# bad-equality-branches

## Purpose

BAD-004 separate two-value equality from zero tests without changing branch outcomes

## Approach and alternatives

Rename paired comparisons to jeq/jne. Land compiler zero forms early for valid diagnostics. Preserve editor block kinds and decode historical project keys.

- Reject old source with a concrete replacement. Treating it as a zero test could silently discard the right input. Preserve historical serialized equality as data. A changed successor or lost operand falsifies the migration.

## Scope and documentation

Briev ISA, portable proofs, BLD, std, examples, SPEC and ledger. AssemBLOCK catalog, import/export, storage, picker, tests, docs and compiler pin. Dedicated zero and bit blocks follow in BAD-005.

## Verification

- Exercise both successors, illegal arities, saved projects, exports, CPU assembly and execution. Run repository gates.

## Results and evidence

Related to Briev plan 2026-12-28-102317-bad-portable-branches.md. Private branches evidence directory covers IR, toolchain, conformance, quick/full tests, make test, browser and release checks.

## Change history

- 2026-12-28T18:23:10+01:00 — Plan created before implementation.
- 2026-12-28T18:26:45+01:00 — Added explicit equality and direct zero
  recipes, arity diagnostics, friendly aliases and branch roles. Updated
  contract and liveness recognition, BLD, source fixtures and docs. Left
  target-owned code and floating comparisons untouched. The focused run
  passed 273 tests. Two DeepSeek Flash reviews proposed both-edge cases
  and stable identity checks. No compatibility mode for source.
  Final gates use branches/gates.sh and post.sh in private evidence.
