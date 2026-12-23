# Local fixed-array aggregate address derivation

Created 2026-12-23T16:55:58+01:00 (Europe/Amsterdam). Baseline `7b2afa123`.

## Purpose and scope

Fix the open 2026-11-30 defect in `BUGS.md`: a local fixed-size array element
store/read can load the whole `[N x T]` aggregate and then use that loaded value
as a GEP pointer base. The fix is general in the LLVM backend for local array
aggregates (read and write, AST and HIR, O0/O3), not a repro-specific arm.

## Approach

1. Reproduce at baseline and inspect both AST and HIR emission plus emitted IR.
2. Trace how local aggregate bindings are represented (address vs loaded value)
   and unify pointer-base selection for every fixed-array indexing path.
3. Preserve scalar/vector, global/state, multi-dimensional, and ABI behavior;
   avoid changing unrelated array call-return semantics.
4. Add a regression test covering local fixed-array read and store under AST and
   HIR, then update the `BUGS.md` entry with evidence.

## Alternatives / tradeoffs

- Returning an address from every aggregate identifier read would change many
  value-consumption paths (returns, calls, copies) and risk representation
  drift. Prefer a local derivation at indexing sites from the binding storage
  when the register is a by-value aggregate.
- Changing all array loads to pointers would also alter aggregate-ABI behavior;
  the bug is specifically GEP-base selection after an identifier read.

## Contracts and docs

No source-language contract change is intended. Keep backend contract comments
current; `BUGS.md` is updated with the fixed status and regression evidence.

## Verification

- Focused regression at native O0/O3 and AST/HIR where supported.
- `bash scripts/gate.sh quick`.
- `cargo nextest run -p briev-compiler --lib -E 'test(~conformance_sweep)' --no-tests fail`.
- Relevant IR validation and `praetor validate --warn --target src/backend/llvm`.

## Result (2026-12-23T18:00:15+01:00)

Baseline reproduction with the supplied `mk()[0]` program failed IR verification:
`%t17 = call [4 x i64] @mk()` was followed by `getelementptr [4 x i64], ptr %t17`.
A bound local result also lost writes because indexing re-materialized the value,
and an array place crossing a by-value parameter/return/field store emitted `ptr`
where `[N x T]` was required.

Implemented emitted-representation dispatch for fixed arrays:

- `fixed_array_value` loads an aggregate image from an array place (or passes a
  value through).
- `materialize_fixed_array_storage` gives mutable local bindings owned storage,
  copying by value and deferring alloca placement inside loop bodies.
- `index_base_address` reuses known binding storage or materializes a transient
  value before every GEP; read, write, and address-of paths use it.
- `store_fixed_array_value` covers struct-field literal/assignment and struct
  array element stores; user-call arguments and return edges load array places
  into the aggregate ABI.

Verification:

- `cargo test -p briev-compiler --test local_array_aggregate_ir` — 1 passed;
  covers AST/HIR and `clang -O0`/`-O3` with expected stdout.
- `cargo nextest run -p briev-compiler --lib -E 'test(~conformance_sweep)' --no-tests fail` — 1 passed.
- `bash scripts/gate.sh quick` — compiler lib tests and every focused test pass
  except `ir_skeleton_sweep`, which rejected the release binary as stale because
  a concurrent workstream updated `src/errors.rs` while the release build was
  running (`target/gate-results/20261223T164613Z-c10b95f94e53`). No test failures
  were reported outside that freshness refusal.
- `praetor validate --warn --target src/backend/llvm` — baseline directory has
  560 pre-existing warnings; the added helpers introduce none. `index_base_address`
  was split further so it stays under the complexity threshold.
