---
schema: "codex-work-plan/v1"
created_at: "2026-12-18T21:58:08+01:00"
timezone: "Europe/Amsterdam"
status: "completed"
baseline_commit: "a7445184026fedfdbd3a1d3ee856048aca5ad51a"
supersedes: []
superseded_by: []
related: []
---

# multi-branch-when-and-match-dispatch

## Purpose

Give Briev a clean first-match condition table for arbitrary boolean
predicates without overloading `when` or forcing a dummy `match true` shape,
and make the division between value dispatch and predicate dispatch explicit
in the specification.

The agreed surface forms are:

```briev
when {
    blockedSymbolic == 1 => { notice = "Clear to leave the sample."; },
    editing && cmd == 46 => { ... },
    _ => {},
}
```

and, for value dispatch, guarded/alternative/range match arms:

```briev
match kind {
    1 => ...,
    2 | 8 => ...,
    3..=6 => ...,
    value when value >= 11 && value <= 22 => ...,
    _ => ...,
}
```

Existing guarded match arms, alternative patterns and range patterns are
already normative in SPEC §11.3 and already present in the AST/parser; this
plan records them as the value-dispatch half, adds focused conformance
coverage for their interaction with the new condition table, and implements
the missing multi-branch `when` half.

## Baseline and scope

Baseline is `a7445184026fedfdbd3a1d3ee856048aca5ad51a` on `main`. The
checkout has unrelated uncommitted LLVM backend work; this plan must not touch
or commit those files. The parser, AST (`briev-verify`), typechecker,
interpreter/backend conformance, tests and `spec/SPEC.md` are in scope.
No new keyword is introduced. No backend-specific lowering is expected if the
condition table lowers into the existing exhaustive match representation.

## Design

### 1. Surface syntax and disambiguation

`when` keeps its existing one-sided guarded form:

```briev
when condition {
    body();
}
```

A new no-subject form is recognized when the token immediately after `when`
is `{` and a top-level `=>` appears inside that first brace group:

```briev
when {
    condition_one => expression_or_block,
    condition_two => expression_or_block,
    _ => expression_or_block,
}
```

The existing form `when { block_expr } { body }` remains valid because it has
no top-level `=>` in the first brace group. A small token lookahead checks
brace/paren/bracket nesting before committing to the table form, so existing
programs are not reinterpreted.

### 2. Table arms and semantics

- Arms are evaluated top-to-bottom; the first true condition wins.
- Conditions are arbitrary Bool expressions and short-circuit naturally.
- Each condition is evaluated at most once when its arm is reached; failed
  earlier arms do not get re-evaluated for later arms.
- Arms use `=>`, accept `,` or `;` separators like `match`, and allow the final
  separator to be omitted.
- Each arm body is an expression or a `{ statement; ... }` block, matching
  match-arm grammar. All expression-producing arms must have compatible types.
- `_ => ...` is a required final fallback. A table without it, or with `_`
  before the last arm, is a syntax error. Use `_ => {}` for an explicit no-op.
- A condition that does not typecheck as `Bool` is a type error.
- In a `txn`/`node`, block arms may perform the same state updates as match
  block arms; the selected arm alone runs.

### 3. Lowering and implementation strategy

The parser lowers a valid condition table to the existing match expression
shape:

```briev
match 0 {
    _ when condition_one => expression_or_block,
    _ when condition_two => expression_or_block,
    _ => expression_or_block,
}
```

This uses the already-tested typechecker, exhaustiveness/guard machinery,
ownership analysis, interpreter and every backend without adding a parallel
control-flow node. The parser enforces the stricter surface requirements
(required final `_`, no arms after `_`, parse-time separators) because the
generic guarded-wildcard match currently accepts a guarded wildcard without a
fallback.

Tradeoff: the AST does not preserve whether the source spelled `when {}` or
the equivalent guarded `match 0`. The compiler formatter's current canonical
form is therefore the equivalent match. If source-preserving formatting
becomes a requirement, a dedicated AST node can be introduced later with one
explicit traversal contract; it is not needed to make the construct correct on
all targets now.

### 4. Match as the value-dispatch form

Keep match for value/pattern dispatch and document the existing forms:

- literals, strings, Bool, enum variants, tuples, typed sum bindings;
- `p1 | p2` alternatives in one arm;
- half-open `a..b` and inclusive `a..=b` range patterns;
- `pattern when guard =>` guarded arms;
- first matching arm wins; exhaustive closed sums; `_` for open/fallback.

Do not add redundant `when kind == { ... }` or `when kind { ... }` forms.
`when {}` is specifically for arbitrary predicate tables; equality dispatch
continues to use `match`.

## Alternatives and tradeoffs

- **`when kind { ... }`** — rejected: ambiguous with existing `when <expr> {}`.
- **`when kind == { ... }`** — rejected: narrow operator-section syntax;
  equality and range dispatch belong to `match`.
- **A dedicated `Statement::WhenTable` AST node** — deferred: would require
  touching every exhaustive statement walker before behavior exists. Lowering to
  existing match preserves one semantic implementation and all target parity.
- **Implicit fallthrough when no arm matches** — rejected: silently skipping a
  decision table hides bugs. Requiring `_` makes intentional no-op explicit.
- **Re-evaluating conditions as a chain of separate `when` statements** —
  rejected: repeated evaluation can duplicate effects and changes short-circuit
  behavior. The lowered single match evaluates each guard once as reached.

## Affected contracts and documentation

- `spec/SPEC.md` §11.2 — define multi-branch `when {}` syntax, first-match
  semantics, required `_`, expression/block arm typing, and relation to existing
  `when expr {}`.
- `spec/SPEC.md` §11.3 — tighten wording/example for guarded arms, alternatives
  and ranges as the value-dispatch form, including the rule that guarded arms
  do not supply an unguarded fallback.
- Parser (`src/parser/statements.rs`) and parser unit tests — recognize and
  lower the table form while preserving existing `when { block } { body }`.
- Compiler/integration tests — verify parser shape, type errors, first-match
  behavior, short-circuiting, block arms in transactions, and existing match
  guards/alternatives/ranges.
- `docs/plans`/spec index if a spec revision note is required; no highlighter
  keyword change because no new keyword is added.

## Verification and falsifiers

- Parser unit tests:
  - `when { a => 1, _ => 2 }` lowers to the expected guarded match;
  - separators `,`/`;` and omitted final separator work;
  - `when { true } { body }` still parses as the old form;
  - missing `_`, `_` in the middle, empty table and missing `=>` produce
    diagnostics at the right place.
- Type/behavior tests:
  - overloaded overlapping predicates select exactly the first true arm;
  - block arms mutate state only for the selected arm in a `txn`;
  - a non-Bool condition fails type checking;
  - all arm result types must agree;
  - existing guarded match, union pattern `2 | 8`, and range patterns
    (`3..=5`, `3..6`) still compile and select correctly on interpreter and
    native targets;
  - condition evaluation is not duplicated by the lowering (test with a
    condition expression whose evaluation has an observable trap/effect, or a
    parser/IR check proving a single guarded match arm is emitted).
- Run targeted `cargo test` parser/typechecker tests, the relevant compiler
  conformance suite and `brievc fmt/check` once the formatter issue is
  isolated; run full required gates before committing the implementation.
- Falsifiers: `when {}` silently changes an existing valid `when { expr } { }`;
  a missing fallback compiles; an arm after `_` runs; the second arm runs when
  the first is true; a condition is evaluated twice; union/range/guarded match
  regress; targets disagree on the selected arm.

## Results and evidence

- `spec/SPEC.md` now defines the no-subject `when { ... }` first-match condition
  table, its explicit final `_` requirement, Bool guards, expression/block arms
  and the separation from value-dispatch `match`. Guarded/range/alternative
  match arms are documented as the value-dispatch mechanism.
- `src/parser/statements.rs` recognizes `when {` via brace-depth lookahead,
  preserves the existing `when { block } { body }` form, parses arms and
  fallback rules, and lowers to a guarded `match 0` expression using the
  existing backend/analysis pipeline.
- `src/typechecker/mod.rs` now requires match guards to typecheck as `Bool` and
  makes guarded wildcard/binding arms not contribute to exhaustiveness.
- `src/backend/llvm/emit_stmt.rs` preserves arm guards when expression matches
  are emitted as statements; without this, the first wildcard arm won. A
  backend regression test in `src/backend/llvm/tests.rs` pins the emitted
  `smt_guard` block. `src/backend/vm/emit_expr.rs` records match-arm guards as
  unsupported rather than silently ignoring them.
- Added `tests/when_condition_table.rs` (interpreter `--tests-only` coverage),
  `tests/tier1/when_condition_table.bv` + `.golden` (native output `2`/`20`/`30`),
  and `tests/compile_fail/when_table_*` diagnostics for missing fallback,
  fallback-not-last and non-Bool conditions.
- Focused verification passed: `cargo test --lib when_condition_table` 3/3,
  the block-condition preservation test, guarded-wildcard and guard-Bool tests,
  `test_expression_match_statement_preserves_arm_guards`,
  `cargo test --test when_condition_table` 2/2, `cargo test --test diagnostics`
  2/2, and `./target/debug/brievc test tests/tier1/when_condition_table.bv`.
  `cargo build --release` succeeded.
- The full `tier1_corpus_compiles_links_and_runs` sweep reported 7 unrelated
  socket/network fixture stdout drifts (`evented_smoke`, `http_client_smoke`,
  `linear_socket_ok`, `server_loop_smoke`, `socket_bind_address_smoke`,
  `socket_loopback_smoke`, `unix_socket_loopback_smoke`); the new
  `when_condition_table` fixture passed in that sweep. The checkout also had
  concurrent unrelated WIP in other files; those paths were not staged or
  committed with this feature.
- Commits: `3fe39a7c8` (implementation), `c3565b6f5` (backend test correction).

## Change history

- 2026-12-18T21:58:08+01:00 — Plan created with all agreed proposals before
  implementation.
- 2026-12-18T23:32:16+01:00 — Implemented and verified multi-branch `when`,
  match guard typing/coverage fixes, exact match-guard semantics in LLVM
  statement lowering, spec updates and tests.
