# Issue #190: Struct-Returning Match Frame-Image Escape

## Root Cause
A `defn` that returns a plain struct through a `match` expression materializes the struct literal as a **stack frame image** (`alloca i8, i64 N`). The match arm returns the `ptrtoint` handle to the dead frame; the caller reads it after the function returns, causing a silent segfault at `-O2`/`-O3`.

## Fix
When a match arm returns a struct-typed value, the struct must be materialized in a **heap-allocated** object (via `Alloc#`), not a stack frame image. This ensures the returned handle remains valid after the function returns.

## Invariants
1. **I1**: A struct-returning match arm returns a heap-allocated handle, not a stack frame image. (Test: `tests/tier1/struct_match_return.bv`)
2. **I2**: The returned handle is valid after the function returns. (Test: `tests/tier1/struct_match_return.bv` runs without segfault)
3. **I3**: Non-struct matches are unchanged. (Test: existing match tests pass)
4. **I4**: Struct literals in non-match contexts are unchanged. (Test: existing struct tests pass)

## Tests
- `tests/tier1/struct_match_return.bv` — new fixture for struct-returning match (repro from issue #190).

## Stages
- **S0**: Create failing fixture for struct-returning match.
- **S1**: Fix `emit_match` to heap-allocate struct literals in match arms.
- **S2**: Verify fixture passes + run full gates.
- **S3**: BUGS.md entry, commit, push.

## Files
- `src/backend/llvm/emit_expr.rs` — `emit_match` (the match arm emission).
- `tests/tier1/struct_match_return.bv` — new fixture.
- `BUGS.md` — root-cause entry.
