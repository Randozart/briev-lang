# #301: `parallel` not lowered in LLVM backend

> Provenance: ported from the VITRIOL workspace (`VITRIOL/.opencode/plans/`), where the briev-infer engine is built as a forcing function on this compiler. Cross-references to `briev-infer` / engine timings point at that sibling project.

**Date:** 2026-12-17 · **Repo:** `briev-lang` · **Issue:** [#301](https://github.com/Randozart/briev-lang/issues/301)

## Root cause

The `parallel` iteration keyword is parsed and analyzed (`foreach_parallel` field set on `ReductionInfo` and `HirReduction`), but the **LLVM backend does not honor it**:

1. **`FloatLicence::from_names`** (`src/backend/llvm/context.rs:1284`) only recognizes `"approx"`, `"exact"`, `"seq"` — the `parallel` modifier falls into the `_ => {}` catch-all and is **ignored**.

2. **`emit_foreach_statement`** (`src/backend/llvm/emit_stmt.rs:2026`) **does not set the float licence** based on the loop's modifiers. The licence is only set at the **defn level** (from `d.modifiers`), not at the loop level. So even if `from_names` recognized `parallel`, the outer loop's `parallel` would not license the inner loop body's float arithmetic.

## Fix

### Part 1: `FloatLicence::from_names`

Add `"parallel" => approx = true` to the match in `src/backend/llvm/context.rs:1294`:

```rust
match name.as_ref() {
    "approx" | "parallel" => approx = true,
    "exact" | "seq" => return FloatLicence::Precise,
    _ => {}
}
```

### Part 2: `emit_foreach_statement`

Set the float licence for the loop body based on the loop's modifiers:

1. **Save** the current `backend.fun.float_licence`.
2. **Derive** the loop's licence from its modifiers (using `FloatLicence::from_names` on the modifier names).
3. **Set** `backend.fun.float_licence` to the derived licence.
4. **Emit** the loop body.
5. **Restore** the saved licence.

The loop's modifiers are available in the `HirStmtKind::Foreach` (the `modifiers` field). The `emit_foreach_statement` function needs to receive the modifiers (currently it doesn't — the caller passes `item`, `list`, `body` but not `modifiers`).

## Implementation

### Files changed

- `src/backend/llvm/context.rs` — `FloatLicence::from_names`: add `"parallel"`.
- `src/backend/llvm/emit_stmt.rs` — `emit_foreach_statement`: accept modifiers, set/restore licence.
- `src/backend/llvm/emit_hir_stmt.rs` — `emit_foreach_statement_hir`: pass modifiers to `emit_foreach_statement`.

### Invariants

- **I1 (parity):** A program with no `parallel` loops lowers bit-identically to today (the licence is `Precise` by default, so the emitted text is unchanged).
- **I2 (licence):** A `parallel` loop's body gets `Approx` licence (the float arithmetic in the body can be reassociated/contracted).
- **I3 (restore):** The licence is restored after the loop body, so subsequent code is unaffected.

## Verification

- **Unit test**: A `parallel` loop with a float fold emits `reassoc contract` flags on the float ops in the body.
- **Integration test**: The Q21 `q18_chat` run produces the same tokens as the golden (I1) and is measurably faster (I3 from the Q21 plan).

## Out of scope

- **GPU/PTX lowering** — the `parallel` keyword is a CPU/LLVM licensing change.
- **Outer-loop parallelization** — the LLVM backend can reorder/parallelize the loop iterations, but that's a separate optimization (the licence only enables reassociation of the float arithmetic in the body).
