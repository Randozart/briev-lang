---
schema: "codex-work-plan/v1"
created_at: "2026-12-15T21:06:52+01:00"
timezone: "Europe/Amsterdam"
status: "completed"
baseline_commit: "bdeb534212c4273d3a913ad4f3ea4bdfb7f6b21a"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-15-115943-hir-authority-and-native-stability.md"]
---

# guarded-foreach-call-postconditions

## Purpose

Resolve #257 by integrating the compiler fix from PR #258. At bdeb53421 its public reproducer still fails with undefined variable items.

## Approach and alternatives

Preserve single-binding call postconditions during operator elaboration, matching the checker while retaining component facts for multi-name bindings. Verify the source patch against current main and keep the original PR attribution. Reconcile the BUGS.md append with current entries.

- A foreach-only workaround would miss other expressions typed by the elaborator and would hide the missing premise.

## Scope and documentation

Typechecker elaboration and its regression test, BUGS.md, and the original PR gate record. Language syntax and public proof contracts are unchanged.

## Verification

- Run the exact #257 reproduction, the checked-in guarded foreach regression and the existing tuple and call proof cases. Run the required quick gate, complementary conformance, locked build, Praetor, LLVM determinism and AST/HIR parity. A rejection of supported multi-binding postconditions or acceptance of a missing premise falsifies the change.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-15T21:06:52+01:00 — Plan created before implementation.

- 2026-12-15T21:19:28+01:00 — Merged the original PR commit b5df88e6a. The only merge conflict was concurrent BUGS.md additions, and both were retained. The exact #257 source passed check and emitted LLVM IR. Weakening the callee postcondition still produced the expected unproven-precondition error. Parenthesizing the single binder preserved its behavior, consistent with the parser and the checker treating a single name as a scalar binding. Quick passed 4,508 tests, complementary conformance passed, focused tests passed 3/3, LLVM determinism passed 5/5, AST/HIR parity passed 4/4, and the locked build completed. Both Praetor runs reported 66 findings in src/typechecker. The already flagged elaborate_stmt grew from 105 to 107 lines with the same cognitive complexity. VITRIOL Lapis Occultus reviewed single-name and tuple routing. Evidence is under /tmp/briev-foreach257.t7uuaa and /tmp/briev-pr258-quick.
