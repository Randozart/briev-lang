# Stability batch: array aggregate base, derived defn, uninitialized float width, -0 parse

Created 2026-12-23T16:54:47+01:00 (Europe/Amsterdam). Baseline `7b2afa123`
(clean `main`). Four concrete local defects from the open-bug triage and the
Float32-default follow-up, delegated in parallel where files do not overlap.

## Purpose

1. **Local fixed-size array element store emits invalid IR.** Repro:
   ```briev
   defn mk() -> Int[4] { let a: Int[4]; a[0] = 7; term a; };
   node main [beginprogram][true] { Print#(mk()[0] as String); endprogram 0; };
   ```
   `brievc build` emits a GEP using a loaded `[4 x i64]` aggregate as its
   pointer base.
2. **Interpreter ignores `:=` derived defn bodies.** Repro:
   ```briev
   defn ref(x: Int) -> Int { term x + 1; };
   defn f(x: Int) -> Int := ref;
   test derived_body { expect f(2) == 3; };
   ```
   Native resolves `f` to `ref`; the reference interpreter runs the empty
   authored body.
3. **Interpreter loses declared width for bare uninitialized float locals.**
   `let d: Double; d = 1.1;` then multiplying by `1.1 * 1e10` yields the
   binary32 product in the interpreter while native yields binary64. The
   binding must carry its declared float width without making reads of the
   uninitialized value silently succeed.
4. **`arg_float` loses negative zero.** `str_to_float` / `str_to_float64`
   apply `0.0 - r` for a negative sign, mapping parsed `-0` to `+0`. Preserve
   the sign in both the main and portable cast lanes and pin `arg_float("--x")`
   on `-0`.

## Approach

- Workstream 1 (backend): trace the local array identifier read and index
  base handling around `index_base_address` / `emit_index_with_obj` and
  `emit_assign_statement`; fix the general aggregate-address derivation, not
  the repro shape. Cover read and write, HIR and AST, O0/O3.
- Workstream 2 (interpreter): resolve `TopLevel::Definition` derivation
  references (and derived chains) when registering `FunctionDef`; keep txn
  and missing-target behavior explicit. Add a width-bearing placeholder for
  bare float locals that carries declared width but still rejects a read as
  uninitialized until assignment.
- Workstream 3 (stdlib): replace sign application in `str_to_float`,
  `str_to_float64` (and portable copies) with negating the parsed value so
  `-0.0` retains its sign, including exponent cases. Add regression tests.

## AFFECTED CONTRACTS AND DOCS

- `BUGS.md` — mark the four entries fixed and record evidence.
- `spec/SPEC.md` / relevant architecture docs only if generated behaviour or
  documented semantics change.
- New focused tests/fixtures; no broad gate weakening.

## Verification

- Targeted tests for each workstream first (interpreter, native O0/O3, AST and
  HIR where relevant).
- `bash scripts/gate.sh quick`.
- Complementary conformance command:
  `cargo nextest run -p briev-compiler --lib -E 'test(~conformance_sweep)' --no-tests fail`.
- `bash scripts/gate.sh full` before pushing; reconcile `main` with
  `origin/main`.

## Results (2026-12-23)

All four defects are fixed, plus a derived-member variant found while
reviewing the frontend rewrite.

- **Workstream 1 — fixed-array aggregate base.** `df30dfe88`
  (`Fix fixed-array aggregate indexing and boundaries`) adds the shared
  aggregate-storage helpers in `src/backend/llvm/emit_expr.rs` and the
  regression `tests/local_array_aggregate_ir.rs`. Native AST and HIR O0/O3
  output matches the expected `7, 1113, 6, 8, 8, 55, 799, 733, 744, 32`.
- **Workstream 2 — derived `:=` defn bodies.** `c47b5225b` fixed the
  interpreter registration path and uninitialized-float placeholders. The
  follow-up uncommitted frontend pass in this batch
  (`analysis::desugar::rewrite_derived_defn_bodies` through
  `expand_resolved_program`, plus the shared `derived_defn_call_body` helper)
  fixes native AST/HIR execution for reference-only derived defns and covers
  obj/type members, cells, impls, traits, exported and cfg/sync/fuzzed items.
  A derived obj method previously reached LLVM as an empty returning body and
  panicked on a `void -> i64` bitcast; the derived parity test now exercises a
  derived method in both engines.
- **Workstream 3 — uninitialized float width.** `c47b5225b` adds
  `Value::UninitializedFloat(width)` and declared-width first assignment;
  `tests/unit_test_blocks.rs` pins the interpreter and native parity.
- **Workstream 4 — negative-zero String-to-float parse.** `2d3f3a841`
  replaces `0.0 - r` sign application with unary negation in both stdlib cast
  lanes; `ef430cc1d` refreshes the Float64 precision IR skeleton.

### Final verification

- `cargo test -p briev-compiler --test derived_defn_parity`: 3 passed
  (native AST/HIR O0/O3, interpreter test-block execution, missing-target
  diagnostic).
- `cargo test -p briev-compiler --test unit_test_blocks`: 11 passed.
- `cargo test -p briev-compiler --lib loaded_derived_defns_resolve_in_top_level_and_member_scopes`:
  1 passed.
- `bash scripts/gate.sh quick`: pass, 4893/4893 tests
  (`target/gate-results/20261223T173827Z-30566a9bc50a/manifest.json`).
- `cargo nextest run -p briev-compiler --lib -E 'test(~conformance_sweep)' --no-tests fail`:
  1 passed.
- `bash scripts/gate.sh full`: 5633 passed, 24 skipped.
- `cargo fmt --check`: clean.
- `praetor validate --warn --target src/analysis` and
  `src/interpreter`: existing warning debt remains; the new helpers
  (`derived_defn_call_body`, `derived_call_target`, `top_level_callable_names`,
  `rewrite_derived_*`, `derived_body_for`, `from_loaded_defn`) are not flagged.
