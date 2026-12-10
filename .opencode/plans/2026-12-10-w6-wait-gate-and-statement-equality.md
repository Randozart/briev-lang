# W6 close-out: `wait` codegen parity + eliminate the `Statement` equality hazard

**Date:** 2026-12-10
**Parent plan:** `.opencode/plans/2026-12-09-hardware-closure-and-allocation.md` §3 W6
**Trigger:** W6 landed parser→AST→typechecker→HIR→codegen, then the fixture test
failed on `assertion left == right failed: HIR/AST swan-song drift`
(`src/backend/mod.rs:976`). Two days of reading walkers found nothing, because the
maps were identical — the *equality relation* was wrong.

## Root cause (established, not guessed)

`impl PartialEq for Statement` (`briev-verify/src/ast/top.rs:585`) is hand-written
because `InlineDefn(Definition)` could not derive it. It ends in a deliberate
fail-loud catch-all `_ => false` (impl line 109) and enumerates variants by hand.
Set-differencing the declared variants against the handled arms:

```
DECLARED BUT NOT HANDLED: Expect Wait
```

`Wait(x) == Wait(x)` therefore evaluates to `false`, so two structurally identical
swan-song maps compare unequal and the drift assertion fires. `Expect` has been
latently broken since 2026-11-10, masked only because `Expect` is legal
exclusively inside `test` bodies.

**The class of defect:** adding a `Statement` variant is compiler-checked in every
`match` (non-exhaustive arms are an error) but *not* in a manual `PartialEq` with a
catch-all. The compiler had nothing to say, and every gate stayed green — the
fixture test only caught it because a `wait` happened to reach an equality
comparison.

Three further defects were found while confirming the root cause:

| # | Defect | Evidence |
|---|--------|----------|
| D2 | `wait` emits its condition in the AST lane but **not** the HIR lane (the default lane), while its comment claims it does | `emit_stmt.rs:894` calls `emit_expr`; `emit_hir_stmt.rs:1296` emits nothing. Precedent for the correct shape: `HirStmtKind::Check` at `:1282` calls `emit_hir_operand` |
| D3 | The W6 gate file is **git-ignored**, so it would never be committed or run | `git check-ignore` → `.gitignore:118` `test_*` matches `tests/test_wait_timing_gate.rs`. Also `QUICK_INTEGRATIONS` (`scripts/gate_selection.py:36`) is a curated list, so a new `tests/*.rs` suite does not run per-commit |
| D4 | Three typechecker collectors group `Check(e) \| Gate(e)` without `Wait(e)` | `src/typechecker/mod.rs:9462`, `:9509` (expression collection), `:10545` (`substitute_stmt_types` — generic substitution does not descend into the wait condition) |

## Fixed by construction, not by discipline

The right fix is not "add the `Wait` arm." It is to make the hazard impossible:
`Statement` equality has exactly **one** consumer repo-wide (the drift assert at
`src/backend/mod.rs:976`), and the five types that blocked derivation lack only
`PartialEq` — every field is derivable (`String`, `Type`, `Span`, `usize`, `Vec`,
`Box`). Deriving deletes ~120 lines and makes every future variant correct with
zero human attention. This is Golden Rule 26 applied to correctness: lifetime (of
the equality relation) by construction.

## Invariants

1. **Statement equality is structural and reflexive for every variant, enforced by
   the compiler.** No manual `impl PartialEq for Statement` exists; a new variant
   cannot fall through to a catch-all. → `statement_equality_is_structural_for_every_variant`
   (unit test, `briev-verify/src/ast/top.rs` `#[cfg(test)]`; asserts
   `Wait(x)==Wait(x)`, `Wait(x)!=Wait(y)`, `Expect(x)==Expect(x)`,
   `Match(a)==Match(a)`, two distinct `InlineDefn`s `!=`).
2. **HIR and AST swan-song maps are equal for a program whose body contains
   `wait`.** → the `debug_assert_eq!` at `backend/mod.rs:976` in debug builds, plus
   `tier1_corpus_compiles_links_and_runs` compiling the fixture.
3. **`wait <e>` evaluates its condition in both lanes, identically** (so an
   observable intrinsic such as the monotonic clock is not silently dropped under
   the default HIR lane). → `wait_timing_gate.ir.skeleton` pin contains the clock
   load; the fixture is in `HIGH_RISK_FIXTURES` (`tests/ir_skeleton.rs:178`), which
   makes a missing pin a failure rather than a skip.
4. **The wait condition participates in expression collection and in type
   substitution.** → `wait_condition_is_collected_and_substituted` (typechecker
   module test): the condition's identifiers are collected and a generic type
   parameter inside `wait` is substituted.
5. **The W6 fixture is gated per commit and cannot be silently un-gated.** →
   `tests/tier1/wait_timing_gate.bv` + `.golden`, auto-discovered by
   `tier1_corpus_compiles_links_and_runs` (`tests/daily_use_smoke.rs:459`, in
   `QUICK_INTEGRATIONS`); golden floor ≥130, count rises 148→149.
6. **`wait` semantics are disclosed, not implied.** The emitted code evaluates the
   condition and does not spin; the doc comment and SPEC say so. A real
   spin-until-true needs block restructuring (LLVM forbids a label mid-basic-block)
   and is a separate workstream.

## Named tests

| Test | Pins |
|------|------|
| `statement_equality_is_structural_for_every_variant` | Invariants 1 |
| `wait_condition_is_collected_and_substituted` | Invariant 4 |
| `ir_skeleton_sweep` (new pin) | Invariant 3 |
| `tier1_corpus_compiles_links_and_runs` (new fixture) | Invariants 2, 5 |
| `tier1_corpus_reports_stdout_drift` (existing planted-drift control) | Invariant 5 |

## Steps

1. Derive `PartialEq` on `VariadicParam`, `Definition`, `TypeParam`, `OutputType`,
   `TypeBinding`; then `#[derive(PartialEq)]` on `StmtMatchArm` and `Statement`;
   delete both manual impls. Add the invariant-1 unit test.
2. Fix `HirStmtKind::Wait` to evaluate its operand via `emit_hir_operand` and
   discard the value, matching the AST lane exactly. Correct the lying comment.
3. Add `Wait` to the three typechecker collectors (`:9462`, `:9509`, `:10545`).
   Add the invariant-4 unit test.
4. Replace the fixture with `wait ClockMonotonicNs#() / 1_000_000; Print#(…)` +
   `.golden`; delete the git-ignored `tests/test_wait_timing_gate.rs`.
5. Add the fixture to `HIGH_RISK_FIXTURES`; generate the pin with
   `UPDATE_SKELETONS=1 cargo test --test ir_skeleton`; verify the pin contains the
   volatile clock load.
6. Keep the correct W1-era `Wait` arms in `backend/llvm/context.rs`
   (`collect_free_expr`) and `emit_toplevel.rs` (`has_observable_expr`).
7. Verify: `cargo build --release` (no new warnings), `bash scripts/gate.sh quick`,
   `cargo nextest run --workspace` (covers `briev-verify`). Commit in two stages and
   push to main.

## Out of scope (stated, not hidden)

- A real spin-until-true lowering (needs basic-block restructuring).
- A timing-correctness gate ("the program actually blocks ≥ N ms").
- Other `Statement`-matching gaps outside the three collectors fixed here. The
  derivation removes the *equality* hazard class permanently; it does not audit
  every grouped match arm in the tree.
- `wait` condition type: mirrors `Gate`, which does not require `Bool`. Consistency
  with the existing surface beats inventing a new rule here; a `Bool` requirement
  would be a separate, deliberate language decision.

## Defects found during GRIND (beyond the four above)

**D6 — the W1 device fixture made the tier1 corpus gate red.**
`tests/tier1/device_register_file.bv` executes a volatile access at `0x40010000`,
which is unmapped in a hosted process, so `tier1_corpus_compiles_links_and_runs`
SIGSEGV'd on it. Confirmed by running the harness single-threaded:
`device_register_file: run failed (signal: 11 (SIGSEGV))`. W1 landed with a
compile-and-inspect test only, and the corpus gate was not run in that commit.
Fix: `tests/tier1` is the RUNNABLE corpus; the fixture moved to
`tests/fixtures/`, its test now uses `CARGO_BIN_EXE_brievc` (it ran a nested
`cargo build --release` from inside `cargo test`) and writes IR to `target/`; the
`.ebv` moved to `tests/electronics/`, where `corpus_parity_for_ebv_fixtures`
actually sweeps it. The rule is stated in the corpus test's doc comment.

**D7 — the numeric-`SysCall#` scanner counted comments.**
`stdlib_header_conformance::scan_numeric_syscall_args` matched
`// this used SysCall#(7, ...)` in `lib/std/os/poll.bv:40` — a provenance comment
the syscall wave itself added. The gate rejected its own documentation. The
per-line predicate is now `numeric_syscall_offence` (a `//` before the call means
the call is commented out) and ships the ambiguous inputs as
`numeric_syscall_classifier_ignores_comments`.

**D8 — a pre-existing red `full` gate.** Ten failures, nine pre-existing (the
width-literal ratchet reproduces byte-for-byte from `git show HEAD:<file>`, and
`reclamation.rs` carries another agent's uncommitted work). The table is in
`BUGS.md` so the next session does not re-investigate. This is why the `full`
run is not used as the acceptance gate here; the per-suite evidence is.

## Verification record

| Check | Result |
|---|---|
| `briev-verify` lib: `statement_equality_is_structural_for_every_variant` | PASS |
| `cargo test --lib wait_condition_is_collected_and_substituted` | PASS |
| `cargo test --test test_device_register_file` | PASS |
| `cargo test --lib corpus_parity_for_ebv_fixtures` (now includes the device `.ebv`) | PASS |
| `cargo test --test ir_skeleton` (all 3, incl. new pin) | PASS |
| `cargo test --test ir_skeleton` under `UPDATE_SKELETONS=1` | SKIP with a loud message (was a confusing self-inflicted failure) |
| `cargo test --test stdlib_header_conformance` | PASS (3 tests) |
| `daily_use_smoke::tier1_corpus_compiles_links_and_runs` | PASS (SLOW, 1211 s — includes the new `wait` fixture) |
| debug-profile compile of the `wait` fixture (drift assert live) | PASS — no drift |
| emitted IR: `%t = call i64 @briev_clock_monotonic_ns()` inside `@main` | present |

## Rollback

Each step is independently revertible. Step 1 is the only wide edit
(`briev-verify/src/ast/top.rs`) and it is purely additive-to-derive plus deletion of
two impls; reverting restores the manual impls verbatim from git.
