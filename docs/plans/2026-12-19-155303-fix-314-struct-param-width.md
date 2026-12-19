---
schema: "codex-work-plan/v1"
created_at: "2026-12-19T15:53:03+01:00"
timezone: "Europe/Amsterdam"
status: "completed"
baseline_commit: "a38659b53eee1943aa30376391dcb5dc9c793565"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-19-151658-issue-ledger-reconciliation.md"]
---

# fix-314-struct-param-width

## Purpose

Fix Briev issue #314: a by-value struct parameter copied into a returned struct field emits invalid wasm32 IR because parameter-prologue width facts are retired by the body register-namespace restart.

## Approach and alternatives

Preserve the current body epoch's emitted-width facts across the defn parameter-prologue restart, so values such as %ac0 remain known as i64 when struct field copying calls pointer_from_handle; add a wasm32 regression test that verifies the emitted module and document the bug in BUGS.md.

- Move the namespace restart before parameter binding to remove the mid-body reset entirely; rejected initially because it changes generated register numbering broadly and risks snapshot churn. Replaying recorded prologue facts keeps IR names stable and directly addresses the lost-width defect.

## Scope and documentation

src/backend/llvm/context.rs, src/backend/llvm/emit_toplevel.rs, tests/issue314_struct_param_copy_wasm.rs, BUGS.md and this plan

## Verification

- New wasm32 regression test fails before the fix and passes after; cargo build; cargo test --lib backend::tests; bash scripts/gate.sh quick; conformance library check; cargo build with no new warnings; praetor validate --warn --target src/backend/llvm; git diff --check.

## Results and evidence

- **Root cause:** `emit_definition` records the parameter prologue's `%ac{i}` width facts (i64 boxed handle), then calls `restart_register_names()`, which advances the width-channel epoch and retires those facts before the body emits. `pointer_from_handle` saw no fact and fell back to the target word, emitting `inttoptr i32 %ac0` over `%ac0 = ptrtoint ptr %arg0 to i64`.
- **Implementation:** `FunctionContext::snapshot_current_widths` captures current-epoch facts; `emit_definition` snapshots the parameter-prologue facts, performs the namespace restart, and `restore_current_widths` re-records them in the new epoch. The parameter registers remain live in the body, and generated body registers still overwrite their own names as they are emitted. `tests/issue314_struct_param_copy_wasm.rs` compiles the reduced shape for wasm32 and asserts valid IR plus the `trunc i64 %ac0 to i32` narrowing. `BUGS.md` records the defect and rationale.
- **Disproof:** on unfixed baseline `a38659b53`, the new regression test fails (`inttoptr i32 %ac0` over the i64 handle); the earlier standalone RBV reproduction also failed the emitted-module check. After the fix the regression test passes and a browser run of the corrected RBV reproduction rendered `result = 16` with no page errors.
- **Checks:** `cargo build --release --bin brievc` passed; `cargo test --offline --test issue314_struct_param_copy_wasm` passed; `cargo test --offline --test wasm32_parity` passed 9/9; `cargo fmt --check` passed; `bash scripts/gate.sh quick --runner nextest` passed with 4681/4681 tests after running outside the restricted network sandbox (manifest `target/gate-results/20261219T153758Z-a91ab9c65df7/manifest.json`; the first in-sandbox quick run had only the known loopback/socket failures, all re-verified green with network); `cargo test -p briev-compiler --lib conformance_sweep` passed; new test file passed Praetor; changed source files show only pre-existing Praetor diagnostics and none on the added methods.
- **Scope update:** `benchmarks/RUNS.md` was updated by the gate runner with the quick-gate rows, and is included in the fix commit.

## Change history

- 2026-12-19T15:53:03+01:00 — Plan created before implementation.

- 2026-12-19T16:49:49+01:00 — Fixed #314 by preserving parameter-prologue width facts across the defn body namespace restart; added regression coverage and BUGS entry; quick gate, conformance, release build and focused wasm tests passed.
