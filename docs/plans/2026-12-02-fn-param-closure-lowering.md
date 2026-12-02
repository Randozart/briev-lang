# First-Class Function-Typed Parameters via Closure Lowering (issue #202 re-disposition)

## Summary

A defn name passed as an argument to a function-typed parameter
(`apply1(inc, 5)`) is lowered to the closure env-block representation,
making named defns first-class function values alongside lambdas.

## Background

Briev already supports closures as first-class values:

- `Expr::Lambda(params, body)` lowers to a heap env block
  `[fn_ptr, cap1..capN]` whose address is a first-class i64 handle
  (`emit_lambda_value`, emit_expr.rs). The closure body is emitted as a
  `briev_closure_N` function (`define i64 @briev_closure_N(ptr %env, i64
  %p0..)`).
- A function-typed PARAM (`f: T -> U`) is received at defn entry
  ptrtoint'd to i64 and called through `emit_closure_indirect_call`
  (emit_expr.rs): load the env address, load the fn_ptr from slot 0,
  indirect-call it with the env as the hidden first parameter.

The missing piece: a DEFN NAME (`inc`) passed at a fn-typed parameter is a
storageless value — the call site materialised a zero and the call
segfaulted.

## The ABI gap (discovered during GRIND)

Pointing env slot 0 directly at the defn's symbol DOES NOT WORK: the closure
ABI is fully boxed i64 (`define i64 @briev_closure_N(ptr %env, i64 %p..)`)
while a defn's ABI is native widths (+ hidden `%state` for stateful defns).
The indirect call would read the env pointer as the defn's first argument and
garbage would come back (verified: `r=94329715998737` vs `r=6` expected).

## The fix that landed

`emit_defn_as_closure_value` (emit_expr.rs) allocates the env block and queues
a `PendingDefnBridge { symbol, defn, param_tys, ret_ty }`
(context.rs). `emit_one_defn_bridge` (mod.rs, module end, alongside
`emit_pending_closures`) emits the BRIDGE:

```llvm
define i64 @briev_fnbridge_N(ptr %env, i64 %p0, ...) {
    ; unbox each boxed-i64 arg to the defn's native width
    %c = trunc i64 %p0 to i32        ; (or bitcast i64->double / inttoptr)
    %r = call i32 @defn(i32 %c, ...)  ; native ABI
    %b = zext i32 %r to i64           ; box the result back to i64
    ret i64 %b
}
```

env slot 0 holds the BRIDGE symbol, not the defn. The callee's
`emit_closure_indirect_call` then works unchanged, because the bridge speaks
the closure ABI exactly.

### Scope

- **Stateless, non-sret defns only.** A stateful defn's hidden `%state`
  prefix has no channel in the closure ABI (lambdas share the limit — a
  closure body cannot call a stateful defn either). A warning names the
  defn when a stateful/sret defn is passed as a value.
- **Interpreter divergence:** the reference treats defn names as NOT values
  (`Expr::Identifier` → bindings lookup → UndefinedVariable), so
  defn-as-value is backend-only until the interpreter gains an Fn value.
  Recorded in BUGS.md (2026-12-02 entry).

## Invariants (each pinned by a named test)

1. **`fn_param_defn_call`**: `apply1(inc, 5)` compiles to valid IR and prints
   `r=6`; a lambda argument in the same program (`apply1(x -> x + 1, 5)`)
   prints `r2=6` — the existing lambda path is unchanged (additive only).
   Pinned by tier1 fixture `tests/tier1/fn_param_defn_call.bv` + golden
   `r=6 r2=6`.
2. **`fn_param_shapes`**: multi-arg + Bool-return defns (the zext/trunc
   bridge lanes) run end-to-end through a user higher-order defn. Pinned by
   `tests/tier1/fn_param_shapes.bv` + golden `eq=true ne=false s=6`. The
   stdlib `iter_map(list, f)` shape is NOT pinned — `@iter_map` is emitted
   as a call with no definition (pre-existing generic-defn emission defect,
   reproduces with a LAMBDA argument; BUGS.md 2026-12-02
   iter_map-undefined-call).
3. **`fn_param_diagnostic_removed`**: the typechecker no longer rejects a
   defn name at a fn-typed param (the wave-1 stopgap diagnostic is
   reverted). Pinned by `typechecker::member_free_call_tests::fn_typed_argument_is_accepted`.
4. **`examples_active`**: `examples/fn-ptr-demo.bv` and
   `examples/sig_as_type.bv` are active again and pass the conformance sweep.
   Pinned by `conformance_sweep_every_active_source_parses_and_checks`.
5. **`no_regression`**: `gate.sh quick` + conformance_sweep + tier1 corpus +
   `cross_target_ir.sh` (aarch64/wasm32, 0 failures) +
   `ll_determinism_check.sh --quick` (ALL DETERMINISTIC) + the width-literal
   ratchet (budgets raised in `config/width-literals.toml` for the
   bridge/trunc sites, which are the boxed-word ABI by design).

## Stages (as landed)

- **S1**: `emit_defn_as_closure_value` (emit_expr.rs) — env block + bridge
  queueing + stateful/sret warning.
- **S2**: call-site wiring in `emit_user_call_args`' arg-emission closure:
  `Expr::Identifier` at a `Type::Function(_, _)` param, no local shadow,
  known defn → the bridge handle.
- **S3**: revert the #202 typechecker rejection; replace its unit test with
  `fn_typed_argument_is_accepted`.
- **S4**: restore `examples/fn-ptr-demo.bv` and `examples/sig_as_type.bv`.
- **S5**: tier1 fixtures + typechecker test + full gate run.

## Undo

Revert S1–S5; re-apply the #202 diagnostic; re-disable the examples.
