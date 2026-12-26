---
schema: "codex-work-plan/v1"
created_at: "2026-12-26T16:00:23+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "ba8c680fea8efc43f0eb997c384a766642cdc0d7"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-26-155304-native-readiness-and-proof-roadmap.md"]
---

# native-guard-shadowing

## Purpose

Preserve lexical binding identity across guarded control flow in native LLVM emission.

## Approach and alternatives

Use the guarded-body reproduction to trace local bindings and every parallel register cache. Reuse scoped emission that restores outer bindings while preserving assignments to outer storage.

- A register cache reset alone could clear this fixture while leaving incorrect outer assignment behavior or lost type metadata. Test both separately.

## Scope and documentation

Guarded lexical bindings, focused tests and BUGS. Update backend rationale and architecture with the eventual binding contract.

## Verification

- Reproduce LLVM dominance failure under the current compiler. Verify LLVM and run true/false branches against interpreter reference, including outer assignments and mixed local types. Run project code gates after implementation.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-26T16:00:23+01:00 — Plan created before implementation.

## Reproduction on 2026-12-26

```briev
defn shadow(n: Int) -> Int {
    let a: Int = n;
    when n > 0 {
        let a: Int = 0;
        Print#(a);
    };
    term a;
};
node begin [beginprogram][true] {
    Print#(shadow(get_env_int!("BOUND")));
    endprogram 0;
};
```

The existing local debug compiler emitted a module and rejected it as invalid.
`opt -passes=verify -disable-output shadow.ll` independently reported
that the guard-local `%t7 = add i64 0, 0` does not dominate
`ret i64 %t7`. The branch must print 0 and the function must return 1
at `BOUND=1`. At `BOUND=-1` the branch must perform no print and the
function must return −1. Confirm with the reference interpreter during
implementation. Verify that updates to outer bindings still survive a guard.

Both the AST and HIR guarded emitters save and restore the last-value
cache. Trace binding and type state across both paths before selecting
the implementation. The regression should fail at LLVM verification
on the old emitter and must observe output on both native branches.

## 2026-12-26 follow-up

The reference interpreter was invoked directly on the same definition.
With input 1 it printed 0 and returned 0. The expected return of 1 in
the reproduction section is therefore a hypothesis about lexical scope.
The typechecker also walks the guard children with the current locals.
Establish the language rule before altering LLVM. If a redeclaration
survives the guard, derive a branch join and diagnose incompatible types
or missing definitions. If a guard creates a lexical scope, check that
the typechecker, interpreter and HIR agree, and that writes to an outer
binding still survive the guard. Use an additional control where the
guard is false and the declaration never executes.

The separate declaration-escape probe below passed source checking.
It reaches the return with no declaration executed when `flag` is false.

```briev
defn scope_escape(flag: Bool) -> Int {
    when flag {
        let local_value: Int = 1;
    };
    term local_value;
};
```

The interpreter's direct call to `shadow(-1)` returned −1. Its direct call
to `shadow(1)` printed 0 and returned 0. HIR type annotation uses
`annotate_scoped` for `Guarded`, and HIR fact derivation pushes a scope,
drops its local identities and joins versions of existing bindings.
This supports treating guard declarations as lexical. Prove agreement
with declaration typing, interpreter execution and native emission.

## 2026-12-26 executable controls and implementation boundary

`tests/guarded_lexical_bindings.rs` pins the checker, interpreter and native
behavior. The unignored outer-assignment control passes on both paths. Running
the ignored cases on the baseline produces five expected failures. A new
branch-local name passes source checking when used after the branch. A Bool
shadow replaces the type of a later Int return. A same-type shadow changes the
interpreter's return from 1 to 0 on the taken path, and the same fixture without
the mixed-type callable reaches LLVM verification and fails dominance. The
mixed-type native case currently stops at type checking. Once fixed, both native
cases run with HIR emission disabled and enabled, with taken and skipped guards.

The local test runner linked the new test file against the existing debug
compiler library and used the existing debug CLI. This supplies baseline
behavioral evidence, not a clean build or a fresh gate result. The terminal
control output is retained outside the checkout in `guard-shadow-failures.log`.

The checker and backend have independent name-keyed state beyond the escaping
SSA temporary. Type elaboration and checking share `bindings` and proof facts
across a guard. LLVM predeclares reassigned locals recursively in a map keyed
by spelling, so same-name outer and inner declarations can share a slot even
if the emitter restores its maps after the branch. Interpreter aliases also
hold storage after address-taking. Fixing only the name-to-register map or
cloning the interpreter's binding table would miss writes to outer bindings and
existing aliases.

The import rewriter already scopes guards, patterns, lambdas and loops, and
visits a let initializer before binding its names. Reuse those resolution rules
for a frontend binding-identity pass or carry checked identities directly into
HIR. Keep the written name on diagnostics; preserve declaration restrictions
such as shadowing an `init`; make repeat checking and late AST edits refresh
binding provenance. Distinct identities must reach proof joins and predeclared
LLVM slots. For direct interpreter evaluation, distinguish declaration from
assignment so a same-name branch declaration cannot overwrite an outer value
or alias. Confirm against expressions, destructured lets, nested guards, early
exits and reachable outer writes before activating the disproofs.

Caduceus GLM 4.7 Flash reviewed the rewriter. Its proposal made references
unique by scope depth without giving declarations matching identities, so it
was not applied. Agnes was rate-limited and DeepSeek returned an output-limit
status without a usable implementation.

## Interpreter implementation slice

Restore guard-local `let` declarations on all exits from the guard body. A
snapshot of the entire environment would undo ordinary assignments and may
lose the storage identity of address-taken bindings. Instead, capture the value
or alias displaced by the first declaration of each name, after the initializer
has executed. Leave writes to all other names in the live environment. A bare
local without a float-width placeholder temporarily removes a prior binding so
reads cannot see the outer value. Use the existing let evaluator for scalar and
destructured locals. Apply the same restoration to explicit nested blocks and expression blocks,
where HIR also uses scoped declarations. Foreach iteration binder handling
remains separate. Check the direct interpreter and parsed-program entry point, including
alias writes, tuple declaration and unwind. The source checker and native
backend remain separate work on the same recorded defect.

Validate the final interpreter slice with `cargo test --test
 guarded_lexical_bindings`, `bash scripts/gate.sh quick`, complementary
`conformance_sweep`, `cargo build`, and `praetor validate --warn --target
src/interpreter`. Retain command output beside the isolated worktree in
`guard-shadow-*.log`. Keep frontend and native disproofs ignored until those
paths share the lexical binding identity.

The shared interpreter restore logic also puts back a match-pattern binding
when its initial value equals the outer value. Equal values still belong to
different bindings. A direct AST control assigns through such a pattern and
observes the restored outer value. Agnes reviewed the patch through Caduceus.
The review's suspected constructor and float-width issues were checked against
existing interpreter APIs and did not require a change.

## 2026-12-26T17:51:29+01:00 — Checker design review

Timezone is Europe/Amsterdam. Review of the isolated checker draft found
that restoring the pre-guard environment wholesale can revive invalid
proof and ownership state. Keep the four checker and native controls
pending while the lexical identities are carried through both branch paths.

- A guard can assign an outer variable after its range was established.
  The join may retain a fact only when every continuing path entails it.
  Test a later call whose precondition needs the former value.
- A declaration can shadow an outer variable used in its initializer.
  Evaluate the initializer in the previous scope. Attach any relation to
  the identities of the old inputs and the new binding. A fact expressed
  only by the spelling of `x` cannot establish `let x = x + 1`.
- A guard can consume an outer value on its taken path. Preserve that
  possibility at the join and diagnose a later use that cannot establish
  an available value. Include a same-spelled local whose consumption
  leaves the outer value available.
- Resolve guard locals consistently in operator elaboration and source
  checking before lowering. Use the same identity in LLVM storage
  selection and preserve assignments that target the outer binding.

The draft remains isolated. The interpreter fix and its existing
controls are unaffected by this review. A checker implementation must
activate the two existing checker controls and cover these proof and
ownership cases before enabling the native controls.
[Guarded binding controls](../../tests/guarded_lexical_bindings.rs)
