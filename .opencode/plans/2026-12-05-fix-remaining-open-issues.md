# 2026-12-05 — Fix and document the remaining open issues (#213, #201, #207, #209, #197)

## Research result (verified by reproduction on current main, `9e5fa96f2`)

Nine open issues were examined. **Four are already fixed** on main and only need
closing; **five reproduce** and need code.

| Issue | Status on main | Evidence |
|---|---|---|
| **#203** selective import drops dot-called defn | **already fixed** | `min_sel.bv` builds and prints `v=2`; `import_resolver.rs:387` walks `Expr::MethodCall` |
| **#200** prover additive/multiplicative bounds | **already fixed** | `add_ge`, `add_ge0`, `add_geb`, `mul_ge` all proven under `--verify-bodies` (no warning) |
| **#155** json FloatVal binary32 | **already fixed** | `{"x":0.9}` → `900000000` (expected, was `899999976`) |
| **#153** float literal f32-rounded in Float64 | **already fixed** | both diffs print `0` (expected, was `-4096`) |
| **#151** check gate composition (3 parts) | **already fixed** | node-body `endprogram` guard, `trap;`, and diverging-branch-call clearing all `OK` |
| **#213** `::Length` on Int panics in codegen | **reproduces** | `brievc build` → `panicked at src/backend/llvm/emit_expr.rs:7400` |
| **#201** fmt output fails to compile | **reproduces (new shape)** | `^^` is gone, but `fmt` now emits `[true][true]` for a contract-less defn and `brievc build` of that output fails: "the contract [true][true] asserts nothing" |
| **#207** `compile_to_typed` skips desugar | **reproduces** | `brievc check` OK, `brievc test` → `undefined variable 'Color'` |
| **#209** spurious `script_main` for `export defn` | **reproduces** | `has_other_defn` only matches `TopLevel::Definition` |
| **#197** json rejects integers outside i64 | **fixed on main (`f8af9d7b0`)** | all five inputs → `ok=true`; close only, no code |

**Re-verified at `f8af9d7b0`** (the commit the worktree was cut from): #213, #201,
#207, #209 still reproduce; #197 now passes. The four remaining fixes are
unchanged from the design below.

## Root causes

- **#213** — contracts are **not type-checked at all**. `validate_contract`
  (`src/typechecker/mod.rs:6148`) only rejects tautologies and missing
  contracts; the contract expressions are only *elaborated*
  (`src/typechecker/mod.rs:3214/3223`), never run through
  `infer_expression`. Proof: a postcondition referencing a completely
  undefined name (`zzz`) is accepted by `brievc check`. `Expr::Reflect` has a
  full validator in `infer_expression` (`:1606` → `resolve_reflect`
  `:8996`), so once contracts are inferred the diagnostic the issue asks for
  already exists — the `Length` catch-all `panic!` at
  `src/backend/llvm/emit_expr.rs:7400` becomes unreachable.
- **#201** — `format_contract` (`briev-verify/src/ast/canonical.rs:752`)
  unconditionally emits `[pre][post]`, so an omitted contract becomes
  `[true][true]`, which the typechecker rejects as a tautology. The `Contract`
  struct already carries `explicit` (`:317`) — the formatter ignores it.
- **#207** — `compile_to_typed` (`src/pipeline.rs:1317`) calls `check_types`
  without first running the three desugar rewrites that `parse_and_check`
  (`:1531-1533`) and `compile_source` (`src/compile.rs:557-564`) both run.
- **#209** — `script_plugin::is_script_style`
  (`src/plugin/script_plugin.rs:206`) counts only `TopLevel::Definition` as a
  "non-main defn", so a module of `export defn`s looks defn-less and a
  `script_main` node is synthesized.
- **#197** — `json_signed_integer` (`lib/std/json.bv:410`) saturates against
  the i64 minimum and returns `err_frame(e_invnum())` on overflow, rejecting
  valid JSON. `JsonValue` has no arbitrary-precision integer, so the fix is
  the issue's option (a): fall back to `FloatVal`.

## Invariants

1. **An invalid `::Target` in a contract is a type error, never a panic.**
   `brievc build` on the #213 repro exits non-zero with a diagnostic naming the
   target and the receiver type; it must not panic.
   - *Pinned by:* `typechecker::tests::reflect_target_in_contract_is_type_checked`
     (calls the contract validation on the repro shape, asserts a
     `TypeError::InvalidOperation` mentioning `::Length`).

2. **Contract expressions are inferred against the defn's scope.**
   A postcondition naming an undeclared identifier is rejected; a valid
   `[term >= 0]` / `[n >= 0]`-shaped contract still passes.
   - *Pinned by:* `typechecker::tests::contract_undeclared_name_is_rejected`
     and the existing defn/txn contract tests staying green.

3. **`fmt` output compiles.** Formatting a defn with no contract emits no
   brackets, and the result re-parses and type-checks.
   - *Pinned by:* `canonical::tests::contractless_defn_round_trips_without_brackets`
     (format → re-parse → assert `explicit == false` and no `[true][true]`
     text) plus `fmt --check` accepting its own output.

4. **`brievc test` and `brievc check` agree.** A source accepted by `check`
   is accepted by `test`.
   - *Pinned by:* `pipeline::tests::compile_to_typed_runs_enum_variant_rewrite`
     (the #207 three-file repro through `compile_to_typed`) and the existing
     check/build/test parity tests.

5. **A module whose callables are all `export defn` is not a script.**
   No `script_main` is synthesized, so importing it next to a `node main`
   passes the concurrency gate.
   - *Pinned by:* `script_plugin::tests::export_defns_are_not_a_script`.

6. **Every valid JSON number parses.** An integer outside i64 becomes a
   `FloatVal` rather than an error; integers inside i64 stay exact `IntVal`.
   - *Pinned by:* `tests/tier1/json_bigint.bv` + golden, asserting
     `ok=true` for `9223372036854775808`, 30-digit, and negative 30-digit
     inputs, and `IntVal` exactness for `9223372036854775807`.

7. **No regressions.** The conformance sweep (`conformance_sweep`), the
   reclamation suite, `gate.sh quick`, and `praetor validate --warn` on each
   changed source directory show no new diagnostics.
   - *Pinned by:* the listed gate commands; a fresh
     `cargo test -p briev-compiler --lib conformance_sweep` run.

## Fix design

### #213 — type-check contracts
Add a contract-inference step where the defn/txn typecheck already owns a
populated `TypecheckContext` (parameters bound, `term` bound). Run
`infer_expression` on `pre_condition` and `post_condition`, collecting
`TypeError`s into the existing `errors` vector. `Expr::Reflect` then reaches
`resolve_reflect`, which is the single authority for what a target means for a
receiver type.

Compatibility guard: if the sweep shows fixtures that legitimately reference a
bare obj field in a free-function contract, bind those slot names into the
contract scope (mirroring what the backend resolves) instead of reporting
"undefined variable" — the goal is one authority, not a new restriction. The
decision is recorded in the commit message with the sweep numbers.

Belt-and-braces: replace the `Length` catch-all `panic!`
(`src/backend/llvm/emit_expr.rs:7400`) with a diagnostic-style `panic!` that
names the invariant — it should now be unreachable, and the message must say
so rather than "Phase-1b boundary". The other reflection catch-alls are left
alone (out of scope) but are asserted unreachable by the new test.

### #201 — emit brackets only when explicit
`format_contract` returns an empty string when `!c.explicit` and no watchdog
is attached. Re-parse yields `explicit == false` again, so formatting stays
idempotent (the existing doc comment's assumption — that `[true][true]` is
needed for idempotence — is what the typechecker invalidated; the comment is
rewritten with the new reasoning, not deleted).

### #207 — mirror `parse_and_check`
Call `rewrite_enum_variant_access`, `rewrite_multi_index`, and
`rewrite_wildcard_lift` in `compile_to_typed` immediately before `check_types`,
in the same order as `parse_and_check`.

### #209 — unwrap `Export`
`is_script_style` unwraps `TopLevel::Export(e)` recursively (its `inner` is a
`Box<TopLevel>`) when computing `has_other_defn`, so an `export defn` counts as
a defn.

### #197 — FloatVal fallback for out-of-i64 integers
In `parse_number`, attempt `json_signed_integer` first; on error, parse the
same literal as `Float64` and return `FloatVal` (guarded by `json_finite` so a
pathological literal still errors). Exact in-range integers keep the `IntVal`
path, so `9223372036854775807` stays exact.

## Named tests

| Test | Proves |
|---|---|
| `typechecker::tests::reflect_target_in_contract_is_type_checked` | invariants 1, 2 |
| `typechecker::tests::contract_undeclared_name_is_rejected` | invariant 2 |
| `canonical::tests::contractless_defn_round_trips_without_brackets` | invariant 3 |
| `pipeline::tests::compile_to_typed_runs_enum_variant_rewrite` | invariant 4 |
| `script_plugin::tests::export_defns_are_not_a_script` | invariant 5 |
| `tests/tier1/json_bigint.bv` (+ `.golden`) | invariant 6 |
| `conformance_sweep`, `gate.sh quick`, `praetor validate --warn` | invariant 7 |

## Documentation

- `BUGS.md`: one entry per fixed defect (root cause, evidence, fix, regression
  pin), following the existing entry style.
- Close #203, #200, #155, #153, #151 on GitHub with the reproduction evidence
  from this research (they are fixed; the issues were stale).
- Close #213, #201, #207, #209, #197 when their commits land.
- The stale 2026-11-12 `coll_resize` entry was already corrected to FIXED in
  the previous commit.

## Out of scope
- No change to the prover, the reclamation machinery, or the reflection
  target set.
- #201's secondary observation (fmt reordering / parenthesisation) is not a
  defect and is not changed.
- No new reflection targets.

## Undo
Each fix is a small, isolated edit in one file (plus one stdlib function and
one fixture); each commit reverts independently.
