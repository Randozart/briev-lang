# Handoff spec: make `Load#` a smart intrinsic (return the pointee type)

**Date:** 2026-12-18
**Scope:** compiler feature (briev-lang), handoff to the compiler team.
**Depends on:** #309 (implicit Int→Float bitcast), b8mid commit `a049f9f`.

## Motivation

The b8mid gather (commit `a049f9f`) now does `g_bact8[...] = Load#(...)` — an **implicit Int→Float** assignment. `Load#` returns `Int` (raw byte load). The gather is bit-identical **only because** #309's current behavior (implicit = bitcast = `f32::from_bits` = bit-preserving float copy) is in place. If #309 is resolved with option (b) (reject implicit Int→Float), the gather breaks.

**The clean fix**: make `Load#` a "smart intrinsic" that returns the **pointee type** when the address is a typed `Ptr<T>`. This decouples the b8mid gather from #309 entirely — `Load#(p: Ptr<Float>)` → Float, no implicit coercion.

## Current state

### `Load#` (raw byte load)

- **Typechecker** (`src/typechecker/mod.rs:5211`): "A `Load#(ptr, W)` reads W bytes as an integer — the result is in the Int domain."
- **LLVM emitter** (`src/backend/llvm/intrinsics.rs:2172`, `emit_load`): always returns `Type::int()`. Loads W bytes, zext/truncs to the Int width.
- **Usage in the engine**: ~1700 calls, mostly over `PtrAdd#(m.ptr, off)` (raw pointer arithmetic) with byte widths (1, 2, 4).

### `VolatileLoad#` (typed pointee load)

- **Typechecker** (`src/typechecker/mod.rs:3148`): "VolatileLoad# returns the POINTEE type, not the pointer itself." If the argument is `Ptr<T>`, the return type is `T`.
- **LLVM emitter** (`src/backend/llvm/intrinsics.rs:2363`, `emit_volatile_load`): loads the pointee type directly (`load volatile {llvm_ty}, ptr ...`).
- **Usage in the engine**: 0 calls (the engine uses `Load#`, not `VolatileLoad#`).

## Proposed change

### Option A: make `Load#` return the pointee type for typed `Ptr<T>` arguments

1. **Typechecker**: when the first argument to `Load#` is `Ptr<T>`, return `T` (not `Int`). When the argument is a raw `Int` (or `PtrAdd#` over a raw pointer), return `Int` (current behavior).
2. **LLVM emitter**: when the argument is `Ptr<T>`, lower a typed load (like `VolatileLoad#` does) — `load {llvm_ty}, ptr ...` where `llvm_ty` is the LLVM type of `T`.
3. **Migration**: update all `Load#` call sites that currently rely on the Int return type. Most are over raw `PtrAdd#` (raw pointer arithmetic) — these keep the Int return. The typed `Ptr<T>` call sites (if any) would get the pointee type.

### Option B: add a new `LoadT#` intrinsic (typed pointee load)

1. **Typechecker**: `LoadT#(p: Ptr<T>) -> T` (no byte-width argument).
2. **LLVM emitter**: lower a typed load (like `VolatileLoad#` does).
3. **Migration**: update the b8mid gather to use `LoadT#` instead of `Load#`.

**Recommendation**: Option A (make `Load#` smart) is cleaner — it avoids a new intrinsic and keeps the call-site syntax the same. The typechecker already has the pointee type (from `VolatileLoad#`), so the change is localized.

## Invariants

- **I1**: all existing `Load#` call sites that use raw `Int` addresses (or `PtrAdd#` over raw pointers) keep the Int return type (bit-identical).
- **I2**: new `Load#` call sites over typed `Ptr<T>` get the pointee type `T`.
- **I3**: the b8mid gather (`g_bact8[...] = Load#(...)`) compiles without an implicit Int→Float coercion (decoupled from #309).
- **I4**: no behavior change for the existing engine (all `Load#` calls over raw addresses are unchanged).

## Scope

- **Typechecker**: `src/typechecker/mod.rs` — the `Load#` return-type inference (line 5211 area).
- **LLVM emitter**: `src/backend/llvm/intrinsics.rs` — `emit_load` (line 2172). Add a typed-load path for `Ptr<T>` arguments.
- **Tests**: add a tier1 test for `Load#` over a typed `Ptr<Float>` (returns Float, no implicit coercion).
- **Docs**: update `spec/SPEC.md` and `docs/architecture/intrinsics-vs-stdlib.md` to document the smart `Load#` behavior.

## Handoff

This is a compiler feature (briev-lang), not something I can do directly. The compiler team should:
1. Implement the typechecker + emitter changes (Option A).
2. Add a tier1 test.
3. Update the docs.
4. Refresh the pin.

After the pin is refreshed, the b8mid gather can be updated to use the smart `Load#` (if it's over a typed `Ptr<Float>`), or left as-is (if it's over a raw `Int` address). The b8mid gather currently uses `Load#(rbd0 + ..., 4)` (raw Int address) — so it would keep the Int return type and still need the implicit Int→Float. The smart `Load#` would help if the gather is rewritten to use a typed `Ptr<Float>` address.

## Next steps

1. **File a GitHub issue** for the smart `Load#` feature (Option A).
2. **Track #309** — when the compiler decides (a) numeric or (b) reject, update the b8mid gather accordingly.
3. **Scope Q20-C** (engine side, my scope) — 10 `qb5_acc_*` + `qb5_row`, 5-lane batch phases, generator changes.
