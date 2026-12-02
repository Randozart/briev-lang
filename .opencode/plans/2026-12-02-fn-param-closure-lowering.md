# First-Class Function-Typed Parameters via Closure Lowering (issue #202 re-disposition)

## Context

Issue #202's original disposition was a compile-time diagnostic: the backend
cannot lower a function-typed parameter, so passing a function value as an
argument was rejected. The owner re-evaluated after discovering that Briev
ALREADY has a full closure machinery:

- `Expr::Lambda(params, body)` lowers to a heap env block `[fn_ptr, cap1..capN]`
  whose address is a first-class i64 handle (`emit_lambda_value`,
  emit_expr.rs:8897); the closure body is queued as a `briev_closure_N` function.
- A function-typed PARAM (`f: T -> U`) is received at defn entry ptrtoint'd to
  i64, and calls to it go through `emit_closure_indirect_call`
  (emit_expr.rs:9825-9846), which loads the env address, loads the fn_ptr from
  slot 0, and indirect-calls it with the env as the hidden first parameter.
- The call-boundary marshaling already inttoptrs an i64 fn-value handle into a
  `ptr` param (finish_user_call, emit_expr.rs ~10505).

The ONLY missing piece: when a DEFN NAME (`inc`) is passed as an argument to a
function-typed parameter, the backend treats it as a storageless value, emits a
zero, and the call segfaults.

## Approach

Lower a defn name at a fn-typed parameter slot into the SAME env-block
representation a lambda produces, but with the defn's own symbol in slot 0 and
no captures. The callee path (env load → fn_ptr load → indirect call) then
works unchanged, because a zero-capture closure's env layout is exactly
`[fn_ptr]` and the indirect-call machinery does not special-case capture count.

## Invariants (each pinned by a named test)

1. **`fn_param_defn_call`**: `apply1(inc, 5)` compiles to valid IR and prints
   `r=6` (defn name at a fn-typed param lowers to an env block pointing at the
   defn; the indirect call runs). Pinned by tier1 fixture
   `tests/tier1/fn_param_defn_call.bv` + golden `r=6`.
2. **`fn_param_closure_call`**: `apply1((x) -> x + 1, 5)` still works (the
   existing lambda path is unchanged — additive only). Pinned by the same
   fixture's second call (prints `r2=6`).
3. **`fn_param_shapes`**: a defn passed to a user higher-order defn beyond
   the 1-arg Int→Int shape: multi-arg + Bool-return defns (the closure-ABI
   zext/trunc path) run end-to-end. Pinned by `tests/tier1/fn_param_shapes.bv`
   + golden `eq=true ne=false s=6`. NOTE: the stdlib `iter_map(list, f)`
   shape is NOT pinned — `@iter_map` is emitted as a call with no definition
   (pre-existing generic-defn emission defect, reproduces with a LAMBDA
   argument; BUGS.md 2026-12-02 iter_map-undefined-call).
4. **`fn_param_diagnostic_removed`**: the typechecker no longer rejects a
   function-typed argument at a fn-typed param (the #202 rejection is reverted);
   the call is admitted and lowered. Pinned by the typechecker unit test
   `fn_typed_argument_is_accepted` (replacing `fn_typed_argument_is_rejected`).
5. **`examples_active`**: `examples/fn-ptr-demo.bv` and
   `examples/sig_as_type.bv` are re-enabled (original code restored) and pass
   the conformance sweep. Pinned by
   `conformance_sweep_every_active_source_parses_and_checks`.
6. **`no_regression`**: `gate.sh quick` + `conformance_sweep` + tier1 corpus
   all green; `ll_determinism_check.sh --quick` ALL DETERMINISTIC.

## Stages

- **S1**: `emit_defn_as_closure_value` helper in `src/backend/llvm/emit_expr.rs`
  (env block `[fn_ptr]`, malloc + ptrtoint @defn + store; returns i64 handle).
- **S2**: wire in `finish_user_call`'s defn-param loop: when the declared param
  type is `Type::Function(_, _)` and the source argument is an
  `Expr::Identifier`, emit the defn-closure value instead of the identifier's
  (storageless) register.
- **S3**: revert the #202 typechecker rejection in `src/typechecker/mod.rs`;
  replace its unit test with `fn_typed_argument_is_accepted`.
- **S4**: restore `examples/fn-ptr-demo.bv` and `examples/sig_as_type.bv` to
  their original active form.
- **S5**: tier1 fixtures (`fn_param_defn_call.bv`, `fn_param_stdlib.bv`) +
  goldens; typechecker test; gates (quick, conformance_sweep, tier1 corpus,
  determinism).

## Risks / open questions

- The defn-closure env block has zero captures; verify
  `emit_closure_indirect_call` handles a 1-word env (it reads slot 0 only for
  the fn_ptr — should be fine, but the fixture must prove it).
- A defn with a hidden `%state` prefix: the indirect call must pass the right
  ABI — verify with the stdlib fixture (S5) before declaring done.
- w196-205 wave branch: this work continues on `issues-196-205`; the #202
  diagnostic added there is reverted here, and the examples disabled there are
  re-enabled.

## Undo

Revert S1-S5; re-apply the #202 diagnostic; re-disable the examples.
