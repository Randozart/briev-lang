# PR Merge Wave 2026-12-03

## Invariants

1. **All PRs merge cleanly** — each PR branch merges into main without conflicts (or with `-X ours` if main is authoritative).
2. **Compiler builds** — after each merge, `cargo build` succeeds with no new warnings.
3. **Tests pass** — after each merge, `bash scripts/gate.sh quick` passes.
4. **No behavioral regression** — existing tests (tier1 corpus, conformance sweep) still pass.
5. **PRs closed after merge** — each merged PR is closed on GitHub.
6. **Branches deleted after merge** — each merged PR's branch is deleted locally and on the remote.

## Actual Merge Order (2026-12-03)

The original plan (S1–S4) was revised during GRIND due to dependencies:

1. **PR #206 first** (not last) — its regression test (`bool_param_return`) is pulled in by PR #215's branch, so #206 must land before #215.
2. **PR #215** — merged after #206.
3. **PR #212** — merged after #215.
4. **PR #210** — merged after #212.

## #206/#202 Interaction (Critical)

PR #206 was cut from the `codebender` base, which PREDATES the #191–#195 wave AND the #202 re-land. Cherry-picking #206's `emit_expr.rs` silently reverted #202's `emit_defn_as_closure_value` feature (added in `4f3617b9e`), causing the tier1 corpus test to fail on `fn_param_defn_call`.

**Fix:** Re-added `emit_defn_as_closure_value` + its call site in `emit_user_call_args` (commit `408a42322`).

## #206 Regression: `inline_struct_field_arg`

PR #206's changes to call-site marshaling broke the #192/#193/#195 wave's fix for `inline_struct_field_arg` (field projection passed to a `ptr` parameter). The call site was not marshaling the boxed-word handle (i64) to a `ptr` before calling the callee.

**Fix:** Record the emitted width (BOXED_WORD) in `inline_field_handle` (commit `2e7a1c5f5`). This allows the call-site marshaling code to detect the i64 handle and convert it to a `ptr` parameter.

## Known Issue: `struct_bare_let_storage` Corpus Harness

> **Superseded 2026-12-04:** this was NOT a harness bug. A stale
> `target/release/brievc` hid a real codegen defect (bare struct-let slot held
> an uninitialised handle). Fixed; see `BUGS.md` 2026-12-04 and the
> `value_slot_llvm_type` / bare-let image allocation changes. The original note
> is kept as the historical record.

The `struct_bare_let_storage` fixture passes when built and run manually, but fails when run through the tier1 corpus harness (invalid IR). This is a pre-existing issue with the corpus harness (it produces a different `.ll` than the manual build), not a bug in the compiler.

## Verification

- `cargo build` — clean
- `bash scripts/gate.sh quick` — PASS
- `bash scripts/gate.sh full` — 4733 passed, 1 failed (`struct_bare_let_storage` corpus harness issue), 20 skipped
- PRs #206, #215, #212, #210 — all closed
- Pushed to origin/main: `d7ef95f35..2e7a1c5f5`

## Undo

If a merge breaks the compiler:
1. `git revert <merge-commit>` to undo the merge
2. Delete the branch
3. Record the failure in BUGS.md
