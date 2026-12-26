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
