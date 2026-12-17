---
schema: "codex-work-plan/v1"
created_at: "2026-12-17T15:16:12+01:00"
timezone: "Europe/Amsterdam"
status: "completed"
baseline_commit: "28a5ff93d5a0d2707cd2de1025fb78b95f9fbbce"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-17-083300-browser-replay-scheduler.md"]
---

# owned-storage-control-flow-and-local-shadowing

## Purpose

Fix the two Briev compiler defects blocking AssemBLOCK's live typed program model: unsound unconditional releases for conditionally owned locals and local-variable writes shadowed by root state fields.

## Approach and alternatives

Make guarded and zero-or-more loop ownership/freshness merges path-sensitive (retain only names owned/fresh on every incoming path; do not promote branch-only ownership), track escape summaries through ArrowAssign/Foreach/Match, and give local let bindings precedence over root state-field stores in emit_assign_statement. Add a wasm/browser execution regression for the conditionally assigned string plus HIR and LLVM-shape tests, then merge the branch back to main and re-enable live model synchronization in index.rbv.

- Only renaming AssemBLOCK locals and avoiding live model calls would leave the compiler unsound. A full per-local runtime ownership flag is more precise but substantially expands HIR/LLVM state; the ownership pass already accepts conservative leaks when ownership is not proven, so path-sensitive intersection with an explicit undecided event is the proportionate sound fix. Relaxing WebHeap.free was rejected because it would mask real double frees.

## Scope and documentation

Briev compiler ownership analysis (src/hir/owned_storage.rs), allocation escape summaries (src/analysis/allocation.rs), LLVM assignment emission (src/backend/llvm/emit_stmt.rs), focused unit/integration/wasm regressions, and BUGS.md. AssemBLOCK changes stay out of this compiler branch.

## Verification

- Before-fix reproductions fail; after fix cargo test focused ownership/LLVM tests pass, brievc build executes the wasm fixture without Invalid allocation pointer, brievc memcheck shows no invalid release, scripts/gate.sh quick and conformance_sweep pass, compiler library tests, Praetor on changed dirs, brievc freshness and git diff checks pass. Then merge into main, rerun AssemBLOCK CORE-002 tests and re-enable live model sync.

## Results and evidence

- Before/after: the conditional-String fixture emitted an unconditional `call void @free` in `@check` on the baseline and no unconditional free after the change; the browser reproduction changed from `RangeError: Invalid allocation pointer at WebHeap.free` with the txn rolled back to a committed txn (state 2). The local-shadow reproduction went from invalid LLVM (`use of undefined value '%state'`) to a valid local alloca store.
- Ownership merges for `Guarded` and `Foreach` now intersect owned/fresh/selector state with the pre-path state and record branch-only holders as `UndecidedInit`. Allocation escape/retention summaries traverse `ArrowAssign`, `Foreach` and `Match`, and `dest <- value` propagates parameter origins through local container destinations. LLVM assignment emission now gives local bindings precedence over same-named root state fields for both plain globals and structural-sum field stores.
- Focused tests passed: `conditional_fresh_string_is_not_released_unconditionally`, `loop_body_fresh_string_is_not_released_unconditionally`, `arrow_assign_propagates_parameter_origin_to_returned_container`, `foreach_body_contributes_to_escape_summary`, `test_local_let_write_shadows_state_field`, `conditional_string_owner_is_not_freed_unconditionally`, and the wasm fixture `rbv_owned_storage_wasm` (`['f0', 't1']`).
- Complementary conformance sweep passed: `cargo nextest run -p briev-compiler --lib -E 'test(~conformance_sweep)'` — 1 passed.
- Full quick gate passed on the final tree (with network access for the gate's localhost socket tests): `target/gate-results/20261217T152959Z-febcd0c9e494/manifest.json` — 4563/4563 tests. The first sandboxed run recorded 4478/4563 because four localhost socket tests cannot bind in the network-restricted sandbox; all four passed when rerun unrestricted.
- Static checks: `cargo build --bin brievc` clean with respect to changed code; `git diff --check` passed. Praetor on `src/hir`, `src/analysis` and `src/backend/llvm` produced the same diagnostic counts as the baseline (143 / 399 / 553) with no diagnostics on the changed helpers.
- `BUGS.md` records both fixed defects.

## Change history

- 2026-12-17T15:16:12+01:00 — Plan created before implementation.
- 2026-12-17T16:32:00+01:00 — Completed — ownership/escape/LLVM fixes, wasm and regression tests, quick gate pass and conformance sweep recorded; ready to merge into main and resume AssemBLOCK.
