# PR 174 merge + PR 173 rebase — execution plan (2026-11-29)

Research: `.opencode/plans/2026-11-29-open-prs-research.md` (verified: PR 174
all 19 checks SUCCESS on the combined state, MERGEABLE; PR 173's failing CI
evidence was the main-trunk breakage my hotfix wave fixed).

## Steps

1. **Merge PR 174** (merge commit, repo convention) via `gh pr merge 174
   --merge`; pull main locally.
2. **Post-merge gates on main**: `scripts/gate.sh quick`; `daily_use_smoke`;
   `rbv_router`; `rbv_list_each_wasm`; both-triple sweep; determinism.
3. **Rebase PR 173** onto the post-174 main (`git rebase main` on its branch,
   force-push with lease), then let CI re-run; expect the previously failing
   checks to pass (they were main-trunk failures now fixed).
4. **Disposition**: task 34's two pre-existing items (Browser gates trap,
   rbv_list_each_wasm) should be closed by 174's second commit
   (`resolve cast-lane callee param at target width`) — verify on main.
5. **Cleanup**: delete superseded `.opencode/plans/*` scratch files.

## Invariants (each pinned by a test)

1. **wasm32 + aarch64 sweeps stay 0** — `scripts/cross_target_ir.sh` (baseline
   record `config/cross-target-baseline.toml` = 0/0; any failure fails CI).
2. **Native IR unchanged except stale-fact fixes** — 434 `backend::llvm` tests
   + `benchmarks/ll_determinism_check.sh --quick` byte-identical.
3. **Mid-body fact preservation survives** — the PR updates the
   `begin_function` pin and keeps `restart_register_names` preservation
   (epoch bump only, no clear); `rbv_list_each_wasm` is the behavioral gate
   (its 2026-11-25 regression was the opposite failure mode).
4. **daily_use_smoke 54/54, rbv_router green, rbv_list_each_wasm green** —
   the PR's CI already shows this on the combined state.
5. **PR 173's ownership fix stays orthogonal** — its own 3 units + fixture
   must stay red-before/green-after on the rebased branch.

## Named tests

- `cross_target_baseline::*` (8 tests, incl. the 3 classifier pins)
- `daily_use_smoke::generated_foreach_binding_keeps_entry_slot`
- `daily_use_smoke::obj_globals_golden_output`
- `rbv_router::router_smoke_gate`
- `rbv_list_each_wasm::per_instantiation_list_each_builds_for_wasm`
- `backend::llvm::tests::test_cast_int_to_string_lane_matches_callee_width_on_wasm32` (new in 174)
