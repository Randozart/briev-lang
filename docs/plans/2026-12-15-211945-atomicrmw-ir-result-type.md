---
schema: "codex-work-plan/v1"
created_at: "2026-12-15T21:19:45+01:00"
timezone: "Europe/Amsterdam"
status: "completed"
baseline_commit: "bddd2f4a1ce8b12009929df2f916241e21028108"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-15-115943-hir-authority-and-native-stability.md"]
---

# atomicrmw-ir-result-type

## Purpose

Fix #263. Briev rejects valid emitted LLVM when AtomicAdd# returns a used value. llvm-as accepts the exact rejected module.

## Approach and alternatives

Derive atomicrmw result type from its written operand using the existing operand splitter and type scanner. Keep cmpxchg separate because its result is an aggregate. Preserve the existing operand check and LLVM verification.

- Ignoring all atomic result types would silence the diagnostic and lose width-mismatch checking.

## Scope and documentation

IR verifier result typing, verifier and native regression tests, BUGS.md and affected rationale comments. Briev atomic semantics and LLVM emission are unchanged.

## Verification

- Demonstrate the two new result-type controls fail on the old classifier. Check valid integer and floating result typing, volatile and address space spelling, and a wrong-width use. Build the public reproducer and run a linked native regression in both emitter modes. Run quick, conformance, locked build, Praetor, LLVM determinism and AST/HIR parity.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-15T21:19:45+01:00 — Plan created before implementation.

The isolated pre-fix classifier rejected an i64 use and described a
volatile floating atomic result as `fadd`. Both controls passed on the
prototype. LLVM assembled the original reported module, and a linked
control printed the expected old and updated values, 0 and 3. Complete
verification runs and exact commands are retained under
`/tmp/briev-atomic263.CffNZM`.

- 2026-12-15T21:32:19+01:00 — The public #263 reproducer built and ran with old=0 and its emitted file assembled in LLVM. The native regression confirmed old=0 and new=3 in both emitter modes. All 34 verifier tests, four native integration tests and 4,511 quick-gate tests passed, as did conformance and the locked build. LLVM determinism passed 5/5 and AST/HIR parity 4/4. Praetor reported 2,126 source findings and zero test findings, with no finding for the edited classifier. Local VITRIOL Lapis Occultus contributed the written-operand approach. The qualifier handling was verified against LLVM syntax and the wrong-width diagnostic remained active.
