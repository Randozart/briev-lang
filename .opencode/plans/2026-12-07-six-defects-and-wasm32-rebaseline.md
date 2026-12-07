# 2026-12-07 — Six BUGS.md defects + wasm32 re-baseline + PR #225 review

**Status:** PLAN. Three stages, in order. Each stage is additive; the existing
optimization paths are never modified.

## Invariants

1. **Portable register names resolve.** Test: `resolve_real_accepts_portable_names`.
2. **Corpus harness collects all failures.** Test: `tier1_corpus_reports_all_failures`.
3. **Asm errors are diagnostics, not panics.** Test: `asm_errors_are_typeerrors`.
4. **VM `reg` is a compile error.** Test: `vm_reg_is_rejected`.
5. **Lane-disposition gate is total.** Test: `every_intrinsic_has_lane_disposition`.
6. **Device shift is total.** Test: `device_shift_count_is_clamped`.
7. **wasm32 baseline is honest.** Test: `wasm32_baseline_matches_fresh_build`.
8. **PR #225 integrates cleanly.** Test: `pr225_integrates_cleanly`.

## Stage 1 — Six BUGS.md defects

**Change:** Fix the six open defects from the typed-asm wave (BUGS.md 2026-12-06).

1. **`BadRegisters::resolve_real`** — fall back to `exists()`/`resolve()` when the
   alias lookup misses. `src/backend/bad/registry.rs:417`.

2. **Tier1 corpus harness** — collect all failures instead of fail-fast. Add a
   hold-out manifest for known-bad fixtures. `tests/daily_use_smoke.rs:402`.

3. **`Asm#`/physreg errors** — validate at the typechecker or thread `Result`
   through the intrinsic emitter. `src/backend/llvm/intrinsics.rs`.

4. **`reg` VM lane** — flip the flag to `false` (no VM fixtures declare `reg`).
   `src/backend/vm/mod.rs:43`.

5. **Lane-disposition gate** — derive from `REGISTERED_INTRINSICS` instead of a
   hardcoded array. `src/backend/llvm/normalizer.rs:410`.

6. **Device shift totalise** — replicate `emit_total_shift` clamp in SPIR-V/PTX.
   `src/backend/spirv/lower.rs:1883`.

**Files:**
- `src/backend/bad/registry.rs`
- `tests/daily_use_smoke.rs`
- `src/backend/llvm/intrinsics.rs`
- `src/backend/vm/mod.rs`
- `src/backend/llvm/normalizer.rs`
- `src/backend/spirv/lower.rs`

**Tests:**
- `resolve_real_accepts_portable_names`
- `tier1_corpus_reports_all_failures`
- `asm_errors_are_typeerrors`
- `vm_reg_is_rejected`
- `every_intrinsic_has_lane_disposition`
- `device_shift_count_is_clamped`

## Stage 2 — wasm32 re-baseline

**Change:** Re-derive `config/cross-target-baseline.toml` wasm32 against a freshly
built compiler on the current 148-fixture corpus. Fix the classifier so liveness
warnings are never FAIL. Triage the 13 failures (6 width-class + accel_lane_report
+ physreg_roundtrip).

**Files:**
- `config/cross-target-baseline.toml`
- `scripts/cross_target_ir.sh`

**Tests:**
- `wasm32_baseline_matches_fresh_build`

## Stage 3 — PR #225 review

**Change:** Review the aggregate-return escape partitioning PR (+1808/−88). Verify
it doesn't conflict with the reclamation work we just landed. Approve or request
changes.

**Files:**
- (review only, no changes to main)

**Tests:**
- `pr225_integrates_cleanly`

## Verification

- `cargo test --lib bad` — bad register tests pass.
- `cargo test --lib daily_use_smoke` — daily_use_smoke passes.
- `cargo test --lib intrinsics` — intrinsic tests pass.
- `cargo test --lib vm` — VM tests pass.
- `cargo test --lib normalizer` — normalizer tests pass.
- `cargo test --lib spirv` — SPIR-V tests pass.
- `bash scripts/cross_target_ir.sh --triple wasm32-unknown-wasi` — wasm32 sweep
  passes.
- `bash scripts/gate.sh quick` — quick gate passes.
