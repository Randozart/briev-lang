---
schema: "codex-work-plan/v1"
created_at: "2026-12-20T08:42:48+01:00"
timezone: "Europe/Amsterdam"
status: "completed"
baseline_commit: "69b3f842d46bd12063c92cba0a6e092d89d5023b"
supersedes: []
superseded_by: []
related:
  - "docs/plans/2026-12-20-080021-stability-batch-328-327-314-326.md"
---

# issue320-verify-when-tables

## Purpose

Fix GitHub #320: `--verify-bodies` skips the condition-table form

```briev
when {
    x == 0 => { term 1; },
    _ => { term 0; },
}
```

even though the parser lowers it to a guarded wildcard `match 0`, and the
equivalent `when x == 0 { term 1; }; term 0;` proves. Both arms are pure
numeric and every path establishes the contract; the verifier must examine the
table rather than classify it as an unsupported expression.

## Scope and approach

The condition table lowers to `Statement::Expression(Expr::Match(0, arms))`
with wildcard patterns, guards on every non-fallback arm, and arm bodies that
may be `Expr::Block` statement lists (so `term` in an arm terminates the
enclosing function). The current admission gate rejects `Expr::Match` and the
path walker treats expression statements as no-ops.

Implement the supported match surface in `briev-verify/src/verify.rs`:

- Admit statement-position matches only when the scrutinee and expressions are
  in the word model, every pattern is `_`, every guarded arm precedes one final
  unguarded fallback, and each arm body is a supported expression or block of
  supported statements. Keep value-position matches, non-wildcard patterns,
  and standalone `Statement::Match` explicitly skipped with named reasons.
- In the symbolic path walker, branch from the match-entry state for each arm
  in source order. Prefix arm *i* with the negated guards of all earlier arms
  and the current arm's guard; snapshot guards at evaluation time. Execute a
  block arm with the existing statement walker so `term` records a terminating
  result and assignments/fall-through remain visible after the match. A
  non-block arm is evaluated and discarded because tables are statement-form.
- Preserve first-match semantics: later matching arms are reachable only when
  every earlier guard is false. Do not execute or infer facts from
  unselected arms.

Alternatives rejected:

- Special-casing the exact `when` spelling would be wrong because the parser
  deliberately lowers it to `match`; the verifier consumes the AST and must
  support the shared shape.
- Treating the match as a no-op would let an arm's `term` disappear and could
  turn a violating table into a false proof.
- Rewriting matches into separate guarded statements before verification would
  lose the single-evaluation/first-match fact ordering and duplicate
  implementation. Branching directly in the path walker keeps one semantics.

## Affected contracts and documentation

- `briev-verify/src/verify.rs`: expression/statement admission and symbolic
  match path execution.
- New focused regressions under `briev-verify/tests/` and an end-to-end
  `brievc --verify-report` regression for the issue reproducer.
- No language or backend contract changes: the syntax, lowering, typechecker
  and codegen already implement the condition table.
- `BUGS.md` and `docs/architecture/verifier-arithmetic.md` record the supported
  verifier surface when the fix lands.

## Verification

- Pre-fix reproduction: exact #320 source reports `table: an unsupported
  expression`, while `guards` is proven.
- Post-fix: both pure numeric defns prove; overlapping guards preserve
  first-match order; a violating arm is rejected; a selected block arm's
  assignments are visible after fall-through; unsupported patterns and
  value-position matches remain skips, not proofs.
- Run `cargo test -p briev-verify`, the focused compiler report regression, and
  `cargo build`; record any gate limitations and `git diff --check`.

## Implementation result

- 2026-12-20T08:52:00+01:00 — Implemented statement-position guarded-wildcard
  match admission and first-match symbolic execution in
  `briev-verify/src/verify.rs`. Each arm starts from the negated guards of all
  earlier arms; block arms reuse `walk_block`, so `term` exits and assignments
  that fall through retain their semantics. Value-position matches and
  non-wildcard patterns remain explicit skips.
- Exact issue #320 source now reports 28 proven (2 own), 154 skipped (1 own)
  on the final tree, with `table` proven alongside `guards` (the pre-fix
  baseline was 26 proven / 155 skipped, with `table` skipped).
- Focused evidence: `cargo test -p briev-verify` passed (68 unit tests plus all
  integration suites, including 7 new `when_tables` tests; existing Z3-required
  tests remain ignored), `cargo test --test issue320_verify_when_tables` passed
  (1), `cargo build --bin brievc` succeeded with pre-existing warnings, and
  `git diff --check` was clean.
- `praetor validate --warn --target briev-verify/src` still reports the
  directory's pre-existing/other-work complexity failures; none names the new
  match helpers. Full quick/full batch gates remain for integration.

- 2026-12-20T11:14:07+01:00 — Integrated and verified on the full batch: quick gate 4726/4726 and full gate 5388 passed / 22 skipped, including `tests/issue320_verify_when_tables.rs` and the `when_tables` verifier tests.
