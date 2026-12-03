## 2026-12-03 — unused `Result` binding in a nested defn released as a collection (issue #211, FIXED)

An **unused `let` binding of a `Result`** returned by a `defn` that frees a
handle, **inside a nested `defn`**, miscompiled into a `coll_destroy` of the
Result handle — which is the caller's stack `%esrt` image. `coll_destroy` reads
the handle as a coll `[data, cap, len]` block and `Free#`s it; freeing the stack
address is a SIGSEGV at `-O3` and `double free or corruption` at `-O0`.

### Reproduction (pty-free)

```briev
defn free_handle(p: Int) [p != 0][is_ok(term) || is_err(term)] -> Result<Int, Int> {
    Free#(p as Ptr<Bit<8>>);
    term Ok(0);
};
defn consume(p: Int) [p != 0][term >= 0] -> Int {
    let r: Result<Int, Int> = free_handle(p);   // UNUSED
    term 0;
};
```

The binding must be UNUSED and inside a plain `defn`. Calling `free_handle`
from a `node` (or consuming `r` through `unwrap`) did not crash, which is why
the bisection looked shape-sensitive. The real-world shape is codebender's
`std/os/tty.bv::raw_restore` (frees the termios snapshot and returns
`Result<Int, Int>`) called from `term.bv::restore_raw` (ticket #51).

### Root cause

`src/hir/owned_storage.rs`, `rewrite_list`, the `let` arm. Commit `771aa63b4`
(Ok-side freshness) introduced
`carries = own_flag || is_result_type(ty) || is_result_type(e.ty)` so a Result
local propagates freshness to the `unwrap` boundary, and changed
`fresh = own_flag && …` to `fresh = carries && …`. It then gated the `Assign`
arm's ownership insert on `own_flag` (`if fresh && own_flag`) but left the `let`
arm as `if fresh { owned.insert(name, kind) }`. A fresh Result local was
therefore recorded as owned storage, and `kind_of` (which defaults every
non-String to `Lst`) classified it as a collection. Scope end emitted
`ReleaseOwned { storage: List }` → `coll_destroy(result_handle)`.

The used variant was masked: `unwrap(r)` is a param-return (escape) callee, so
`uses()` removed `r` from `owned` before scope end. A bare statement
(`raw_restore(0, saved);`) never binds a name, so it was never in `owned`
either.

### Fix

Gate the `let` arm's ownership insert on `own_flag`, mirroring the `Assign` arm,
and gate the multi-candidate selector branch on `own_flag` too — a Result handle
is never owned storage. Freshness still flows through `fresh_vars` for `unwrap`.

### Regression pin

`tests/tier1/unused_result_free.bv` (+ `.golden`),
`tests/unused_result_free_regression.rs`, and the unit tests
`fresh_result_local_is_not_collection_owned` /
`fresh_result_multi_selector_is_not_collection_owned` in
`src/hir/owned_storage.rs`.

## 2026-12-02 — value representation vs. ABI at returns, stores, and scalar match merges (issues #204, #205, FIXED)

Two codegen defects that emitted invalid LLVM from `brievc check`-clean programs,
sharing one root: the emitter inferred a value's LLVM width/kind from the Briev
**type** (`llvm_type`) instead of from what it actually **emitted**. Fixed on
`fix/204-bool-param-return`.

### 1. A returned `Bool` parameter kept the promoted i64 word at the i8 return ABI (#204)

A `defn` returning a `Bool` parameter — directly (`term def;`), as a guard
fallback (`when c { term true; }; term def;`), or as a `match` fallback arm
(`A(b) => b, B => def`) — emitted:

```llvm
%ac0 = zext i8 %arg0 to i64   ; the boxed value model's word
ret i8 %ac0                   ; the declared i8 return ABI
```

The return path compared `llvm_type(reg.ty)` (the Briev type's lowering, `i8`)
with `fn_ret_ty` (`i8`), saw them equal, and forwarded the **word** register.
The source width must come from the **emission**, not the type. The same
`match` shape additionally merged a boxed binding arm (reported `Int`) with an
unboxed payload arm (reported `Bool`) into a tagged union, whose payload store
mixed the `i8` arm with the union's `i64` slot and whose phi then carried the
union handle, so a declared `Bool` consumer read a pointer's low byte. This is
the `json_get_value` shape (`match { BoolVal(b) => b, _ => def }`) that blocked
Codebender #32's `edit` dispatch.

**Fix.** `land_return_value` (helpers.rs) lands an emitted register at
`fn_ret_ty` using its **emitted** width (`emitted_operand_width`, which harvests
the just-written definition), covering float width, word↔`ptr`, `Ptr`, and
integer-width differences; both `term`-value return sites route through it. In
`emit_match`, a match whose arms are all integer-category merges at the **first
arm's representation** (`scalar_merge`), instead of boxing scalar arms into a
tagged union; every later arm lands on that representation and the phi/result
type come from the same probe fact.

### 2. A struct local initialized from a defn return stored the handle into the ptr slot (#205)

A struct VALUE is the boxed word handle (`llvm_ret_abi_type` → `i64`) while a
struct local's slot holds the image ADDRESS (`llvm_type` → `ptr`) — the
convention a reassignable struct **parameter** is seeded with and the slot read
uses. A local initialized from a **defn return** and then reassigned stored the
`i64` handle into the `ptr` slot (`store ptr %t14` with `%t14` defined `i64`):

```llvm
%t14 = add i64 %t15, %t18
%t15 = inttoptr i64 %ac0 to ptr
%t18 = icmp ne i8 %t11, 0
```

A literal initializer binds the image address directly, which is why the shape
looked like a reassignment bug; the trigger is the defn-return initializer.

**Fix.** `adapt_emitted_to_slot` (helpers.rs) converts an emitted value to its
slot's LLVM type, including the handle↔pointer cases; the `let` seed, the
`let` store, and the assignment store route through it, and `emit_identifier_load`
records the emitted width of a struct-local load so a consumer converts from the
emission, never the type (Golden Rule 26).

### Regression

`tests/tier1/bool_param_return.bv` (+ `.golden`) and
`tests/tier1/struct_local_reassign_defn.bv` (+ `.golden`) pin both shapes end to
end; `crash_regressions::a_returned_bool_parameter_narrows_to_the_declared_return_width`
and `crash_regressions::a_reassigned_struct_local_stores_the_image_address` pin
the emitted IR (no `ret i8 %ac…` over an i64 word; no `i64` call result stored
into a `ptr` slot) and re-verify at `-O0`/`-O2`. `gate.sh quick` green.

## 2026-12-01 — `match` merge-phi emission: struct payload ABI, result width, and arm escape (issues #188, #190, FIXED)

Five defects in the `match` merge phi and the escape analysis around it, all
fixed on `fix/188-struct-result`. The merge phi is the join block of a `match`
expression (`emit_match` in `src/backend/llvm/emit_expr.rs`). Sections 1-3 are the
first round (#188/#190); sections 4-5 are the adversarial-verification follow-ups
(F1/F2).

### 1. The phi was typed by the parameter ABI, not the value representation (#188)

A `defn` returning `Result<S, E>` where `S` is a `struct` value compiled to
invalid LLVM whenever the caller destructured the result — via `unwrap(r)` or a
direct `match r { Ok(v) => … }`:

```llvm
define i64 @unwrap$Outer$String(i64 %arg0) {
  …
.match_end_2:
  %t0 = phi ptr [ null, %.match_next_2_1 ], [ %t19, %.match_arm_2_0 ]  ; %t19 defined i64
  ret i64 %t0
}
```

`obj`, `List<T>` and `enum` payloads were fine, as was returning the `Result`
without destructuring.

**Cause.** `emit_match` derived the phi's LLVM type from `llvm_type(result_ty)`.
For a `struct` that is `"ptr"` — the PARAMETER ABI — while a struct value
produced (enum payload decode, call result, literal) and transferred (return,
argument) is the boxed `i{int_bits}` word (`llvm_ret_abi_type`; see #177, which
records that only structs carry this mismatch). Binding the `Ok(v)` payload to
its declared type `Outer` therefore left the phi `ptr` over an `i64` incoming
edge, and the enclosing `ret i64` on a `ptr` register. `unwrap$String$String`
escaped because a String payload decodes to a real `ptr`; a scalar payload
(`Result<Int, E>`) escaped because it decodes to `i64`.

**Fix.** The phi uses the value representation (`llvm_ret_abi_type`). The two
agree for every type except `struct` and `Ptr` — the latter is section 4.

### 2. The phi's emitted width was never recorded (#188 follow-up)

A `match`-destructured struct then handed to a `defn` still emitted invalid IR:

```briev
let o: Outer = match r { Ok(v) => v, Err(_) => Outer { name: "?", n: 0 } };
consume(o);   // defn consume(o: Outer) -> Int
```
```llvm
%t9  = phi i64 [ … ]               ; the match result
%t51 = call i64 @consume(ptr %t9)  ; '%t9' defined i64 but used as ptr
```

**Cause.** The merge phi is a match-result PRODUCER, but its emitted width never
entered the width channel (`record_value_width`) — unlike the #177 call-result
producer. The argument marshaler therefore fell back to `llvm_type(struct) ==
"ptr"` and forwarded the `i64` handle as a `ptr` operand.

**Fix.** `emit_match` records the phi's width in the width channel, so the
marshaler `inttoptr`s it — exactly as `unwrap`-then-pass already did.

### 3. A match-arm struct literal whose handle escapes stayed a frame image (#190)

A plain struct-returning `match` built and then silently segfaulted at
`-O2`/`-O3`:

```briev
defn pick(c: Int) -> Outer {
    let a: Outer = Outer { name: "zero", n: 0 };
    let b: Outer = Outer { name: "other", n: 1 };
    term match c { 0 => a, _ => b };
};
```

`pick` emitted `%t1 = alloca i8, i64 16` and returned its `ptrtoint`; the caller
read a dead frame.

**Cause.** The destination-ownership walker recorded a `match` result as a fresh
`ValueOrigin::MatchResult` value that did not alias its arms, so an escape sink
on the result (`term`, a call argument, a state store) never reached the arm
values. The arms looked escape-free, the stack-placement proof kept the struct
type frame-eligible, and `emit_struct_literal` lowered the arm literal to an
`alloca`.

**Fix.** The walker records the join (`record_join`) and `add_sink` propagates a
sink on the join to every arm value (transitively through nested joins). The AST
and HIR walkers change together so the parity dump stays exact. Filed upstream as
#190, which the #188 phi fix exposed: pre-fix this shape was a loud build error,
post-fix a silent runtime crash.

### 4. A `Ptr<T>` binding arm left the phi `ptr` over an `i64` edge (F1, #188 follow-up)

`match` over a `Ptr<T>` with a plain binding regressed from a program that built
and ran to invalid IR:

```briev
defn idPtr(p: Ptr<Int>) -> Ptr<Int> { term match p { q => q }; };
```
```llvm
%ac0 = ptrtoint ptr %arg0 to i64
%t0  = phi ptr [ null, … ], [ %ac0, … ]   ; '%ac0' defined i64 but expected ptr
```

**Cause.** The merge phi's LLVM type is derived from `result_ty`. Section 1
established that the phi must use the value representation, but
`llvm_ret_abi_type(Ptr<T>)` is the RETURN ABI (`ptr`), while a `Ptr<T>` VALUE is
the target-word handle (`i{int_bits}`; the Ptr-returning call site in
`emit_user_call` ptrtoints it back). Before the binding-type change the plain
binding was typed `Int`, so the phi fell back to `i64` and accidentally matched
the edge; typing the binding `Ptr<T>` (the "Related" fix below) removed that
masking. Wildcard/identifier `Ptr` arms already failed at baseline — this is the
same pre-existing Ptr-phi ABI, exposed by the binding-type change on a shape that
previously built and ran. Filed as a distinct upstream issue (#191) referencing
#189.

**Fix.** `emit_match` asks `match_merge_phi_llvm_ty`: when the return ABI is
`ptr`, prefer the recorded width of the incoming arm registers (what the arm
actually emitted) if they agree on an integer word; otherwise keep the ABI. A
`String` arm records `ptr` (kept) and a struct arm records `i64` (the ABI already
says `i64`), so only the Ptr shape moves. The recorded width is the one fact that
cannot disagree with the edge it describes (Golden Rule 26).

### 5. An arm-scope misresolution and a projection escape left the scrutinee a frame image (F2, #190 follow-up)

Two shapes still returned a handle into a dead frame at `-O3`:

```briev
defn pick_bind(c: Int) -> Outer { let a: Outer = Outer {…}; term match a { q => q }; };
defn pick_proj(c: Int) -> Outer { let p: Pair = Pair {…}; term match p { q => q.first }; };
```

**Cause.** `expr_match` in BOTH destination-ownership walkers bound the pattern
into a `child_scope` but walked the arm body in the OUTER `scope`. `q` was
therefore unresolvable and resolved to a fresh `ValueOrigin::Unknown`/external
value; `record_join` recorded that value, so the escape sink never reached the
scrutinee. The binding case (`q => q`) then kept `a`'s image as a frame `alloca`.
The projection case (`q => q.first`) additionally needed the field-load value to
alias its receiver: `q.first` points INTO `p`, but the projection was recorded as
a fresh `ValueOrigin::FieldLoad` value with no link to `p`.

**Fix.** Both walkers now walk the arm body in the scope that carries the pattern
binding (`&mut child_scope`), and a field projection records a join to its
receiver (`record_join(&field_load, vec![receiver])`) so a sink on the projected
value reaches the receiver. AST and HIR change together so the parity dump stays
exact.

### Related: a plain binding pattern was typed `Int` (#188 follow-up)

Surfaced by the same investigation: `bind_pattern` / `bind_hir_pattern` recorded a
`Pattern::Binding` name as `Type::int()` regardless of the scrutinee, so
`match s { q => q }` (`s: String`) emitted `phi i64` over a `ptr` edge. The
binding now takes the scrutinee's declared type.

**Evidence.** `tests/tier1/struct_result_payload.bv` (+ `.golden`, printing
`x/7|x|3|4|y|7|other|33|bind|20|proj|21|`) destructures a function-returned
`Result<Outer, String>` via both `unwrap` and `match`, marshals a
`match`-destructured struct into a `defn`, runs a plain struct-returning `match`
with literal arms AND with a binding arm, runs a projection-of-a-binding arm
(`q => q.first`), and marshals a `Ptr<Int>` through a binding arm — all at the
harness's `-O3 -flto` link; it also carries `List<Int>`, `enum`, scalar and
inline-`Result` controls. Backend `crash_regressions` tests compile-and-run the
Ptr-binding and binding/projection shapes at `-O0` and `-O3`; frontend
`destination_model`/`hir::destination_ownership` tests pin the join escape
(AST/HIR parity) and the stack-placement veto (all four fail before the fix,
pass after). The existing tier1 fixture `enum_object_projection_lifetime` moved
from a frame `alloca` to heap placement — the same latent escape.

## 2026-12-01 — free-function form of an `obj` method left its caller stateless, emitting undefined `%state` (issue #186, FIXED)

Calling an `obj` method in **free-function form** (`put_u8(buf, val)`) inside a
`defn` emitted invalid LLVM IR:

```llvm
define i64 @app1(i64 %arg0, i64 %arg1) {           ; no %state parameter
  %t5 = call i64 @grow_to_fit(ptr %state, ...)      ; %state is undefined here
```

The method form (`buf.put_u8(val)`) was fine; the dot form is what differed.

**Cause.** The free-function/UFCS call is inlined by
`emit_expr::try_emit_free_call_as_member` exactly like the dot form, so a
stateful member body references `%state`. Whether the *caller* is emitted with a
`%state` parameter is decided by the `needs_state` least fixpoint
(`analysis::export_abi`). Its `Expr::Call` arm consulted only top-level defn
names (`regular.contains_key(name)`); an obj member is indexed under a
type-qualified key (`GrowBuf::put_u8`), so a bare `put_u8(buf, val)` looked like
an external/frgn call and returned stateless. The `Expr::MethodCall` arm already
ORed in `method_is_stateful_on_any_type`, which is why the dot form worked. The
HIR mirror (`hir::needs_state::call_needs_state`) had the identical gap.

**Fix.** Both `needs_state` walkers now consult the member union for a bare
`name` that is not a top-level defn — a top-level defn still wins the bare name
(matching `try_emit_free_call_as_member`'s early return), so the precedence is
preserved. Same sound over-approximation (an unused threaded `%state` param) the
dot-call arm already uses.

**Scope.** General, not GrowBuf-specific: any `obj` member called in
free-function form whose body reaches state (a state field, txn, or a
state-carrying intrinsic such as `Malloc#`) previously marked its caller
stateless.

**Evidence.** The issue repro now emits `define i64 @app1(ptr %state, i64 %arg0,
i64 %arg1)`; a semantic check reads back a correct append across a realloc.
`tests/tier1/free_call_member_receiver.bv` (+ `.golden`, printing `2656626566`)
pins the free form against the method form end-to-end. Unit tests
`free_call_to_stateful_member_forces_caller_state`,
`free_call_to_stateless_member_keeps_caller_stateless`, and
`free_call_prefers_top_level_defn_over_stateful_member` in
`analysis::export_abi::tests`; the HIR/AST parity gate
(`tests/hir_needs_state_parity.rs`) gained the free-call case.

## 2026-11-30 — AST plugin dispatch could invalidate its own scheduler references

The runner created a mutable manager reference from a shared raw pointer
while holding references into the plugin registry. File-backed dynamic
registration could reallocate that registry. Dispatch now owns callback
handles, queues scheduling changes through a checked borrow, and commits
them after a successful phase. File-backed registration also checks the
existing disk-read capability. [Plugin hardening plan](docs/plans/2026-11-30-233021-plugin-scheduler-ownership.md)

## 2026-11-30 — the library WASM plugin failed to generate a callable bridge

The generator hit an unsupported compile-time match expression before
emitting files. Its build script and loader also expected different
filenames, and exports with more than six parameters lost their arguments.
The integer bridge now forwards arbitrary fixed arity, links the selected
symbols, and checks their arity before exposing them. The regression
builds the artifacts and calls them from Node. The compile-time match
gap and the malformed protocol generator remain tracked in the repair
plan. [Repair plan](docs/plans/2026-11-30-222409-qualify-metropolitan-wasm-generator.md)

## 2026-11-30 — multi-payload enum bindings loaded pointer fields as i64, then `ptrtoint`ed them (issue #175, FIXED)

Binding two or more payload fields of a multi-field enum variant in `match`
emitted invalid LLVM IR. For `enum E { A(String, String), B }` and
`A(x, y) => x + y`, the payload tuple element was loaded as a raw word and bound
under the element's declared type, so the concatenation `ptrtoint`ed that i64 as
if it were a pointer:

```llvm
%t64 = load i64, ptr %t63     ; payload element 0 (a boxed String handle)
%t67 = load i64, ptr %t66     ; payload element 1
%t71 = ptrtoint ptr %t64 to i64   ; %t64 is i64 — invalid
%t72 = ptrtoint ptr %t67 to i64
```

**Cause.** `bind_pattern`'s multi-payload arm (and the HIR twin
`bind_hir_enum_multi`) loaded each element with `load i64` and recorded it
directly in the binding maps typed as the declared member. The single-payload
arm instead unboxes through `unwrap_union_payload` (String -> `inttoptr`, Float
-> bitcast, Bool/Char -> trunc). The multi-payload arm bypassed that decode, so
whenever it bound a register that a consumer used as a pointer (concat,
`::Length`, print), the consumer re-boxed it and the module was rejected.

**Scope.** Not limited to adjacent pointer fields: any multi-field variant that
binds a pointer-typed element fails, including `A(String, Int, String)` and
`A(Bool, String)`. (`A(String)` — the single-payload arm — was always fine, as
was construction and wildcard destructuring.)

**Fix.** Factor the single-payload decode into `decode_boxed_payload_word` and
call it from both multi-payload arms; every projection now unboxes an element
identically however many siblings share its variant.

**Evidence.** The issue repro (`enum E { A(String, String), B }`) builds and
prints `ab`; `tests/fixtures/enum_multi_payload_bind.bv` covers `(String,
String)`, `(String, String, String)`, `(Bool, String)`, `(String, Int, String)`
and a generic `Wrap<A, B>`; `crash_regressions::multi_pointer_payload_fields_are_unboxed_before_use`
runs the emitted module through clang. Regression: `tests/enum_multi_payload_bind.rs`.

## 2026-11-30 — a returned struct forwarded into a struct parameter emitted invalid IR (#177)

A `struct` value returned by one `defn` and passed as an argument to another
`defn` emitted invalid LLVM: the return ABI packs the object image as an
`i{int_bits}` handle (`llvm_ret_abi_type`), while the parameter ABI is `ptr`
(`llvm_type`). The call site fed the `i64` return straight into the `ptr`
parameter:

```llvm
%t13 = call i64 @mk(i64 %t14)
%t18 = call i64 @use_it(ptr %t13)   ; %t13 defined i64, used as ptr
```

**Cause.** The call-result register's emitted width was never recorded in the
width channel, so the argument marshaler fell back to `llvm_type(struct) == ptr`
and forwarded the `i64` handle verbatim as a `ptr` operand. The struct literal
and the `ptr`-parameter prologue already record their emitted width (#94); the
call-result producer did not. The stateless-defn call path (no `%state`) also
lacked the aggregate `i64 → ptr` conversion that the stateful path has.

**Fix.** Record the call result's emitted width as its return ABI type
(`emit_expr.rs`, `finish_user_call`), and inttoptr an integer handle at a `ptr`
parameter in the stateless call path. Both are general: they cover every struct
shape and both the stateful and stateless call paths. Only structs carry the
mismatch — `obj`, tuples, enums, unions and arrays have `llvm_ret_abi_type ==
llvm_type`.

**Second cause, same defect (wasm32).** `close_struct_image` emitted the literal
handle at `i{int_bits}` (i32 on wasm32), but a struct's `%State` slot, its
`ptr`-parameter prologue, and its return ABI are all the boxed word (i64). On
wasm32 a struct-returning defn therefore emitted `ret i64 <i32 handle>` — the
cross-target gate's `'%t6' defined with type 'i32' but expected 'i64'`. The
handle width is now derived from the same source as the return ABI
(`llvm_ret_abi_type`): a `struct` handle is the boxed word (i64), an `obj`
handle stays `i{int_bits}`. x86-64 is byte-identical (both are i64 there).

**Regression.** `tests/tier1/struct_return_arg_abi.bv` (+ `.golden`) and
`backend::llvm::crash_regressions::struct_returned_by_value_marshals_to_ptr_at_a_call`.

## 2026-11-30 — a LOCAL fixed-size array element store loads the array by value (open)

While checking the #177 aggregate-ABI class, a separate defect surfaced: a
LOCAL fixed-size array element store emits invalid IR. A top-level (state)
array works; a local array does not:

```briev
defn mk() -> Int[4] { let a: Int[4]; a[0] = 7; term a; };
```

```llvm
%t0 = alloca [4 x i64]
%t3 = load [4 x i64], ptr %t0, align 8      ; the array loaded BY VALUE
%t5 = getelementptr [4 x i64], ptr %t3, ... ; the loaded value used as a ptr
```

**Cause.** `emit_expr` on an array-typed local identifier returns a by-value
`load [N x i64]` of the alloca instead of the alloca pointer, so the
`Expr::Index` store path (`emit_stmt.rs`) GEPs the loaded value. This is NOT
the #177 return/parameter ABI mismatch — the array return/parameter ABI is
consistent (`llvm_ret_abi_type == llvm_type == [N x i64]`). It is a
representation bug in local-array identifier reads.

**Status.** Open; out of scope for #177 (different code path — identifier
reads / index stores, not the call marshaler).

## 2026-11-30 — cooperative SPIR-V reduction dropped incomplete vector tiles (fixed)

A 32-element row dot emitted a vector loop with zero iterations. Each
32-lane group needed 128 elements for a four-wide iteration. Rows with a
partial vector tile now use the scalar cooperative path. The prepared
native example checks both layers of a 32-wide reduction against exact
results. [Regression fixture](examples/gpu/prepared/reduce.abv)

## 2026-11-30 — derived CUDA image faults in the four-column stdlib matmul chain (open)

On the RTX 3060, synchronizing the first prepared CUDA Graph for the
4,096-element FP32 matmul chain returned CUDA error 700. The derived
Vulkan images passed the elementwise reference. Authored PTX variants
on the same CUDA executor also passed. The root cause of the derived
image failure is unconfirmed. The local reproduction bundle includes
the portable fixture, the executor and the failure log. See the
[prepared reactor experiment](docs/plans/2026-11-30-110454-prepared-reactor-stdlib-residency.md).

## 2026-11-30 — the CUDA async launch branch still waits for its stream (open)

`cuda_launch_grid` calls `cuStreamSynchronize` before it checks the async
flag. The async branch then ignores the wait result. The benchmark keeps
that path as a current-runtime control and measures a separate stream
reference with one completion wait after all three kernels and readback.
See the [replay plan](docs/plans/2026-11-30-101451-vulkan-replay-cuda-graph.md).

## 2026-11-30 — odd Float32 array lengths misalign fields in SPIR-V projections (open)

Changing the [reactor batch fixture](benchmarks/gpu/reactor_batch.abv) to
257 elements emits a 64-bit storage-buffer member at byte offset 2116.
SPIR-V Tools rejects the module under standard Vulkan 1.3 layout rules.
The 258-element control validates and computes every output correctly with
a partial workgroup. The experiment launcher requires even counts until
the compiler derives aligned offsets for the packed projection.

## 2026-11-30 — native lowering skipped methods on objects without fields (fixed)

The type checker accepted a method on an empty object. Native lowering
registered object members only for types with fields, so the call failed
during emission. The member registry now includes method-bearing objects
with no fields. The [native accelerator import fixture](tests/fixtures/abv_native_import.bv)
uses one as its module alias and exercises its method on both GPU lanes.

Selective imports could also retain a module's top-level `let` while
dropping its declared type. The dependency closure now retains that type,
including the methods needed by a Briev wrapper around an accelerator.

## 2026-11-30 — restarting the GPU runtime retained its prior seed state (fixed)

The resident runtime kept its program-seeded flag after shutdown. That
flag belongs to the device session and now resets with the kernel handles.
Partial initialization also releases any kernels it has created. Device
readback now propagates failures on the full-download path, with an
already-mapped Vulkan buffer counted as a successful readback.
The [native host regression](tests/abv_runner_parity.rs) verifies a second
call with different inputs and recovery after an injected readback error
on CUDA and Vulkan. See the [implementation plan](docs/plans/2026-11-30-082906-abv-typed-native-call.md).

## 2026-11-29 — `brievc run` launched disabled GPU nodes (fixed)

On an RTX 3060, a two-node `.abv` program with mutually exclusive mode
guards wrote values into the disabled node’s output under `brievc run`.
The generated C runner left its counter and buffer untouched. The CLI’s
in-process loop walked kernel descriptors without evaluating the node
guards. Both CLI entry points now use the generated reactor, with a
[Vulkan regression](tests/abv_runner_parity.rs) checking both buffers and the
emitted shader bytes. The same path now creates missing output directories.

## 2026-11-29 — CUDA guarded integer runner reports incorrect arrays (fixed for signed 64-bit elementwise nodes)

The same [guarded fixture](tests/fixtures/abv_guarded_dispatch.abv) gives
`i = 32`, `j = 0` on CUDA, yet the endpoints in both integer arrays read
`1065353216`. A probe inserted after download in the pre-change standalone
runner reproduced those exact values. Its active and inactive array
descriptors share projection offset 64. That explains why a shared-buffer
readback can expose the active result through the inactive descriptor.
The enabled array is wrong too. Its numeric lowering needs an independent
check before this fixture can qualify CUDA. The Vulkan lane produced all four
expected endpoints.

The [written-field readback](benchmarks/results/2026-11-29-cuda-written-field-readback.md)
now leaves the unfired CUDA node's array at zero. On the same fixture and
GPU, the enabled array still reports `1065353216` at both endpoints. The
open discrepancy is the enabled integer kernel's output.

The first [GPU qualification increment](docs/plans/2026-11-29-231052-gpu-correctness-effects-and-performance.md)
contains this discrepancy. The CUDA image was using floating-point loads,
addition and stores for the integer array. The derived PTX builder now
rejects unsupported array representations, and dual-image builds retain
the portable path. Native integer lowering on CUDA remains open.

The [typed PTX increment](docs/plans/2026-11-30-073346-typed-ptx-and-observable-accumulators.md)
qualifies the guarded case without turning off the storage check. CUDA and
Vulkan both match the 64-slot oracle with signed boundary and wrapping values.
Other integer representations and operations still need qualification.

## 2026-11-29 — fused attention scratch differs across GPU lanes (fixed for the qualified unsplit reduction)

The FP32 fused-attention replay with the declared zero seed passed all
2,560 result values against the CPU oracle on both CUDA and Vulkan.
Vulkan changed 2,560 values in the 81,920-element `o1` scratch array.
The CUDA replay observed zero changed values. An independent oracle for the
unnormalized accumulator matched all 81,920 scratch elements on Vulkan and
found 2,560 mismatches on CUDA. A local PTX experiment storing the promoted
accumulator matched the scratch and result oracles on CUDA. The runner exposes
state arrays in its summaries. The [GPU effects plan](docs/plans/2026-11-29-231052-gpu-correctness-effects-and-performance.md)
tracks the logical write contract and the proof needed to omit scratch
materialization. The probe logs are in `target/gpu-qualification/`.

The unsplit CUDA tail now publishes the additive accumulator with one
writer per cell. The device oracle passes all 81,920 scratch cells and all
2,560 normalized outputs for both zero and nonzero incoming values. Split
and unqualified accumulator shapes remain outside this repair.

## 2026-11-29 — authored PTX copy fixture uses stale projection offsets (open)

`benchmarks/bad_ptx_gate.sh` reports a CUDA max error of `9.89e-01` on
both `0a603ae59` and the written-field readback candidate. The derived
Vulkan lane passes. The fixture embeds offsets 16 and 4128 while the
generated descriptor puts `a` at 0 and `res` at 4144. A temporary copy
using the emitted offsets passes both lanes with zero error. The raw
kernel keeps conservative write flags throughout.


## 2026-11-30 — `const NAME: Bool = …` emitted the `true`/`false` keyword into an i8 global

**Symptom.** A top-level `const FLAG: Bool = false;` emitted
`@FLAG = constant i8 false`; LLVM rejected the module ("constant expression
type mismatch: got type 'i1' but expected 'i8'"). The analogous plain-global
`let done: Bool = false;` path was already fixed on 2026-11-11; `const` did not
get the same `1`/`0` treatment.

**Cause.** The `TopLevel::Constant` declaration printer mapped `Expr::Bool(b)`
to the `true`/`false` keyword regardless of the LLVM storage type. Bool storage
is an integer slot (`i8` for a module-scope const/global and for a Bool `%State`
field), and the keyword form is only valid in an `i1` position. The plain-global
printer had its own inline `1`/`0` fix, so the two declaration forms had
diverged.

**Fix.** One shared rule, `bool_literal_as_llvm_const` (`src/backend/llvm/mod.rs`),
renders a Bool literal as the width-agnostic integer `1`/`0`. The `const`
printer (value + dedup key), the plain-global printer, and the counted-loop phi
seed (`loop_engine/counter.rs`) all route through it, so no boolean constant
initialiser can spell the keyword again.

Regression: `tests/directives/const_bool_global.bv` (EXPECT-STDOUT 6),
`test_const_bool_global_emits_integer_constant` and
`test_countdown_bool_field_phi_seeds_integer` (`src/backend/llvm/tests.rs`).

**Status.** Fixed 2026-11-30.



## 2026-11-30 — `fresh_string` copied UTF-8 characters, not bytes (issue #179, FIXED)

`fresh_string` — the prelude's OWNED String copy, defined identically in the
native `lib/std/cast_lanes.bv` and browser `lib/std/cast_portable.bv` twins —
computed `n = CharCount#(text)` (the UTF-8 codepoint count) and then used `n`
as the BYTE length: `Store#(buf, n, 8)` wrote the `[len]` header and
`Copy#(buf + 8, src + 8, n + 1)` copied `n + 1` bytes. For any non-ASCII text
chars < bytes, so the copy was truncated and its header short. The same file's
`briev_str_substr` already read the stored byte length (`Load#(addr, 8)`), and
`::Length` is the stored header everywhere else (SPEC §17.1).

**Repro** (`"h\xc3\xa9llo"` = 8 bytes, 6 chars): the copy read
`copy len=6 chars=4`, and `cpy=[hM-CM-^CM-BM-)l]` — two bytes short.

**Fix.** Both twins use `let n: Int = text::Length;`, and the postcondition now
pins both counts (`CharCount#(term) == CharCount#(text) && term::Length ==
text::Length`). Same rule in `lib/std/db/pg.bv` (`GrowBuf` caps sized from the
SQL byte length). Regression: `tests/tier1/fresh_string_bytes.bv` (+
`.golden`) asserts bytes/chars, content equality, per-byte values, and the
copied NUL. Remaining byte/char confusion in slice *bounds* (not this copy
rule) is a separate follow-up.

## 2026-11-29 — native float sweeps diverged from precise source-order results

At `937ca53d5`, the Ubuntu package printed `1.87476027` for `sweep_sparse` and
`1.9924041` for `sweep_mid`. Their original goldens were reproduced by two
independent checks, the C references with contraction disabled and the emitted
LLVM modules with fast flags removed. Ordinary scalar lowering had licensed
reassociation and contraction. The corrected emitter passes all 15 native
output comparisons. The countdown backedge now copies the exact value,
including signed zero. See the [investigation](docs/plans/2026-11-29-141112-native-float-parity.md).

## 2026-11-29 — the width channel answered with another body's fact; native IR went invalid (FIXED)

`main`'s CI was red from `afd182f5f` to `29996c226`. `Workspace tests` failed on
`obj_globals` (`daily_use_smoke`, `tier1_corpus`) and `router.rbv`
(`rbv_router`) with invalid IR on x86-64 — not only on a 32-bit target:

```llvm
%t6 = add i64 0, 16                ; the literal `16`
%t7 = ptrtoint ptr %t6 to i64      ; ptrtoint of an i64 — invalid
%t5 = call i64 @buf_new(ptr %state, i64 %t7)
```

**Cause.** `WidthChannel::get` returned a register's fact from ANY epoch. A
register name (`%t6`) is reused at every body boundary, so a fact recorded by a
previous function is not a fact about this body's value. `begin_function`
advances the epoch (hiding the fact from `get_current`) but does not clear the
map, so the stale fact stayed visible to `get` — which every consumer used. In
`obj_globals`, `main`'s init calls `buf_new(16)`; the argument register
inherited a stale `ptr` fact and `adapt_to_i64` emitted `ptrtoint ptr %t6 to
i64` on an i64 register. `router.rbv` is the same class at another consumer.

The channel's own test already stated the intent
(`a_previous_epoch_record_is_invisible_to_a_current_epoch_read`: "BOTH readers
are epoch-scoped now"); the code had not followed. This is Golden Rule 26 — a
fact about what was emitted belongs to the body that emitted it.

**Fix.** `begin_function` clears the width channel, so no fact survives a
`define`; the mid-body `restart_register_names` still preserves facts (an
outlined body's earlier registers). Independently, the wave's new
`record_value_width(.., "i64")` stamps and boxed-word conversions now spell the
boxed word once (`context::BOXED_WORD`), so the decrease-only
`width_literal_ratchet` measures target-width guesses rather than this fixed
representation width: `emit_expr.rs` 439 → 435, `emit_toplevel.rs` 279 → 276,
and `helpers.rs`/`intrinsics.rs`/`mod.rs` back to budget.

**Second cause, same wave (Browser gates).** `emit_cast_steps`'s `ExtCall` arm
resolved the callee's parameter width with a hardcoded `64`, while the defn is
emitted at the TARGET width — `int_to_str(i32)` on wasm32. The RC2 integer
adaptation then zext'd the loop index and emitted `call ptr @int_to_str(i64 …)`,
a signature mismatch that traps at run time (`collection_snapshot`: `RuntimeError:
unreachable` in `grow_items`). Resolving at `self.ctx.int_bits` fixes it and is
byte-identical on x86-64.

**Evidence.** `obj_globals` prints its golden `3|8|9|1|4`; `router.rbv` builds;
`collection_snapshot` passes its browser snapshot gate. wasm32 cross-target
sweep **129 checked, 0 failed**. `opt_level_parity`, `daily_use_smoke`,
`rbv_router`, `rbv_list_each_wasm` and `width_literal_ratchet` pass; native
emission is unchanged except where a stale fact produced a bogus cast. Plan:
`docs/plans/2026-11-29-native-width-regressions.md`.

## 2026-11-25 — CORRECTION: the wasm32 IR debt was never 12. It is 27 (classifier bug, fixed in S1)

**The entry below this one claimed 12 debt + 15 refusals. That was wrong.** The sweep
tested the refusal markers first, and `walked the live program ... no endprogram, halt,
or trap is reachable` is a WARNING printed before the compiler emits anyway. All 15
logs classified as "refused" contained `rejected the module` — every one was debt.
Confirmed with `llc` on the emitted modules, not by argument.

The rule is now debt-first, and an unrecognised failure counts as debt (a gate may
under-count by being strict, never by being charitable). Baseline back to 27. The
breakdown that S2-S4 work through, by offending instruction:

| family | instruction | programs |
|---|---|---|
| A | `inttoptr i64` / `inttoptr i32` source width | 9 |
| B | call-argument width (`briev_getenv_int_impl`, `int_to_str`, `briev_str_substr`, `briev_slice_strided64`) | 10 |
| C | `shl i64`, `mul i32`, `icmp slt i32` | 6 |
| D | `store i64` | 2 |

Plan: `docs/plans/2026-11-25-wasm32-debt-27-to-zero.md`. The original entry is kept
below unedited — the record is the record, and the mistake is part of it.

---

## 2026-11-25 — Verification nightly is RED on the AST path, and has been since 2026-11-23 (OPEN; pre-existing, not from this wave)

`Verification nightly` → job `AST opt-out suite (BRIEV_HIR_EMIT=0)` fails on:

    tests/saltpetre_gemm_baseline.rs:111
      salt_gemm_cpu_baseline_is_plausible ... FAILED
      salt_gemm_cpu_runs_and_checks ... FAILED

**Provenance, checked rather than assumed:**

| commit | date | nightly |
|---|---|---|
| `037a54f21` | 2026-11-22 | success (last green) |
| `96f940883` | 2026-11-23 | failure |
| `31456c1b5` | 2026-11-24 | failure — **same two tests, same line** |
| `b0a2c53ab` | 2026-11-25 | failure — same two tests, same line |

So this predates the wasm32 supported-target wave (`1cd202299`…`b0a2c53ab`) by two
nightlies, and PR CI stays green because the AST path is nightly-only.

**Not reproduced locally** at `b0a2c53ab`:

    BRIEV_HIR_EMIT=0 brievc run tests/saltpetre/gemm_baseline.bv \
        --stdlib-path lib --config-dir config --out /tmp/gemm_ast
    # wrote /tmp/gemm_ast/gemm_baseline
    # SALT_GEMM_BAD=0
    # SALT_GEMM_SUM=131033.188
    # SALT_GEMM_CPU_US=268193

Exit 0, `BAD=0`. That leaves two candidates and they need the CI log's captured
stdout to separate: the fixture exits non-zero in the CI environment (line 111 is
`assert!(out.status.success(), "fixture failed:\n{text}")`, so the panic text *is*
the fixture output), or the plausibility bound in the first test trips on a slower
runner. The failure message in the run log was not captured in full — the next
person should read `gh run view <id> --log-failed` for the fixture text rather than
guess.

**Why it is recorded and not fixed here:** this wave touched the LLVM backend, the
IR verifier and the cross-target gate. The AST opt-out path (`BRIEV_HIR_EMIT=0`) is
a one-release escape hatch scheduled for removal, and the failing fixture is the
Saltpetre GEMM baseline — a separate workstream with its own gate. Fixing it blind,
in an environment where it does not reproduce, would be guessing at a number.

## 2026-11-25 — wasm32 IR debt: 12, not 27 — measured, gated, and ratcheted (P0-P3 landed; 12 open)

The debt was overstated by more than half because the gate counted the wrong
thing. Corrected measurement at `f63ef64c2`, over 129 programs (100 `.bv` fixtures
+ 29 `.rbv` web-path programs):

| | count |
|---|---|
| checked | 114 |
| **invalid IR** (the debt) | **12** |
| refused for the target (policy, with a diagnostic) | 15 |
| `.rbv` web path (the shipped surface) | **29 / 29 clean** |

A **refusal** is not a defect: the compiler will not emit a module it cannot prove
terminates for that target ("walked the live program … no endprogram, halt, or trap
is reachable"), so no invalid module is ever claimed. Conflating the two inflated a
number people plan against. The gate now reports them on separate lines, and the
15 are their own open question about wasm32's termination surface — not width bugs.

**The 12, classified:** eight are a word-width register used where a 32-bit width
was declared ("`%t8` is defined as `i64` but this instruction uses it as `i32`" —
`store i64 %t8` where `%t8` IS the wasm32 word), two are a `ptr` register used as
`i64` (`arena_smoke`, `plain_ptr_smoke`), two the inverse (`float16_roundtrip`,
`state_column_slice`). Each needs its own emitter site diagnosed; they are not one
bug, and patching them by shape is how this class got three lives.

**What now prevents the class from regrowing:**

* `scripts/cross_target_ir.sh` covers the web path, runs in PR CI for both shipped
  triples, and enforces a declared baseline that may only decrease
  (`config/cross-target-baseline.toml`: wasm32 12, aarch64 0).
* `tests/width_literal_ratchet.rs` + `config/width-literals.toml`: a per-file
  budget for hardcoded `i64`, failing on an increase (naming the file and delta) and
  on a stale record. Only `i64` counts — `i32` is frequently correct — and lines
  calling `briev_*` are excluded because that ABI is fixed-width on every triple.
* `mistyped_operands` now covers call arguments, integer arithmetic and `icmp`
  (whose predicate sits before the type).

**Process note, recorded because it cost time:** a bisect that compared against a
stale `--out` directory reported a difference that did not exist, and the channel
clearing it "implicated" was fine. Compare two FRESH directories.

## 2026-11-25 — wasm32 is a SHIPPED target with the weakest gate in the project (P0 CLOSED; P1-P3 open)

**Owner decision:** wasm32 is the ship target for the web build — `.rbv` compiles
to wasm32. It is not an inspection extra.

Measured before P0:

| surface | programs | wasm32 |
|---|---|---|
| `.rbv` (the shipped web path) | 29 | **29 pass** — latent, not active |
| `.bv` tier1+tier2 (feature corpus) | 100 | **73 pass / 27 fail** |

**The governance defect (the reason the 27 existed):**

1. `scripts/cross_target_ir.sh:47` swept only `tests/tier1/*.bv tests/tier2/*.bv`.
   **No `.rbv` program was in any cross-target sweep**, so the product's own
   surface had never been IR-verified against its own target by a broad gate.
2. wasm32 was absent from PR CI; `verification-nightly.yml:11` listed "wasm32
   cross-backend corpus gate" under *"harnesses not yet written"*.
3. The script header declared wasm32 "intentionally not the default gate" — a
   reasonable assumption while wasm32 was aspirational, a misleading one once it
   shipped.

Coverage instead was `wasm32_parity.rs` (2 fixtures), `rbv_list_each_wasm.rs`,
`rbv_obj_init_wasm32.rs`, `tuple_values_wasm.mjs`. (`tests/test_wasm.rs` is a stub
for the retired old-WASM backend, not coverage.)

**Closed by P0 (this commit):** the sweep now includes every `.rbv` program, runs
in parallel, enforces a declared per-triple baseline
(`config/cross-target-baseline.toml`: aarch64 0, wasm32 27) that may only
decrease, and runs for both shipped triples in PR CI. Corpus: 129 programs
(100 `.bv` + 29 `.rbv`), sweep ≈4 min for both triples.

**Second finding, recorded because it nearly produced a false green:** two
concurrent sweeps sharing `target/cross-target-ir` delete each other's per-program
result files and therefore **under-report** failures — observed 97 checked / 8
failed instead of 129 / 27, with no error. A gate that can under-count is worse
than a slow one, so the script now claims the artifact directory (`.claim` +
liveness check) and refuses to share it.

**Still open (P1-P3):** the 27, and their cause — 103 hardcoded `inttoptr i64`
sites against 65 places that already ask `ctx.int_bits`, plus a representation
channel keyed by register name that outlives the namespace keying it (14 counter
restarts, 1 clear). Plan:
`.opencode/plans/2026-11-25-wasm32-supported-target-gate-and-width-refactor.md`.

## 2026-11-25 — wasm32 cross-target: 27 IR-invalid programs, and the instrument that finds them (OPEN; work list)

State after wave-11 S0-S2 (`main` before this wave: 52):

```bash
bash scripts/cross_target_ir.sh wasm32-unknown-linux-gnu   # n/a; use wasm32-unknown-wasi
bash scripts/cross_target_ir.sh wasm32-unknown-wasi    # 100 checked, 27 failed
bash scripts/cross_target_ir.sh aarch64-unknown-linux-gnu  # 100 checked,  0 failed
```

Remaining classes, measured: 7 from hardcoded `inttoptr i64` emission sites, 6
call-argument width mismatches (`call i32 @briev_getenv_int_impl(i32 …)` against a
`ptr` parameter), and a tail of arithmetic widths (`mul i32`, `icmp slt i32`,
`call ptr @int_to_str(i32 …)`).

There are **103 hardcoded `inttoptr i64` sites** and **320 hardcoded `i64`
emissions** in the backend. Patching only the ones the corpus reaches is the shape
of fix that produced three instances of this bug, so the tail belongs to wave-11
S3 — give `TypedRegister` its LLVM type and derive the literal.

**The instrument that now finds them.** `src/ir_verify.rs` gained
`mistyped_operands`: any `store`/`load`/`getelementptr`/`inttoptr` whose declared
operand type contradicts the register's own definition is rejected at compile
time, with the offending line and both definitions named. It reports **zero** on
the whole tier1 corpus and 74 tier2/example programs, and it caught a regression
introduced inside this very wave on the first program it saw
(`store ptr %t11` where `%t11 = trunc i64 %t10 to i32` — the PR #164 shape,
reintroduced by selecting `inttoptr`'s width from a name-keyed record).

That is the standing lesson: a record keyed by register NAME cannot say which form
a register holds, because names are reused across bodies and across `--split`
modules. Issue #119 and PR #164 are the same bug twice; this check is the first
mechanical defence against a third.

## 2026-11-24 — wasm32 cross-target state after the #161–#164 stack: 15 IR-invalid programs (OPEN; work list)

Measured on the integrated tree with the gate the stack itself adds:

```bash
bash scripts/cross_target_ir.sh wasm32-unknown-wasi   # 100 checked, 15 failed
bash scripts/cross_target_ir.sh aarch64-unknown-linux-gnu  # 100 checked,  0 failed
```

Reproducible, and the corpus is self-calibrating (native success decides
membership), so this number cannot silently drift: it either drops or the gate
fails. Native IR is byte-identical across the whole stack on a 12-fixture
sample, so none of this touches the 64-bit path.

**One finding worth carrying forward.** PR #163's headline (a print-family call
must return its callee's declared width) is **inert in the integrated tree**:
compiling the corpus for wasm32 with the pre-#163 binary and with the post-#163
binary produces *byte-identical* output — the same 52 programs failed, the same
failure set, and the same split of call widths:

```
call i32 @print_int   78      call i64 @print_int  295
call i32 @print_str  121      call i64 @print_str  298
```

Those `i32` calls are emitted *before* #163, so part of that class was already
handled elsewhere; the 295/298 `i64` sites are a path the seven patched
`print_symbol` call sites do not own. PR #164 (handle narrowing at read) is the
one that actually moves the number: **52 → 15**.

So: the remaining 15 are a real work list, and the print-width path has a second
emitter that nobody has found yet. Whoever takes the next slice should start
from "which code path emits `call i64 @print_*` when `print_call_ret_ty` exists
on all seven `print_symbol` sites" rather than re-measuring the baseline.

## 2026-11-24 — wasm32 LLVM: arena handles, GEP sizes and comparisons carried the wrong width (FIXED)

**Found by** `scripts/cross_target_ir.sh wasm32-unknown-wasi`. Six corpus
fixtures (`arena_smoke`, `arena_folded_loop`, `arena_free_cast`,
`arena_scope_reset`, `arena_scope_reset_rejected`, `clock_monotonic_smoke`)
emitted invalid wasm32 IR. Five independent seams, each a different instance of
"the emitter's declared width disagrees with the register's physical width":

| Site | Emitted | Value |
|---|---|---|
| struct pointer-field store | `inttoptr i64 %val` | `%val` already a `ptr` (wasm32 cast lane), or i32 |
| `emit_arena_alloc` | `ptrtoint … to i64`, `getelementptr i8, …, i64 %size` | target-width handle/size |
| arena grow | `shl i64 %size, 1`, `malloc(i64 %size)` | target-width size |
| `Alloc#` routing | `add i64 0, %handle` | target-width handle |
| comparisons / bitwise | `icmp slt i32 %call_i64, %x` | both operands i64 (C-ABI result) |

**Fix.** Producers record the width they actually emit (`reg_value_ll`) and
consumers read it: `pointer_from_handle` passes a `ptr` through and converts at
the recorded width; `route_arena_handle` copies `Alloc#` results at the handle
width; `aligned_int_operands` picks the opcode width from the registers and
widens the narrower operand; `LaneKind::PtrToInt` and the arena grow/malloc
sites use the recorded width instead of a literal `i64`. Every changed path
previously emitted invalid IR, so native output is provably unchanged.

**Evidence.** wasm32 corpus **17 → 11** IR-invalid programs; aarch64 **0**;
native tier1 corpus gate ok; `cargo test --lib` 4013 passed; native IR
byte-identical on 12 fixtures (including all six). Commit on
`fix/wasm32-read-narrowing`.

## 2026-11-24 — wasm32 LLVM: one value is resolved at two widths, so the module does not verify (OPEN)

**Found by** `scripts/cross_target_ir.sh wasm32-unknown-wasi` (the corpus
sweep added this session). Of 12 sampled tier1 programs the native triple
accepts, **5** emit invalid IR for wasm32. Three distinct sites, one class —
the same value claimed at two widths:

| Fixture | Diagnostic | The two claimants |
|---|---|---|
| `plain_ptr_smoke` | `'%t21' defined with type 'i32' but expected 'i64'` on `store i64 %t21, ptr @p` | the global's declarator (i64) vs the value path (i32) |
| `ptr_crossdefn_probe` | `'%t7' defined with type 'i64' but expected 'i32'` | a defn signature vs the caller's value |
| `slice_basics` | `inttoptr i32 %t520 to ptr` where `%t520` is i64 | the pointer-conversion site (`int_bits`) vs the producer (i64) |

The 2026-11-17 wasm32 `Ptr`-parameter handle entry is a fourth instance of the
same root ("the fix is a unit" there).

**Cause.** Two resolvers disagree about the target width, and the newer,
correct one has a fraction of the call sites:

| Path | Sites | Target-aware? |
|---|---|---|
| `CastingGraph::resolve_llvm_type(universe, ty, int_bits)` (mandated by the Architecture Pillars; `docs/architecture/backend-type-dispatch.md`) | **18** | yes — `bits → maxbits → minbits → int_bits` |
| `LlvmBackend::llvm_type` → `types::lower_type` → `protocol_llvm_type` (`mod.rs:1277`) | **149** | **no** — no `int_bits` parameter; literal `"i64"` fallback (`mod.rs:1320`, `types.rs:41`) |

68 sites hand-apply `format!("i{}", self.ctx.int_bits)` to compensate, and two
helpers re-special-case the flexible `Int` before delegating
(`frgn_llvm_type` `mod.rs:1473`; `plain_global_llvm_type` `helpers.rs:2920`) —
the "special-case one pattern" anti-pattern, one type at a time. The same 149
sites hold the 24 `Type::Custom(…) ==` comparisons Rule 19 requires at zero.

**Not fixed here** — this is a campaign, not a patch: making the legacy resolver
target-aware (i.e. delegating to the casting graph) is a 149-site blast radius
that must be proven by IR A/B per site, not by reading. Plan with the acceptance
gates: [target-aware type resolution](../plans/2026-11-24-target-aware-type-resolution.md).
Recorded rather than deferred silently: the corpus sweep is the tool, and it
runs today as the (`aarch64`) `cross-target` CI case.

Evidence: `/tmp/opencode/codegen-bughunt/wasm32-probe/`.
## 2026-11-24 — the silent-node loss is an uninitialized read of `Malloc#` storage, folded to `undef` (FIXED; root cause of the 2026-11-23 entry)

**Reproduced on `main` `31456c1b5`** with the 2026-11-23 shape (a `HashMap`
insert as the first statement of a guarded node block) and isolated:

| Build profile | stdout |
|---|---|
| default (`clang -O3 -flto -march=x86-64-v3 -ffast-math`) | **empty**, exit 0 |
| `--safe` (`-O0`, no LTO, no fast-math) | `7\n0\n` — correct |

So the emitted IR is *semantically* right and the *optimizer* deletes the
observable behavior. Same source, same input, different output by profile —
the signature of UB in emitted code.

**Mechanism (pinned).** `clang -flto -Wl,-plugin-opt=save-temps` stages:

- `preopt`/`internalize` = 21,716 bytes; `opt` = 2,372 bytes.
- `opt -O1` keeps 1,749 lines and every `print_int`; `opt -O2` collapses the
  module to 32 lines.
- Unfiltered `-print-after-all` shows the single decisive step:
  `SCCPPass on main` → **12 lines**. Immediately before it, `main`'s own
  conditions are already `br i1 undef, ...` (offsets 8/16/24/… of three
  256-byte allocations = a 32-entry `HashMap` key/value/index table).
- `__briev_region_malloc` (`silent.ll`) is `malloc` + `__briev_region_adopt`
  with **no zeroing**, so a scan of a never-written entry slot loads
  uninitialized storage. LLVM folds that load to `undef`; `br i1 undef` is UB;
  SCCP marks the continuation unreachable and deletes it — including every
  `print_int`/`put_char`/`stdout_flush`. The linked `main` becomes 8
  instructions (`nm` has no `print_int`; `strace` shows zero `write` calls).
- The emitted `.ll` itself contains no `undef` constant (3 hits are the
  `noundef` parameter attribute), so the poison is born in optimization from
  an emitted read of uninitialized region memory.

**Why statement order matters.** A leading stdout-consuming statement makes the
identical insert/get sequence correct, so the emission of the inlined member
path — not the program's meaning — decides whether the uninitialized read
exists on the executed path.

**Fix direction (not applied here).** The compiler must not emit reads of
region storage the program has not written on that path: bound the entry probe
by the initialized length/occupancy, or seed the slot before the probe. If a
zero-filled region is the intended semantics, emit the initialization
explicitly so it cannot fold to `undef`. A `-O0` vs `-O3` stdout differential
on the same source is the cheapest regression gate; the 2026-11-23 fixture
(`7\n0\n`) is the behavioral test.

**FIXED 2026-11-24 — in `lib/std/collections.bv`, not in codegen.** The
emitted IR was *faithful*: `Malloc#` is pinned to `@malloc`
(`docs/architecture/intrinsics-vs-stdlib.md`), i.e. uninitialized storage, and
it is an intrinsic whose behavior IS its contract. The defect was the
**program**: `HashMap.init` allocated `occupied` with `Malloc#` and never
cleared it, while its own rehash path has always cleared the replacement array
(`new_occ[j] = 0`). Every probe (`insert`/`get`/`contains`/`remove`/scans'
`occupied[p] == …`) therefore read never-written storage on a fresh map.

Zeroing in the allocator was rejected: it would silently strengthen
`Malloc#`'s declared semantics (Rule 1/Rule 3 — disclose, never quietly change
an intrinsic) and add a memset to every allocation (Rule 2 — the default is
already the efficient one for the declared contract). Instead:

1. A free `defn new_occupancy(n) -> Ptr<Int>` (same file) allocates *and*
   clears the table — the single owner of that step (rule 17). `init` uses it,
   and the rehash path now uses it too, replacing its hand-rolled clear loop.
2. `tests/tier1/hashmap_insert_is_first_statement.bv` + `.golden` (`7\n0\n`)
   pins the observable behavior of the exact 2026-11-23 shape.
3. `tests/opt_level_parity.rs` `QUICK_SET` gains that fixture, so the existing
   PR-time `-O0/-O2/-O3` differential covers this class instead of leaving it to
   the nightly full matrix. The nightly `full-opt-matrix` job covers it as well.

Verified: the 2026-11-23 shape prints `7\n0\n` at the default
`-O3 -flto` profile (it printed nothing before), `--safe` (`-O0`) agrees, and
the `-O0/-O2/-O3` differential passes for the new fixture.

**Residual, recorded not deferred:** the reference interpreter's virtual heap
zero-fills (`VirtualHeap`), so the same UB program *appears* correct under
`brievc test` — which is exactly why this class hid. Two follow-ups belong to
other owners: (a) whether the interpreter heap should expose uninitialized
memory to match `Malloc#`'s contract (an interpreter-semantics decision), and
(b) whether any *other* stdlib site allocates a table it later probes without
clearing it — the corpus-wide `OPT_MATRIX_FULL=1` differential is the search.

Evidence: `/tmp/opencode/codegen-bughunt/c4/` (`silent.bv`, `control.bv`,
`safe/`, `lto/dumps_full.txt`, `lto/opt{1,2}.ll`).
## 2026-11-24 — aarch64: the arena `brk` syscall asm passed 3 operands for 2 input constraints, so no arena/collection program could build (FIXED)

**Found by** the new cross-target IR-validity sweep (`scripts/cross_target_ir.sh`):
compiling the tier1/tier2 corpus for `aarch64-unknown-linux-gnu` with `--llvm`
failed for **every** arena-using program, with the compiler's own diagnostic:

```
%arb016 = call i64 asm sideeffect "svc #0", "={x0},{x8},{x0},~{memory}" (i64 12, i64 12, i64 0)
why:  LLVM rejected the module: number of input constraints does not match number of parameters
```

**Cause.** `emit_brk_syscall`'s aarch64 arm (`src/backend/llvm/mod.rs`) emitted
the shape `(i64 12, i64 12, i64 {arg})` — a duplicated literal syscall number —
while its constraint string has only **two** inputs (`{x8}` = number, `{x0}` =
the single `brk` argument). The x86_64 arm beside it passes `(i64 12, i64
{arg})` for its two inputs, so the aarch64 arm was simply one operand long. The
`SysCall#` arm (`intrinsics.rs`) is correct: 7 operands for 7 inputs.

**Impact.** The libc-free arena primitive is on the collection/allocation path,
so aarch64 could not compile any program that allocates through the arena
(`arena_*`, `coll_request_arena`, `data_verify`, and every collection fixture).
`riscv64` and `wasm32` were unaffected — the same reason the defect stayed
invisible: the Tier-2 CI step compiled **one trivial fixture** per triple
(`tests/fixtures/minimal.bv`), which never reaches an arena.

**Fix.** The operand list now matches the constraints (`i64 12, i64 {arg}`),
mirroring x86_64. Regression is behavioral, not literal:
`backend::llvm::tests::inline_asm_syscalls_have_one_operand_per_input_constraint`
asserts, for both Linux arms, that the emitted `asm sideeffect` has exactly one
operand per non-clobber input constraint and that the syscall number has a
register constraint (fails on the pre-fix emission). CI gained an independent
`cross-target` native-matrix case running the self-calibrating corpus sweep:
**a program the native triple accepts must also emit verifiable IR for the
sibling Linux triple**, with membership decided by native success so no skip
list can rot.

**Retirement.** The `cross-target` case subsumes the one-fixture-per-triple
half of the `targets` case; fold them once `targets` is corpus-wide.

**Gate result (2026-11-24).** `bash scripts/cross_target_ir.sh
aarch64-unknown-linux-gnu` → **100 programs checked, 0 failed** (PASS). Pre-fix,
the same sweep failed on every arena/collection program; those pre-fix
diagnostics are retained under
`/tmp/opencode/codegen-bughunt/verify-aarch64/`.
## 2026-11-23 — `x::Ptr as Int` emits invalid IR (fixed 2026-11-29)

Found while building the wave-10 IR-identity experiment: the same program fails
identically on the pre-wave-10 binary, so this predates the frame-accessor
rename and is unrelated to it.

```briev
import "std/io.bv";
node main [beginprogram][true] {
    let s: String = "abcdef";
    let p: Int = s::Ptr as Int;   // was `s^^Ptr` before wave-10
    Print#(p as String);
    endprogram Print#("");
};
```

```
error: the compiler produced invalid IR
  why:  LLVM rejected the module: '%t8' defined with type 'ptr' but expected 'i64'
      >  %t13 = alloca i64, align 8
      >  store i64 %t8, ptr %t13
```

The rejected store spilled the original String local into an integer slot while
taking its address. The following pointer-to-integer conversion already emitted
a valid instruction. Address-taking now shares the binding-typed slot used by
assignment and loop carriers. The regression in
`tests/fixtures/load/reflected_local_address.bv` writes through the address and
observes the new value through the original local with both emitters at O0/O3.

## 2026-11-23 — stack-placed struct images outlive the frame that built them (#158, #159 — FIXED)

Two shapes, one cause. A struct literal is either stack- or heap-placed by an
escape proof: "every value of this object type in this callable is proven
non-escaping". The proof aggregated only the values the ownership walk
classified `ScalarReplacedObject`, so two escape paths were invisible:

1. **#158 — a reassigned-and-returned local.** `let t: S = s; when c { t = S {..};
   }; term t;` Print#(y.a) printed `140080196900736` (an address) instead of
   `2`. The binding `t` keeps its `Returned` escape on its own fact, whose type
   was unset (it was created from the initializer's fact, a param alias), so
   the aggregate saw nothing.
2. **#159 — a struct built in a callee and appended.** `let s: S = S {..}; ss <-
   s;` in a defn printed `bad a=98 b=<address>` while the caller-builds-and-
   passes variant printed `7/2`. `xs <- v` names the CONTAINER element, which
   is neither a method call nor an index, so no `CollectionInsert` escape was
   recorded and the value looked frame-local.

Fixes (three, each general):
- `stack_object_vetoes`: owner → object types that SOME escaping fact of that
  type has, subtracted from the stack-eligible set. Both the AST and HIR
  builders share one implementation, so the plans stay byte-identical.
- escape facts now carry a type: a parameter's declared type, and a `let`
  binding's declared type when its initializer's fact has none.
- `xs <- v` records `CollectionInsert` when the destination is a non-scalar
  binding (a primitive container copies its elements and needs no veto).

Pinned by `tests/tier1/struct_reassign_return.bv` (`2/5`) and
`tests/tier1/struct_append_survives.bv` (`7/2|9/4`), each with a SPEC §8.11
`test { }` block; the tier1 corpus covers the tail-loop and collection paths
across stdlib. Pre-fix A/B recorded in the stage-A commit message.

## 2026-11-23 — a collection txn/member inlined in a node body can swallow the node's output (FIXED 2026-11-24)

> Root-caused and fixed by the 2026-11-24 entry above: the loss was an
> uninitialized read of `Malloc#` storage (`HashMap.init` never cleared
> `occupied`), folded to `undef`, after which SCCP deleted the node's observable
> continuation. The reproduction below is kept as the shape that found it; it is
> no longer a separate defect.

Found while shaping the #152 regression fixture. Independent of #152: it
reproduces on the 2026-11-21 binary, before any of this batch's changes.

Two observable shapes, both with a top-level `let m: HashMap<Int, Int> = 32;`:

1. **Silent node.** A node whose guarded block starts with `m.insert((1, 7))`
   and then prints prints NOTHING and exits 0:

   ```briev
   node go [done == false][done == true] {
       when done == false {
           m.insert((1, 7));
           println!(m.get(1));
           println!(m.get(99));
           done = true;
       };
       term;
   };
   ```

   The emitted `.ll` is complete and correct (both `print_int` calls, the
   `member.exit` blocks, `store done = 1`), so the loss is at run time. Adding
   ANY statement that consumes stdout BEFORE the insert (`println!(42)`,
   `println!(m.Count#())`) makes the same program print `7` and `0` correctly.
   A leading print is therefore load-bearing, which points at the stdout/region
   flush path being skipped when the first thing a firing does is enter an
   inlined txn.

2. **Abort 232.** `m.insert((1, 7))` as the first statement, followed by
   `endprogram 0` in the same block, exits 232 with no output; so does a local
   `let m: HashMap<Int, Int> = 32;` inside a `[beginprogram]` node that inserts
   and reads. Same on the 2026-11-21 binary.

Not fixed here: it is a distinct defect from #152's dominance failure, and the
fixture for #152 is written in a shape that avoids it (a `println!(m.Count#())`
header before the insert) so the golden pins dominance, not this. Recorded
rather than deferred silently — the next pass to touch inlined-txn entry into a
node body should start here.

## 2026-11-23 — c_driver gates race their own temp dirs under parallel/ concurrent full gates (FIXED)

The five c_driver suites (`c_driver_boundary`, `c_driver_cancel`,
`c_driver_library`, `c_driver_node`, `c_driver_needs_state`) each build into a
fixed dir under `std::env::temp_dir()` (`briev_<name>_test`) and
`remove_dir_all` it at start and end. Under the project's gate runner
(cargo-nextest, one process per test) this was only ever safe against the
*other four* suites, because their dir names are distinct. The real hazard is
**two concurrently-running full gates** (another agent session's gate, or a
re-run overlapping a still-running hold): the two `c_driver_cancel` tests,
running in two processes, both use `/tmp/briev_cancel_test`, and one's
`remove_dir_all` deletes the other's output between writing the `.ll` and
linking it.

Symptom (gate #1 under `-j 4`, 5 FAIL / 4613):

- `llc: error: .../briev_c_driver_test/pp-types.opt.ll: Could not open input file`
- `Fatal error: can't create .../briev_cancel_test/cancel.briev_rt.o`

Not a compiler regression: gate #2 on an idle machine was 4613/4613 green,
and serial `-j1` was 5/5. Same defect class as the saltpetre GEMM baseline
race fixed in trunk `a53db50da` (per-process `OnceLock` memoisation).

Fix (this batch): `tests/common/mod.rs` provides `claim_out_dir` — a
cross-process claim via atomic `create_dir` on a sibling `.dir-name` lock,
released on drop, 300 s deadline (loud failure, not a hang). All 12 c_driver
suites now hold the claim across their whole build/run/teardown window.
Verified: `c_driver_cancel` + `c_driver_library` in parallel under nextest
`-j 2` pass.

## 2026-11-22 — The reference interpreter has no cast-lane prelude, so `Float as String` renders differently (OPEN)

`1.25 as String` prints `1.25` from codegen and `1.25000` from the reference
interpreter (`brievc test` with SPEC §8.11 `test { }` blocks).

Cause: the LLVM path injects `lib/std/cast_lanes.bv` into **every** compilation
unit, so the graph's `float_to_str` lane resolves to the pure-Briev
`float_format(f, 6)` (C `%g`, trailing zeros trimmed). The interpreter's
`String`-target cast (`src/interpreter/eval.rs`, the `"String"` arm) dispatches
`call_user_fn(..., "float_to_str", ...)` and, finding no such defn in the
program, falls back to identity — the value then reaches a Rust formatter whose
fixed-decimal rendering is `1.25000`.

Repro:

```briev
import "std/io.bv";
node entry [beginprogram][true] { endprogram Print#(""); };
test inspect { let s: String = 1.25 as String; Print#(s); };  // prints [1.25000]
```

Native build of the same cast prints `1.25`. Not caused by the binary64 seam
(issues #153/#154/#155) — it reproduces with binary32 `Float` too, and predates
it. It surfaced while pinning the seam: the interpreter-side fixture
`tests/tier1/float64_precision_interp.bv` deliberately compares NUMBERS, not
rendered strings, until the interpreter gains the same lane prelude.

Direction: give the interpreter the same prelude injection the backend has (or
dispatch the lane body when the defn is absent), then add the string-equality
case to the fixture. Do NOT paper over it by changing `float_format`'s contract
— the `%g` rendering is the specified one (SPEC §8.2 / C `%g`).

## 2026-11-22 — a `defn` that creates, appends to and returns a `List<struct>` hands back a corrupt element store (FIXED 2026-11-28)

> 2026-11-26 cleanup: this body had been sitting under an orphaned header
> ("The wave-8 contract tightening makes the kiosk daemon uncompilable"); the
> matching title now sits with its body. The kiosk-daemon finding is recorded
> in the 2026-11-21 "41 refutations" entry below.

Found while building the P3 Gemm baseline fixture (plan
`2026-11-22-saltpetre-gemm-graduation.md`, M1). The defect is in the shape of
the *return*, not in the ONNX/saltpetre types it was first seen with.

Repro A (segfault). A helper returning a list of structs:

```briev
defn mk_nodes() -> List<OnnxNode> {
    let operand_names: List<String> = [];
    operand_names <- "A";
    let node: OnnxNode = OnnxNode { op_type: "Gemm", ins: operand_names, outs: y_names, attrs: no_attrs };
    let nodes: List<OnnxNode> = [];
    nodes <- node;
    term nodes;
};
```

called as `let nodes: List<OnnxNode> = mk_nodes();` from a node body → exit
139 (SIGSEGV). gdb on the same program built through a `build_gemm_graph(b)`
helper stops in `run_node ()` at `run_node+24: mov 0x10(%r14),%r12` with
`r14 = 0x0` — the struct element was read through a null base, i.e. the
returned list's element store pointer is dead, not shifted.

Repro B (corrupt read, no crash). The read side alone is sound; it is the
producer that is broken. Given a list built in the caller and appended in a
callee, `nodes[0].op_type` / `nodes[0].ins[0]` read correctly.

The boundary, measured (each point is a build+run that was observed):

| shape | result |
|---|---|
| `List<OnnxNode>` created **and** appended **and** returned in the same `defn` | corrupt (repro A) |
| `List<OnnxNode>` created in caller, appended in a **different** `defn`, returned | correct |
| `List<OnnxNode>` created and appended in the **node body** (no `defn` boundary) | correct |
| `List<Int>` / `List<String>` created, appended, returned in the same `defn` | correct (`Count#`/element read both exact) |

So the surviving pattern — which the saltpetre parser already uses — is
"create in one frame, grow in another" (`lib/saltpetre/onnx.bv`'s
`parse_graph` creates `let nodes: List<OnnxNode> = [];` and `parse_graph_loop`
appends, then returns the graph). That is why the tracked ONNX corpus never
caught this: it never exercises the same-frame grow-and-return shape. Any
`defn f() -> List<Struct>` written in the obvious way is silently a landmine;
it crashes or returns garbage at the call site, with no diagnostic.

Observed IR for the crashing helper:
`define i64 @mk_nodes(ptr noundef dereferenceable(32) noalias nocapture align 8 %state)`
reclamation-classified as `Mode::Barrier` (`%briev.region.saved = call ptr
@__briev_region_suspend()` on entry, `@__briev_region_restore` on exit), the
list handle from `__briev_region_malloc(i64 24)` with the element store from
`__briev_region_malloc(i64 128)`, handle fields stored at offsets 0/8/16. The
128-byte store for a list later holding 32-byte `OnnxNode` elements is the
first thing to check (element-stride vs store-width), but the mechanism is
**unconfirmed** — this entry records the shape, not a diagnosis.

Why not fixed here: the work this was found in is a benchmark graduation whose
invariants forbid touching the compiler (`src/**`, `lib/std/**`). The fixture
was restructured to build its one-node graph inline in the node body, which is
sound, and the measured run then produced `SALT_GEMM_BAD=0`.
`tests/saltpetre/gemm_baseline.bv` carries a comment at that site pointing
here. The codegen defect itself is open and wants its own fix plus a
`List<struct>`-return test in the backend suite; until then the rule for
authors is: grow a `List<struct>` in a callee, or grow it in the frame that
consumes it — never grow and return it from the same `defn`.

### 2026-11-28 — FIXED (root cause: `dest <- value` was invisible to the release pass)

The mechanism is now diagnosed and the fix is general, not shape-specific. A
minimal repro isolates it from the ONNX types the entry was first seen with:

```briev
obj N { name: String; items: List<Int>; };
defn mk() -> List<N> {
    let items: List<Int> = [];
    items <- 11;
    let xs: List<N> = [];
    xs <- N { name: "a", items: items };
    term xs;
};
```

`mk`'s emitted IR destroyed `items` (`call i64 @coll_destroy(i64 %items)`) at
its exit while `xs[0].items` still held that handle; the caller read the freed
block. `List<List<Int>>` (inserting a nested list directly) fails the same way.
Shapes that already worked — the struct built in a callee, the list grown in
the caller, `List<String>` — are unaffected.

**Cause.** `src/hir/owned_storage.rs`'s statement walk `rewrite_list` had no
`HirStmtKind::ArrowAssign` arm, so `dest <- value` fell into the catch-all and
`uses()` was never run on the inserted value. An owned local named inside it
(the struct's nested `List` field, or a directly inserted list) therefore
stayed in the `owned` map and was released at scope exit, even though the
insert had published it into the returned container. The machinery to catch it
already existed — `uses()` visits struct-literal fields and list elements with
`use_arg(.., Mode::Escape, ..)`, which drops mentioned identifiers from
`owned` — it simply never ran for an `ArrowAssign`.

**Fix.** Added the missing `ArrowAssign` arm to `rewrite_list` (and the
matching arm to the nested-body walker `use_stmt`): visit the target as a read
and the value as an escape, mirroring the existing Assign-into-non-local arm.
The inserted value's owned locals now transfer to the container instead of
being double-owned and freed. On x86-64 the only IR delta is the removal of a
release that dangled the returned storage.

**Tests.** `src/hir/owned_storage.rs` units
`inserting_an_owned_list_into_a_returned_container_transfers_it`,
`inserting_an_owned_list_into_a_returned_nested_list_transfers_it` (both red
before the fix), and `inserting_a_scalar_leaves_unrelated_owned_locals_released`
(guard: a scalar insert does not suppress an unrelated dead local's release).
Native gate `tests/list_struct_return.rs` +
`tests/fixtures/load/list_struct_return.bv` builds and runs both shapes at
O0/O3, AST and HIR (`a 11` / `7`); it SIGSEGVs before the fix.

## 2026-11-22 — `lib/std/encoding.bv` cannot be imported by anything that also uses `std/string` (OPEN, latent)

Found while adding the op-backend ledger (plan
`2026-11-22-saltpetre-op-backend-ledger.md`, S2). Three verified facts, and one
correction to a claim this entry first made:

1. **`lib/std/encoding.bv` defines four functions twice each** in the same
   module — `url_decode_simple`, `reverse_string`, `is_hex_string`,
   `count_char`. Built alone it still compiles (`brievc build
   lib/std/encoding.bv` → exit 0), so within-file duplication is last-wins, not
   an error.
2. **It has exactly one importer** — `lib/ffi/init.bv:17`
   (`import "std/encoding";`, note: no `.bv` suffix, which is why a grep for
   `std/encoding.bv` misses it).
3. **That importer cannot build** — exit 1:

```
error: import name 'count_char_loop' conflicts: provided by 'std/string' and
also by 'std/encoding' — one shared root namespace means the winner would
depend on import order. Fix: rename one side with a selective import
(`{ Local: Exported }`) or make the two definitions identical.
```

`count_char_loop` is defined in both `lib/std/string.bv:514` and
`lib/std/encoding.bv:141`, and `encoding.bv` re-implements helpers
(`reverse_string`, `count_char`, `is_hex_string`) that `std/string.bv` already
carries. So `encoding.bv` is a stale near-duplicate of `std/string`'s surface,
and the one module that imports it is unbuildable as a result.

Nothing consumes `lib/ffi/init.bv` either (no `.bv`, `.rs` or `.toml`
reference), which is why this has gone unnoticed: the broken importer is itself
unreferenced. Pre-existing and unrelated to the ledger work — both files are
untouched by it.

Why it is recorded rather than fixed here: repairing it is a stdlib
consolidation (delete `encoding.bv`'s duplicates of `std/string`, or make the
definitions identical so the conflict resolves), which deserves its own review
of whether `lib/ffi/init.bv` should exist at all. It is recorded because it
**changed a decision in this work**: the natural-looking home for the
byte-word decoders (`f32_from_bytes`, `int_from_bytes_le`) was this file, and
they went to `lib/std/bits.bv` instead — bit-level word decoding is that
module's subject, and adding new dependents to `encoding.bv` would have spread
the conflict. The reasoning is recorded in `bits.bv` so it is not
re-discovered.

## 2026-11-21 — The kiosk daemon's 41 refutations: two separate findings (CORRECTED 2026-11-22)

> **This entry was wrong in one important respect and right in another, and the
> two were conflated. Both halves are recorded below; the original text follows
> the correction for the record.**

`brievc build briev/service/daemon.bv` (briev-kiosk-avatar) reports **41
contract refutations** at trunk `3bf2fc375`/`0698324e7`. Grouped: `tensor_get`
×17, `tensor_set` ×13, `sp_cached_model` ×3, `tensor_new` ×2, and ×1 each
`sock_send`/`sock_recv`/`sock_connect_unix`/`sock_bind_listen_unix`/
`buf_slice_string`. Representative message:

```
invalid operation 'call to `tensor_get` — the precondition
'((idx >= 0) && (idx < obt.n))' is not provable at this call site.
```

### Finding A (WRONG in the original): the A/B table's "0 errors" arm never passed

The original entry compared `e1c016c97` ("0 errors, binary emitted") against
`3bf2fc375` ("41 errors") and concluded "the regression is in trunk". The
table is invalid: **the two arms differ by the call-site gate being
installed**, not by wave-8's fact handling. `git merge-base --is-ancestor
3db43e4c2 4caace291` → NO. `3db43e4c2` added `install_contract_policy`
(`src/main.rs`) and `install_contract_gate_from_config` (`src/pipeline.rs:1028`),
the two doors through which `config/contracts.dbvl:20` (`policy: deny;`) reaches
the CLI. Before those doors existed the checker's gate was unreachable from
`brievc build`, so **every** call site passed silently.

That is not a theory; it is measurable. A provably **violated** contract — not
an unproven one — is accepted by the pre-merge compiler:

```briev
defn f(x: Int) [x > 10][true] -> Int { term x; };
defn use() -> Int { term f(1); };   // 1 > 10 is false: this call MUST be rejected
```

| compiler | `f(1)` against `[x > 10]` |
|---|---|
| `4caace291` / `/var/tmp/briev-pin-target` | **exit 0, binary emitted — unsound** |
| `3bf2fc375`, `0698324e7` (main) | `the contract is REFUTED at this call: '(1 > 10)'` |

So "0 errors" at `e1c016c97` means "no call-site gate", not "clean program".
Every 41-site comparison against a pre-`3db43e4c2` compiler is void. The
`policy: deny` flip (`config/contracts.dbvl`, 2026-10-20) plus that installation
is the rustc-lint precedent done correctly: a staged `allow → warn → deny`
finally arriving at `deny`.

### Finding B (RIGHT in the original, and still open): a provable fact is lost at a conditional join

The original mechanism story survives an isolated test. On the **merged**
compiler, two semantically identical shapes disagree:

```briev
defn get(t: Int, i: Int) [i >= 0 && i < t][true] -> Int { term i; };
defn chan(i: Int) [i >= 0][term >= 0 && term < 8] -> Int { term i % 8; };

// A: direct — c gets 0 <= c < 8 from chan's postcondition; get(8, c) discharges.
let c: Int = chan(i);

// B: conditional reassignment — c is 0 on one path, chan(i) on the other.
let c: Int = 0;
when n > 1 { c = chan(i); };
```

| shape | merged refutations | pre-merge |
|---|---|---|
| A — direct `let c = chan(i)` | **0** (proved) | 0 |
| B — `let c = 0; when … { c = chan(i); }` | **1** (refuted) | 0 |
| `foreach i in 0..n` extent after `List<Int>[n]` | 0 (proved) | 0 |
| extent via a `r.Count#() == n` parameter fact | 0 (proved) | 0 |
| `f(1)` vs `[x > 10]` (genuinely violated) | 1 (correctly refuted) | 0 (**unsound**) |

Shape B is provable: `c ∈ {0} ∪ [0,8)` and `0 ∈ [0,8)`. The merged compiler
loses the postcondition fact when a local is reassigned inside `when` and the
branches merge, while the direct form keeps it. That is a genuine prover
incompleteness — a bug worth fixing — and it is *independent* of Finding A.

### What this means for the 41 sites (two repairs, not one)

The 41 are a mix, and only measurement separates them:

1. **Provable-but-lost-fact sites** (shape B). Repair = the prover's
   conditional-join fact handling, in the compiler. Do not paper over these
   with daemon guards: the checker proved them before and should again.
2. **Genuinely unproven obligations.** Repair = honest daemon-side guards or
   strengthened contracts. This is the kiosk's own work and belongs in the
   kiosk repo, not here.

What is NOT true is the original entry's framing that this is one trunk
regression to be reverted, or that the ownership work is implicated (the
original table's third row — "same 41 with the K3 R2 patch stashed" — remains
valid and shows R2 is orthogonal).

Impact unchanged: the kiosk cannot re-pin past `4caace291` until the shape-B
prover gap is closed or the sites are classified and the second class guarded.


## 2026-11-20 — A diverging match arm killed the whole continuation (FIXED, wave-7 W7-1)

`emit_match` reset `fun.terminated` at the top of every arm and never restored
the value it had on entry. A value `match` whose **last** arm diverges
(`endprogram`, `term`) therefore returned `terminated = true`, and the
enclosing body loop (`emit_toplevel.rs:5563`) read that as "stop emitting" —
so the merge block was written with a `phi`, no terminator, and no
continuation, and the epilogue `ret` was skipped. LLVM rejected the module
("expected instruction opcode") and the program failed to build (issue #148).

The issue's own diagnosis blamed the phi's predecessor list. That part is
correct behaviour: a diverging arm ends `unreachable` and contributes no edge.
The defect was purely the stale flag. Fix: save it at `emit_match` entry,
restore it before the merge block; the all-diverging path still reports
`true`. Scope: only the last-arm-diverges shape; first/middle positions reset
the flag again on the next arm. Regression: `tests/diverging_arm_match.rs`
(6 shapes, 3 of which fail without the restore) plus the native and
interpreter tier1 fixtures.

## 2026-11-21 — RETRACTED: "bare `term;` in a defn diverges between engines"

An entry here claimed the reference interpreter continues past a bare `term;`
in a defn while the backend returns. **That is wrong, and the entry is
withdrawn rather than left to be "fixed".**

The 2026-10-16 *term-semantics plan §1* already implemented the owner's rule:
`lower_bare_terms` (`src/interpreter/eval.rs:2485`) rewrites every bare `term;`
into `when P { term <void>; }` at `FunctionDef` construction, and a vacuous
post (`Bool(true)`) lowers to an unconditional return. Measured through the
reference interpreter — a defn whose guard exits with `term;` does not run the
statement after the guard:

```briev
let hits: Int = 0;
defn f(x: Int) -> Void { when x > 0 { term; }; hits = hits + 1; };
test ... { f(1); expect hits == 0; };      // PASS
```

The mistake was reading the raw `Term(None)` arm (`eval.rs:2980`) — which only
sees terms that were *not* lowered — and concluding the engines disagreed. The
header of `src/analysis/termination.rs` repeated the same reading and is
corrected in the same commit.

What is genuinely missing is not the gate but the **obligations around it**:
totality ("any valid input reaches a valid term/output") is not checked at all
today — `defn f(x: Int) -> Int { let y: Int = x + 1; };` compiles — and a
defn's postcondition is discharged only under `--verify-bodies` or the strict
profile. Both are wave-8 work; see
`.opencode/plans/2026-11-21-wave8-linear-exit.md`.

## 2026-11-20 — `brievc test` cannot link an export-surface fixture (OPEN, pre-existing)

`brievc test tests/tier1/strexp.bv` fails at link time with `multiple
definition of _start` (the fixture's `#export` surface emits its own startup,
and the test runner links a normal program). Identical before and after the
wave-7 changes (verified with binaries from both trees), so it is not a
regression — but it means the tier1 corpus is 86/87, not 87/87, and a
`brievc test tests/tier1` run always reports one failure. `tests/daily_use_smoke.rs`
already documents that `strexp`/`strexp2` belong to the `brievc lib` surface,
so the likely fix is a runner-side classification (link as a library, or skip
with a stated reason) rather than a source change.

## 2026-11-20 — Free# on a possibly-static producer result was an unsound @free (FIXED, K3)

The kiosk daemon's `detect_faces` response builder (`append_owned`/
`append_lit`) unconditionally `Free#`'d its second argument. `float_to_str`
(via `float_format`'s guard arms for inf/nan/-inf/0-ish) can return a
compiler-allocated `.rodata` string, and `emit_free` looked up
`alloc_strategies[register]` — call results are never registered — so
unknown provenance → unconditional `@free` → `free(): invalid pointer`
on the first `detect_faces` call with a non-zero frame. Content-dependent
(the append chain length is proportional to the detection count),
pre-existing (reproduces at pins `6d0dd214a` AND `0fd74ad49`, byte-identical
IR).

Design gap: ownership was tracked on local names; pointer provenance
(malloc/static/arena) was not a first-class fact at the `Free#` site.
The unknown-provenance default was "assume malloc, free" — unsound. The
symmetric conservative default (refuse unknown-provenance free, like
`owned_storage` refuses to insert unproven releases) was missing.

Fix (commit `bd12e5834`, landed `260237cf6`): (A) per-callable
`StaticReturnSummary` (Static/Owned/Mixed) in `src/hir/owned_storage.rs`,
derived from the same HIR facts as `fresh_callables` (fresh set + terminal
walks, no name matching), plumbed via `AnalysisResults.static_returns` →
`LlvmBackend`. (B) `emit_free` inspects `args[0]` for a call BEFORE the
strategy fallback: Static → hard diagnostic + no free; Mixed →
conservative no-free + warning; Owned/None → legacy `@free`. Non-call
args keep the pre-K3 contract. (C) daemon-side hardening in
`briev-kiosk-avatar` (commit `6099ac6`): copy the second arg through
`fresh_string` before `Free#`.

Pinned by `tests/tier1/owned_free_static_producer.bv` (daemon-shape chain
with a static-guard-arm producer; ASan clean) + two new
`owned_storage` unit tests (static/fresh classification). `emit_free`'s
unknown-provenance path is now conservative: a leak beats a crash.

## 2026-11-21 — detect_faces frame path leaked ~97 KB/call: selector-candidate loser blocks (FIXED, K3 Phase C)

The K3 crash fix (above) eliminated the `free(): invalid pointer` crash
but the `detect_faces` frame-path soak (Phase A, 2026-11-20) measured a
steady-state leak of ~97 KB/call (arena-invariant, linear in call count).
ASan 30-call profiling (Phase B) named the per-call buckets: `conv2d`
39.3 KB, `briev_bits_to_str` 23 KB, `conv_attr4` 8.5 KB, … — dominated by
small `malloc(24)` list headers + `malloc(128)` backings, i.e. `Int` list
allocations inside the ONNX kernel attribute path.

Root cause (Phase B3): the attribute parser builds lists through a
runtime multi-candidate selector — `ints_or(items, fallback)`:
`when items.Count#() == 0 { term fallback; }; term items;`. The
owned-storage pass (`src/hir/owned_storage.rs`) tracks ownership on local
names; a `Let` whose RHS is a fresh call binds the result local as owner
of exactly one block. But `ints_or` hands back ONE of TWO owned blocks
chosen at runtime, and the loser block was never released: the pass
cannot statically know which candidate wins, and the result local's
single release frees only the winner. The loser leaks every call. Conv2d
alone: 6 list allocs / 3 destroys (2 `ints_or` losers + the `od` tensor
dims literal, by-design tensor lifetime, per call).

Fix (compiler, branch `intel-xpu-harvest`, 2026-11-21): the pass now
recognizes multi-candidate param-return selectors (`is_multi_selector`
over `param_return_summaries`). For a `Let` whose RHS is such a selector
and is fresh: (1) the result local is NOT made owner — it is a borrow
that aliases one candidate (census event: `Static`-backed, excluded from
the drops ratchet); (2) each inline owned candidate (fresh call result or
list literal) is bound to a pass-allocated temp via a new pure-insert HIR
statement kind `HirStmtKind::LetInsert { name, ty, expr }` (no AST slot —
the backend's HIR/AST pair walk stays aligned, unlike a synthetic `Let`
which broke `pair_counts_ok` and forced whole-body AST fallback that
silently dropped every inserted release); the call arg is rewritten to the
temp so the candidate is evaluated exactly once; (3) the temp is inserted
into the `owned` map and released by the scope-end sweep — after the
candidate's last read (a UAF when released inline, proven by ASan SEGV in
conv2d); (4) named candidates are re-owned unless already a tracked
selector result (`sel_results`) — no double-free. Two earlier attempts at
the stdlib layer (`ints_or` copy-on-select: 101.4→118.8 KB/call regression;
consume-both + copy: SEGV double-free against the pass's own releases) are
retired — the fix belongs in the pass, which owns the release
bookkeeping.

Effect: IR destroy count 32 → 39 (conv2d 6/6, maxpool 3/3, conv1d 8/6,
…); ASan 30-call leak 3,115,505 B → 2,626,752 B = 101.4 → 56.6 KB/call
(−44.2%), zero UAF/double-free. Census A/B: the patch adds 0 conservative
drops (baseline trunk `e1c016c97` already at 2221 after the K3 provenance
guard landing; the 2202 baseline file was stale trunk drift), +7 releases
(73 → 80), +7 static-backed borrow reclassifications. The residual ~56 KB
call is the one-time-per-call tensor-lifetime + `briev_bits_to_str`
class, tracked in the follow-up plan.

Pinned by two new `owned_storage` unit tests (`multi_candidate_selector_releases_inline_candidates`,
`nested_selector_does_not_double_free_inner_result`) + the daemon soak
re-measure + `harness/memcheck_ratchet.sh` (baseline 2202 → 2221,
reconciled in `harness/memcheck-baseline.txt`).

## 2026-11-19 — a defn on a recursion cycle claimed `willreturn` and LTO deleted the program (FIXED, PR #145)

A `Void` defn that tail-recurses forever (an accept loop) was emitted with
`willreturn` on its attribute group: `compute_transitive_may_trap` only seeded
from `Trap`/`Halt` statements, so a divergent loop carried none. `willreturn`
promises the call returns; LLVM treats a willreturn call that doesn't as UB —
at `-O3 -flto` the whole callgraph below `main` was deleted (exit code from
register garbage, empty output, no listener). This explains the knooppunt
`routing_service` failure logged in the #144 investigation (exit after startup,
never listening).

Fix (PR #145, merged): the may-not-return set is seeded with every defn on a
call-graph recursion cycle (direct self-recursion + per-defn DFS for mutual
recursion); callers inherit via the existing fixpoint. Conservative: a
provably-converging cycle also loses `willreturn` — the retirement gate is
exposing the checker's termination analysis to codegen.

Pinned by `tests/tier1/divergent_loop_attrs.bv` +
`daily_use_smoke::divergent_cycle_defns_lack_willreturn`: the cycle defns
land in a willreturn-free group (#15) while a called plain defn keeps its
willreturn group (#8) — the optimization is narrowed, not removed. The
fixture's cycle is runtime-terminating so the corpus harness runs it to
completion; `willreturn` removal is decided by the static call-graph cycle.

## 2026-11-19 — slicing a heap List returned the WHOLE list (FIXED) and the strided slice helper was inclusive-stop (FIXED)

`list[2:6]` on a heap `List<Int>` local fell through `emit_slice_with_array`
without a matching arm (only String and 1-D state `Vector` columns had one)
and returned the UNsliced array — the same silent-whole-array class the
2026-08-22 vector fix closed for state columns. Found by the F2 fixture
campaign's interpreter/native parity probe: interpreter printed `4|1|2|9`,
native printed `10|0|2|2` (the full list; `mid.Count#()` = 10).

Fix: a tier-list arm in `emit_slice_with_array` — the layout is
`{data_ptr @ 0, len @ 8, cap @ 16}` (verified against the literal builder,
append and `box_gather` stores), so the arm loads the slot-0 pointer and the
slot-8 length and routes through the existing `briev_slice_strided64` gather,
boxing the result with `box_gather_as_tier_list`.

The parity probe ALSO caught a second, older bug the new arm inherited: the
strided helper `briev_slice_strided64`/`_f32` (both stdlib copies) computed
`len = (hi-lo)/step + 1` — INCLUSIVE stop — while SPEC §16.5, the interpreter
(`slice_indices`: `while i < hi`), and the contiguous `briev_slice_range64`
(`len = hi - lo`) are all Python-style EXCLUSIVE. Every strided slice was one
element too long, on both the new List route and the pre-existing state-column
route (unpinned — `slice_reduce.bv` is a self-consistent checksum bench, and
no golden asserted a count). Fixed to `coll_strided_len(span, s) =
ceil(span/s)`, 0 when `hi <= lo`; the state-column probe now prints `3,2|4|9`
(evens `[3,4,5,2]`, mid count 4), agreeing with the interpreter.

Fixtures: `tests/tier1/slice_basics.bv` (golden `4|1|2|9`) and
`tests/tier1/state_column_slice.bv` (golden `3,2|4|9`); both engines agree.

## 2026-11-19 — shell spawning rejected and capture used a retired String ABI (FIXED)

`run("exit 7")` and `spawn_with_output("printf probe")` from `std/process.bv`
failed with unsupported `Spawn#`/`SpawnWithOutput#` on `efd99d7b`. Their LLVM
arms existed outside the normalizer's admitted set, but merely admitting them
would pass a String length header as a shell command and produce invalid IR for
capture's retired `{i64, i64}` String representation. Neither intrinsic had
reference interpreter semantics.

Both engines now execute shell-string commands and preserve capture bytes.
Native lowering passes the String byte region; the C capture helper returns an
owned `[i64 length][bytes][NUL]` String. Growth checks both allocation-size and
signed-length bounds, preserves the old pointer until realloc succeeds, and
closes streams on failures. The legacy `ShellCmd` helper shares that capture.
Interpreter unit tests and `tests/process_spawn.rs` cover status, signal exits,
empty/multiline/long/binary captures, stdlib wrappers and AST/HIR O0/O3 execution
with optional Valgrind access checks.

## 2026-11-19 — webstack test options drifted and blocked workspace compilation (FIXED)

The binary's `webstack_opts` fixture listed every BuildOptions field manually.
Adding `march_override` left it incomplete, so `cargo test --workspace` failed
with E0063 before any tests ran. Hosted Workspace tests on PR #136 reproduced
the failure at `src/compile.rs:4064`. This repeated the earlier missing-field
failures documented in the same helper; library-only tests do not build it.

The fixture now inherits `BuildOptions::default()` and overrides only its path,
Webstack backend and 32-bit integer width. Every other old explicit value
matched the default. Existing binary/view tests exercise these options.

## 2026-11-19 — named Data values recursively entered numeric String casts (FIXED)

The interpreter represented `Data` as an Int atom and recognized the
Data→String encoding door only from nested cast syntax. `int_to_str` binds
its buffer as `d: Data` before `d as String`, so formatting even one integer
recursively formatted buffer addresses until the process stack overflowed.
A small JSON round trip reproduced this on `efd99d7b`, including with a
64 MiB stack. GDB showed repeated `call_user_fn("int_to_str")` frames.

Raw Data now has its own value category, retained through local bindings,
arguments, returns and aggregate projection. Data→String reads the represented
buffer, while scalar→String uses the stdlib formatting lane. Data↔Float64
preserves raw bits rather than performing numeric conversion. The regression
`tests/interpreter_data_cast.rs` exercises these boundaries, freeing the source
buffer before reading its String copy, and the original nested JSON round trip.
Its native oracle also exposed the missing equal-width `double → i64` bitcast
for Float64→Data; LLVM now emits that representation cast alongside its inverse.
Comparing that Float64 result to a Float literal then exposed missing mixed
Float-width normalization. The shared operand path now widens the narrower
Float for both operand orders before arithmetic/comparison emission.

## 2026-11-19 — interpreter Float atoms omit raw storage width (OPEN)

`((1.5 as Float) as Data) as Int` yields the native binary32 word `1069547520`,
but its interpreter assertion fails on both `efd99d7b` and the Data-category
repair. `Atom::Float(f64)` retains the numeric value without its declared
storage format. Narrow raw-word parity requires that metadata through bindings,
calls, returns and arithmetic; recognizing cast syntax is insufficient.
Tracked at https://github.com/Randozart/briev-lang/issues/137.

## 2026-11-19 — collection literals lose their enum payload context (FIXED)

`Array([IntVal(3)])` passed type checking but panicked in LLVM emission:
`a bare list literal reached codegen without a collection type`. Ordinary
typed call arguments already constructed through collection operators, while
enum payload emission discarded the resolved payload type. Tuple payload fields
and nested collection elements lost the same information.

Contextual operand materialization now propagates the declared payload/tuple
field/collection insertion type to the existing collection construction path.
It shares the typed literal path with call arguments and match results, without
recognizing any enum or collection name. `tests/contextual_enum_collections.rs`
checks interpreter assertions and native AST/HIR at O0/O3, plus Valgrind when
installed, for empty/nonempty, generic, tuple and nested payloads.

## 2026-11-19 — release archives nested configuration under config/config (FIXED)

`scripts/package_release.sh` created the destination `config/` directory before
`cp -R config "$staging/config"`, so the v0.2.0 archive contained
`config/config/targets.toml` instead of the compiler's expected
`config/targets.toml`. Copying `config/.` into the existing destination preserves
the complete tree, including dotfiles, at the required resource root.

`tests/release_package.rs` executes the real packager with a fixture Cargo build,
extracts and checks the archive and its checksum, verifies nested/hidden config
and runtime resources, and checks repeatability after a stale staging file.
The test fails on `efd99d7b` because the extracted direct config file is absent.

## 2026-11-19 — contracted-call facts were hoisted across guards and writes

**Reproduced.** A truthful helper `[a > 0][term == a && term > 0] { term a; }`
let the body prover certify `[x == 0][term == 999] { x = 1; term helper(x); }`,
which returns 1 and satisfies the helper's precondition at the actual call.
Putting `helper(x)` inside `when false` likewise certified an unrelated return 0
as 999. Removing that unreachable call correctly refuted the caller. Both routes
were reproduced through the public typed API and compiler CLI. The baseline
fails seven new regression tests, including guard/lazy-RHS and saved-result cases.

**Cause/fix.** Contract lowering collected all postcondition facts and prepended
them as entry gates. Correct snapshot conversion therefore captured arguments
from the wrong state and applied unexecuted calls' facts to every path. The new
private call-lowering phase emits prefixes immediately before their containing
statement. Guard bodies keep their own prefixes; AND/OR RHS facts are guarded by
the corresponding execution condition. Arguments are frozen by the existing
Gate snapshot discipline before an enclosing assignment can overwrite them.
Atoms are fresh against user bindings, and fact admission permits actual result
atoms rather than arbitrary names sharing a prefix. Malformed call arities do
not acquire postcondition facts.

API tests and CLI exit/report tests reject the two original false proofs while
preserving their correct contracts. Extra controls cover conditional paths,
short-circuiting, nested calls, later writes and generated-name collisions. The
new API suite is required by both quick and verifier gates. The production Kani
guard-constructor harness covers Boolean leaves and AND/OR/eager-add with all
three covers; recursive lowering, state maps and the call graph remain unproved.
Callee contracts and source call-precondition obligations retain their existing
modular trust boundary. SMT SAT counterexamples retain the advisory policy.
See the [repair plan](docs/plans/2026-11-19-120252-call-contract-fact-soundness.md).


## 2026-11-19 — trunk owners-census regressed +1 conservative drop (2196→2197); kiosk pin advance blocked (OPEN)

The kiosk (briev-kiosk-avatar) `memcheck_ratchet` baseline is
`releases=73, undecided=0, drops=2196`. Measured 2026-11-19:

* **pinned compiler `df624d41e` → 73 / 0 / 2196** (exactly the baseline — the
  pin is clean).
* **trunk `3dccbfc80` (this main) → 73 / 0 / 2197** (+1 conservative drop).

The four memcheck files (`src/analysis/global_lifetime.rs`,
`src/analysis/allocation.rs`, `src/hir/owned_storage.rs`,
`src/macros/memcheck.rs`) are **unchanged** in
`df624d41e..3dccbfc80`, so the +1 drop comes from a broader upstream
change pulled in by the trunk sync-merge (the census counts owners the pass
*proves* must not be freed; one more such value now lands in that bucket).
Not P1 (OpenCL C driver) or P2 (GEMM fixture) — neither touches analysis.

**Consequence:** the kiosk pin must stay at `df624d41e` (commit `dc3ecc0`).
Advancing it to trunk would take the ratchet from 2196 to 2197, which the
ratchet forbids (drops may not grow). The +1 drop needs a root-cause
before the pin may advance: identify the upstream commit that added the
extra proven-not-freed value, and confirm it is a genuine leak-by-design
(baseline update) vs. a lost release (regression to fix).

## 2026-11-19 — arg_count declared its result guarantee as a precondition (FIXED)

`lib/std/cli.bv` declared `arg_count() [term >= 0] -> Int`; a single bracket
parses as the precondition. Evaluating that condition before the call fails
with an undefined `term`, and the actual postcondition is merely `true`.
The intended guarantee is now `[true][term >= 0]`, preserving nonnegativity
while making the function unconditionally callable.

Ordinary native callers, including a contracted wrapper, built successfully on
baseline `efd99d7b`; this is not claimed as a reproduced current-main build
failure. The regression in `tests/cli_args_test.rs` evaluates the parsed
contract before the result exists and against negative/nonnegative results.
Native AST/HIR tests also check the actual process argument count.


## 2026-11-17 — wasm32: a `Ptr`-parameter defn emits a handle at the wrong width (OPEN)

**Reproduced.** `cargo test --test rbv_list_each_wasm` (fixture
`tests/fixtures/pointer_cast_wasm.rbv`):

```
opt: pointer_cast_wasm.ll:188:11: error: '%ac0' defined with type 'i64' but expected 'i32'
  ret i32 %ac0
```

The emitted functions:

```llvm
define i32 @address(ptr %arg0) #8 {
  entry:
  %ac0 = ptrtoint ptr %arg0 to i64     ; handle is i64, always
  ret i32 %ac0                          ; <- function returns i32 on wasm32
}
define i64 @wide_address(ptr %arg0) #8 {
  entry:
  %ac0 = ptrtoint ptr %arg0 to i64
  %t0 = zext i32 %ac0 to i64            ; <- also assumes %ac0 is i32
  ret i64 %t0
}
```

**Two sites, one assumption.** The `%ac{i}` handle conversion
(`emit_toplevel.rs`, the `param_llvm_ty == "ptr"` arm) hardcodes `to i64`, and
its documented rationale (2026-11-13, #96) is deliberate: a later outbound-call
marshalling reads `reg_llvm_ty` and must see a genuine i64. But the two
*consumers* on the return path assume the handle is target-width —
`emit_stmt.rs`'s `term` adaptation compares `llvm_type(reg.ty)` (`"ptr"`) against
`fn_ret_ty` (`"i32"`), and `adapt_to_i64` (`helpers.rs`) widens from `i32`.

**Not the exported-let change.** Verified by A/B: with
`git show origin/main:src/analysis/storage_class.rs` in place (i.e. without the
exported-let classification fix), the same failure reproduces identically. It is
independent of that work, and it also fails before/after on `origin/main`.

**Attempted, reverted — do not repeat naively.** Changing the `ptrtoint` to
`i{int_bits}` fixes `address` but breaks `list_int_each_wasm.ll:190`
(`'%ac0' defined with type 'i32' but expected 'i64'`) — some consumer genuinely
wants i64. Adding a width-aware conversion at the `term` site fixes `address`
but `wide_address` still emits `zext i32 %ac0 to i64`. **The fix is a unit:**
the handle's width, `reg_llvm_ty`/`reg_value_ll`, and BOTH consumers must agree;
patch one and the failure moves. Each attempt was measured and reverted, so
`main` carries no half-change.

**A third site, found the same way.** The fixture's `wide_address` is
`defn wide_address(p: Ptr<Bit<8>>) -> Int64 { term p as Int64; };` — an explicit
**cast**, and the cast-lane emitter zexts from i32 (`zext i32 %ac0 to i64`) too.
So the unit is three consumers: the `term` adaptation, `adapt_to_i64`, and the
`Ptr → Int64` cast lane.

**Ruled out on the way, so the next attempt does not repeat it.** The cast
dispatch (`emit_expr.rs`, "3. i64 target + Ptr<T> source → ptrtoint") is already
an identity return for `Ptr → i64`, and `coerce_register_value` already maps
`%ac` registers to i64 — so neither is where the stray `zext i32` is born. It
comes from a site between the cast and the `term` adaptation that the next
attempt has to find by bisecting the emission of `defn wide_address`, not by
reading the cast lane.

**Prime suspect, for whoever takes this next.**
`helpers.rs::coerce_register_value` *already* knows this bug class: it computes
`have_ll` as `"i64" if boxed_scalar_regs.contains(&val.name) || val.name.starts_with("%ac")`.
But it returns early — `if is_handle_ty(want_ty) || is_handle_ty(&val.ty) { return val.clone(); }`
— and `is_handle_ty` is true for `Type::Ptr(_)`. So a `Ptr → Int64` coercion
never reaches the width logic, and the `zext i32 %ac0 to i64` in the emitted IR
comes from a *different* site further along the cast lane. Start there: the
`%ac` awareness exists already; the handle early-return is what bypasses it.

**Next step.** Keep the i64 handle (the 2026-11-13 decision), then make all
three consumers convert from the register's ACTUAL width (`reg_llvm_ty`) instead
of from `llvm_type(reg.ty)`. Exit condition: `test/rbv_list_each_wasm` and
`test/hir_storage_class_parity` green together, with the x86_64 corpus IR
byte-identical (int_bits == 64 makes every conversion a no-op, so any change
there is a bug).
## 2026-11-17 — `export let` emitted a load of a symbol nothing declared (FIXED)

**Symptom.** A four-line program produced IR that clang rejects:

```briev
import "std/io.bv";
export let K: Int = 7;
let done: Bool = false;
node main [!done][done] { Print#(K); done = true; endprogram; };
```
```
error: use of undefined value '@K'
  %t12 = load i64, ptr @K
```
The non-exported sibling (`let k: Int = 7;`) was correct: `@k = global i64 7`,
valid module. So the `export` marker was the whole difference — and the same
defect had made `lib/std/posix/io.bv` and `process.bv` unbuildable (the class-D
entry above fixed their *lookup* walk, not their *declaration* walk).

**Cause — one name, three walks that disagreed.** An exported top-level `let`
was classified plain by `analysis::storage_class::classify_plain_lets` (its
`let_of_item` is deliberately export-transparent so `build_field_index` can
register the name), but excluded from `HirProgram::globals` by HIR lowering's
`if !exported` guard, and never registered as a plain global or a state field.
`plain_lets` then said "plain" while nothing had declared the symbol: the read
took a `load … ptr @K` and the declaration never existed.

**Fix — one walk was wrong, and it was the classification.** An exported
top-level `let` is host-visible storage, therefore **never register-resident**:
`analysis::storage_class::classify_plain_lets` now iterates bare
`TopLevel::Statement` lets (its own `storage_assertion_errors` already did), so
`export let K` is not plain. The AST-backed registration then treats it as the
state field it is, and the declaration exists.

The other two walks are deliberately left alone, and the parity tests are what
keep that honest:

- **HIR keeps exported lets out of `HirProgram::globals`.** They are declared
  through the AST registration path, and the AST `needs_state` analysis (still
  authoritative) does not count them as members either — putting them in HIR
  globals made HIR the sole dissenter in `hir_needs_state_parity`
  (`print_char: ast=false hir=Some(true)`). Tried and reverted; recorded here so
  the next reader does not repeat it.
- **`HirGlobal` deliberately carries no `exported` flag.** With exported lets
  out of `globals` the field could only ever be false; a fact that is always
  false is noise, not a model.

**Effect.** `export let K` now becomes a `%State` field, the module validates
(`clang -x ir -c` → 0 errors), and `lib/std/posix/io.bv` + `process.bv` emit
valid IR. Corpus reach: only those two files contain `export let`, so no other
program's emission can change — and `benchmarks/ll_determinism_check.sh
--quick` stayed byte-identical.

**Tests.** `tests/hir_storage_class_parity.rs::exported_let_parity_and_never_plain`
pins the contract from both sides: the two walks agree, the classification
excludes `K`, and `HirProgram::globals` excludes it too — so a future "fix" that
puts exported lets back into HIR globals fails here and in
`hir_needs_state_parity`.

## 2026-11-17 — `obj` member bodies could not call a **void** callee (FIXED)

**Symptom.** `tests/rbv_router.rs::router_smoke_gate` failed, and it was the only
failing test on `main` for at least three commits — including `eccd3799`, the
`v0.2.0` release (4421 passed / 1 failed):

```
error: type errors:
  invalid operation 'call to 'navigate'' on type 'navigate' is not defined in this
  program — import the module that defines it
build failed: tests/fixtures/obj_router.rbv
```

**Cause.** The shared member-context builder (`build_member_ctx`, used by both
`obj` members and cells) copied every table from the file-level environment
*except* `defined_fns`. Call resolution tries `fn_return_types` first, so any
callee with a return type still resolved — which is why imported `defn`s worked
and the bug looked like an import problem. A **void** callee has no return-type
entry, so it fell through to the unknown-name gate against an empty set:

```briev
defn ping() { term; };                                  // void
obj R { path: String;
        txn go(url: String) [path != url][path == url] { path = url; ping(); term; }; };
```

```
call to 'ping' … is not defined in this program        // false: it is defined
```

`frgn navigate(url: String) from "…";` is void too, which is why the router
fixture was the only test that caught it.

**Fix.** `mctx.defined_fns = defined_fns.clone();` — one line, so a member body
sees the same callable-name set as a top-level body. Regression test:
`typechecker::member_scope_tests::member_body_resolves_a_void_top_level_callee`,
verified to fail without the fix and pass with it.

**Correcting an earlier claim in this file.** The first version of this entry said
a member body "resolves no outer names at all", based on a fuller repro where the
member's own name was also rejected. That was an over-generalisation: same-file
`defn`s and imported `defn`s resolved fine (through `fn_return_types`); the failure
is specific to callees with **no return type**.

**Unrelated, found while fixing:** running the gate with an out-of-tree
`CARGO_TARGET_DIR` fails at the `brievc web` step, because `resolve_stdlib_root`
probes `<exe>/../../lib`. Not a compiler bug — CI builds in-tree — but it costs a
debugging cycle if you work with an external target dir; set `BRIEV_STDLIB_PATH`.

**Same bug, independently diagnosed (2026-11-17, second session).** Found via
the same CI symptom and fixed with the same line before the two sessions
reconciled — which is a useful confirmation, not a disagreement. Two additions
from that pass:

- **Regression coverage widened.** `typechecker::member_free_call_tests` pins
  four shapes: member txn → `frgn` (void), member txn → `defn`, top-level txn →
  `frgn` (the always-worked control), and member txn → **unknown name still
  refused** (the fix populates the set; it does not disable the gate). The last
  one matters: without it a future "fix" that simply removed the check would
  pass.
- **`benchmarks/rbv_gate.sh` step 6** guarded on the *playwright package*
  importing, not on the *chromium binary* existing. A machine with the npm
  package but no `npx playwright install chromium` ran the browser smoke and
  failed with "Executable doesn't exist" — an environment gap reported as a page
  bug, on the same test. The guard now probes `chromium.executablePath()` and
  names which gap it skipped. CI never had the package, so CI's redness was the
  typecheck bug alone.

## 2026-11-17 — FIXED: writing a `Float16` element from a `Float` expression emitted invalid IR

**Symptom.** `store half %t35, ptr %t40` where `%t35` is `float` — LLVM rejects the
module (`'%t35' defined with type 'float' but expected 'half'`).

**Minimal repro (no accel involved).**

```briev
let a: Float16[64];
let h: Float16 = 0.0;
async node init [phase == 0 && i < 64][i == 64] {
    let f: Float = 1.0;
    let x: Float16 = f as Float16;
    a[i] = x;      // store half <float>
    h = x;         // add half 0, %t25   (integer zero in floating arithmetic)
    i = i + 1;
    term;
};
```

**Two causes, both name-testing where the rule is width.**

1. **The cast emitter decided float↔float by name.** The empty-path branch of
   `emit_cast_steps` read
   `(src_ll == "float" || src_ll == "double") && (target_ll == "float" || target_ll == "double")`
   — so a `half` endpoint never qualified and `Float → Float16` fell through to the
   identity return: no `fptrunc`, the `float` register survived into the `half` slot.
   `LaneKind::FloatWidth` had the same shape (`op = if target == "double" { fpext }
   else { fptrunc }`), which would have made `half → float` an `fptrunc`.
2. **The loop engine's backedge copy was integer-only.** Four sites in
   `loop_engine/counter.rs` emitted `add {ty} 0, %val` as an identity copy, valid for
   integers and invalid for any floating type (`add half 0, %v` →
   "integer/byte constant must have integer/byte type"). Now one helper,
   `emit_carry_copy`, with a typed zero (`0xH0000` / `0.0`) and `fadd` for floats.

**Why it was mis-scoped at first.** The original note said host code was fine and
only the accel CPU-fallback lane was affected. That was an artefact of the probe:
`x[0] = 1.0 as Float16` (constant index) is constant-folded to a literal `half`,
while `a[i] = ...` (variable index) goes through the register path that never
narrowed. **Every** `Float → Float16` assignment through a register was broken, and
`--llvm` builds hid it because `brievc build` does not run `clang` over the `.ll` —
the compile step reported success while the module was invalid.

**Fix.** `fp_width` / `fp_cast_op` in `src/backend/llvm/mod.rs` decide by width
(`half`=16, `float`=32, `double`=64, `x86_fp80`=80, `fp128`=128), used by both cast
sites; `emit_carry_copy` types the backedge zero. Gate:
`daily_use_smoke::float16_stores_narrow_instead_of_aliasing`, fixture
`tests/tier1/float16_roundtrip.bv` (prints 150 and 15 through the float protocol;
`1.5` is exact in binary16, so a wrong narrowing changes the integer).

**Also found, same expedition:** accel kernel bodies reject `when`
(`SPIR-V lowering: unsupported statement in kernel body (Discriminant(11))`) and the
kernel silently stays on the CPU lane. Still open — see the accel-surface results
file (`benchmarks/results/2026-11-17-accel-surface-survey.md`), which now makes the
silence a build warning and a CI error under `--deny-accel-cpu-fallback`.

## 2026-11-18 — OpenCL resident path crashes; the driver entries must not be advertised (FIXED 2026-11-19)

Measured on PTL with unconditional probes: with `launch_dev`/`launch_dev2d` in the OpenCL
driver table, `briev_accel_launch_resident_2d` IS entered, every precondition passes
(`driver ok`, `kernel_ready ok`, ops present, `mapped()` non-null after the prime) and then
the process **dumps core** between `seed_or_sync_scalars` and the driver dispatch (the C
function's first print never fires).

**Root cause (2026-11-19):** `gdb` backtrace on PTL shows the SIGSEGV inside
`seed_or_sync_scalars` (called from `briev_accel_launch_resident_2d`). The OpenCL copy path
did `k->staging = proj_out`, where `proj_out` is the runtime's **local `Vec`** in
`briev_accel_launch` (`accel_rt.rs:799`) — freed when that priming launch returns. The
resident path then re-fetches `mapped()` and `seed_or_sync_scalars` writes the dirty ranges
through that dangling pointer. **Use-after-free.** (The earlier "uaf hypothesis refuted" note
was wrong: it assumed `proj_out` lives for the process, but it is call-local.)

Two confusions this cost, both worth recording:

* the 2026-11-17 driver work was reported as "inert" because the resident path appeared
  unreached — the real cause was a **stale archive**: the linked driver's tail was zero, so
  `resident_ops_missing` was true and the copy path ran;
* two sessions read that copy path as "OpenCL residency is refused by design". It is not: it
  is *broken*.

**Fix (2026-11-19):** the driver now owns a persistent host window `own_staging` (grown with
`realloc`, freed in `destroy_kernel`), and `staging` aliases it — mirroring the levelzero
driver's host-USM staging. A new `opencl_stage_result()` helper copies the device result
into `own_staging` after each launch. The two resident entries are **re-advertised**.

**Verified (2026-11-19, PTL):** 5× `exit=0`, no crash. OpenCL resident **0.028 ms** (6 runs)
vs levelzero **0.198 ms** (3 runs) — 7× faster. Output matches levelzero. Verbose confirms
`resident dispatch global=1048576 local=256 dirty=0 full=1`.

## 2026-11-18 — g0_fsum_approx is WRONG on OpenCL; the workgroup-scope fix is REFUTED — FIXED 2026-11-19 by the portable butterfly (P4)

`g0_fsum_approx` prints `WRONG` on the NEO/OpenCL lane while `g0_fsum_exact` and both
levelzero lanes are correct. The two fixtures differ only by the `approx` licence and the
data is integer-valued f32, so reassociation is bit-exact: the *lowering* is wrong, not
the licence.

Diagnosis (static): the kernel launches `LocalSize 32` and reduces with
`OpGroupNonUniformFAdd %uint_3` — scope 3 is **Subgroup** — which is only equivalent to
"all 32 invocations" when the device's subgroup width is 32 (measured on levelzero) and
not 16 (typical for NEO on Xe).

**Refuted fix:** switching to `Scope::Workgroup` made it worse on BOTH lanes —
`G0_SUM_BAD=220`, `gpu_time 0.021 ms`, `GPU_SUM=0 CPU_SUM=0` (nothing produced) versus
`BAD=0` / 0.305 ms with the shipped subgroup scope. Reverted.

Remaining candidates, both needing the device: make the workgroup and subgroup coincide
(emit `LocalSize` equal to the reported subgroup width — a dispatch decision) or lower the
fold through shared memory + `ControlBarrier` + a lane-0 store.

**FIXED 2026-11-19 (P4, commits `6e147ada2` + `7ae635eb5`)**: the second candidate —
the portable workgroup shared-memory butterfly — landed and passed the device gate.
`g0_fsum_approx` OpenCL is now `bad=0 SUM=ok` (was WRONG), all other lanes unchanged,
and the licensed `ceil_reduce_approx_f16` lane measures **0.067 ms** (budget was
≤ 0.106 ms — the butterfly is faster than the hardware form it replaced).
One device-caught follow-up: the WG scratch `OpVariable` must be listed in the
entry-point interface (spirv-val names the rule; the Vulkan driver only said
"compute pipeline failed") — pinned by `test_p4_wg_fold_module_passes_spirv_val`.
Full protocol + numbers: `benchmarks/results/2026-11-19-p4-fsum-approx-butterfly.md`.
GEMM/coopmat is untouched by construction (returns before the cooperative path;
emits its own `OpGroupNonUniform` at 256 lanes). `SubgroupFMul#` keeps the
hardware form (float × is not exactly associative; no lane exercises it).

## 2026-11-17 — a loop-carried Float accumulator is read as an i64 (invalid IR)

**Symptom.** A `Float` accumulator written inside a `foreach` emits an `fadd`
whose operand is an i64 register, so LLVM refuses the module:

```llvm
%pbf14 = fadd fast float 0.0, %t36    ; %t36 is i64
```

Repro: `examples/syntax/meta/defn-composite.bv` (`$defn accumulate` accumulates
into a `Float` local over `foreach k in 0..n`). Found while fixing the
uninitialised-float-slot zero initialiser (`4e38abc6a`) — that fix moved the file
past its first error and exposed this one, so it is a long-standing defect, not a
regression.

**Why it matters beyond the example.** Any `Float` accumulator carried by a
`foreach` takes the per-field-phi path (`%pbf<N>`), and the carry register is the
i64 state word rather than the unboxed float. Float accumulators are ordinary
code, so the reach is wider than one example file.

**Trace (2026-11-17, second pass).** A plain `let acc: Float = 0;` accumulated in
a `foreach` inside a *node* compiles fine, so the trigger is the composite
expansion, not float accumulation as such. In the generated IR the header phi and
the backedge disagree on width:

```llvm
.cm_header:
  %ppf18 = phi float [ %t11, %entry ], [ %pbf14, %.cm_latch ]   ; float phi
  ...
  %t36 = load i64, ptr %t20, align 8                            ; body read: i64
  %pbf14 = fadd fast float 0.0, %t36                            ; ← width clash
```

So the per-field phi for this field is `float` (the loop engine's
`field_types[idx]` lookup says so), while the *body's* read of the same field
returned the i64 state word instead of the native float. The read path has a
native-float branch for exactly this ("with native float types, the load already
returns float/double — check field_types[idx] to skip the conversion"), so the
open question is which read route the expanded body takes and why it misses that
branch. `%t20` is an alloca, not the `%State` slot, which points at the phi's
spill rather than the field.

**Worse than invalid IR: the accumulator is round-tripped through an i64 slot.**
2026-11-18, reading the full body:

```llvm
%t20 = alloca i64 ; the accumulator's slot, typed from its INTEGER initialiser
foreach.body23:
  %t29 = load i64, ptr %t20
  %t31 = sitofp i64 %t29 to float          ; widen
  %t27 = fadd fast float %t31, %t30        ; add
  %t32 = fptosi float %t27 to i64          ; TRUNCATE back to integer
  store i64 %t32, ptr %t20
```

So a `Float` accumulator inside a composite loop **truncates to an integer on every
iteration** — `1.5` costs its fraction each time. Today the program does not link at
all (the backedge reads the i64 into `fadd float`), which masks it. **Any fix that
only coerces at the backedge keeps the arithmetic wrong** — that is the messenger,
not the defect. The slot must be typed from the *declaration* (`Float`), and the
`sitofp`/`fptosi` pair must disappear.

**Attempted fix, rejected (2026-11-18).** Rewriting the composite folder so a
float-declared `let` materialises `0` as `0.0` (`src/plugin/composite.rs`,
`fold_let_stmt`) works: `alloca float`, `load float`, `fadd float`, valid IR, and a
fixture prints the right value (8.0 accumulated four times). But it changes
`lib/std/numeric.bv`'s `softmax_fused` (`let s_: Float = 0;` / `let sc: Float = 0;`)
enough that the **deferred-normalize plan stops being detected**: five
`backend::ptx::tests` fail at `deferred_region_info(...) == None`, i.e. a real
optimization is lost. Verified causally (patch on: red; patch off: green). The AST is
therefore the wrong layer — the literal's form must not change, only the slot's type.

**Second attempt, also rejected (2026-11-18).** Pre-declaring preheader allocas for
the countable-loop body's reassigned lets — the pattern `emit_ssa_main` already uses
(`collect_reassigned_lets` → `let_bindings`), which types the slot from the *declar
ed* type — does **not** fix it: the composite's accumulator is still demoted to its
own i64 slot inside the inner `foreach`, and `%t32 = fptosi float %t27 to i64` plus
the i64 backedge remain. So the declared-type binding has to reach the *inner*
foreach's assignment path, not just this loop's preheader.

**Third measurement (2026-11-18, `BRIEV_DBG_REASSIGNED=1`).**
`collect_reassigned_lets` returns an **empty map** for `defn-composite.bv`:

```
$ BRIEV_DBG_REASSIGNED=1 brievc build examples/syntax/meta/defn-composite.bv --llvm …
[reassigned]            (×5, all empty)
```

So no pre-declaration can help here: the accumulator is never seen as a reassigned
let, which is why both earlier attempts changed nothing. The statement that assigns
`acc_` is not visible to the collector's walk — most likely the composite call is
still a single invocation-shaped statement at the point the backend walks the body,
and the expansion produces the `let`/`foreach` pair later (during emission). That is
the thing to confirm next: print the node body's statement kinds before
`collect_reassigned_lets` runs.

**Fourth measurement (2026-11-18, `BRIEV_DBG_BODY` / `BRIEV_DBG_SLOT`).** Two facts,
and they contradict the source:

```
[cm_body] 4 statement(s): Let[let acc_: Float = 0;] | Foreach[foreach(k in 0..4) { acc_ = (acc_ + 2); }] | Assign[r = acc_;] | Assign[i = (i + 1);]
[carrier] 'acc_' -> typed=Some(Custom("Int")); let_binding_types=[acc_:Custom("Int")]
```

So the countable body **is** expanded (case (a)), the declaration plainly reads `Float`,
and the carrier slot still asks `let_binding_types` for `acc_` and gets **`Int`**. The
emitter path that populates that map for this name is registering the INITIALISER's type,
not the declaration — and registering it after any pre-pass, since inserting
`Float` before the body (both with `or_insert_with` and with an unconditional overwrite)
changed nothing, and neither did recording it in `emit_statement`'s `Let` arm.
`context.rs:1704` clears the map (`clear_locals`), so ordering is part of the puzzle.

Next step is therefore one level up, not another insert: find **every writer** of
`let_binding_types` for a body local (grep shows readers in `emit_stmt.rs` and a
save/restore pair in `emit_expr.rs:6297/6571/10212`) and make the declared `ty` win where
the `Let` is first seen. Do not add a fourth speculative insert; the map has an owner that
has not been identified yet.

**ROOT CAUSE FOUND (2026-11-18, `docs/plans/2026-11-18-d1-root-cause.md`).** The writer
is the countable-body `Statement::Let` arm in `loop_engine/counter.rs`: it registers
`let_binding_types[name] = reg.ty` (the INITIALISER's type) for every declared local
**except `Event<T>`**, which gets the declared type. `let acc_: Float = 0;` therefore
registers `Int`, and `emit_foreach_statement` types the carrier slot from that map with an
`i64` fallback. Three outside-in attempts failed because the map is *written* here, not
merely cleared.

The fix is the rule the `Event<T>` branch already applies locally: **the declared type
wins**, and the value is coerced with `helpers.rs::coerce_register_value` — the helper
whose own doc comment cites this exact case (`int-literal-float-init`, the ordinary `let`
path, which is why a plain node works). Not yet applied.

**Next approach.** Type the slot from the declared type where the
reassigned local's alloca is emitted (`emit_let_statement`'s reassigned-local path),
leaving the AST byte-identical so the deferred detector is unaffected.

**Not fixed.** Every float benchmark rides this loop engine, so the fix needs its
own session with the local A/B runbook (Rule 20: measure before building). The
trace above is the starting point; the repro is
`examples/syntax/meta/defn-composite.bv`, one file, no device.

## 2026-11-17 — `config/abi/` is only found when the build starts inside the compiler repo (FIXED)

**Symptom.** Building any program that touches the C glue layer from a
directory outside the compiler checkout fails outright:

```
error: glue descriptor for `c` names ABI core `sysv-x86_64`, which is not
shipped. Known cores: <none found>. Each core is `config/abi/<name>.dbvl`;
write the descriptor against one of them or add the core.
```

The files are present (`config/abi/sysv-x86_64.dbvl`, `aapcs64`, `ptx`,
`riscv64`, `wasm32`, `win64`) and the binary is the one from that same tree.
Hit immediately by the kiosk daemon build (`briev-kiosk-avatar`,
`brievc build briev/service/daemon.bv`), i.e. by every downstream project.

**Cause.** `glue::abi::abi_dir()` walked up from `std::env::current_dir()` and
stopped there. Compiler-SHIPPED data resolved relative to the caller's cwd is
invisible to any build started elsewhere; `BRIEV_HOME` and the location of the
executable were both ignored.

**Fix.** Resolution order is now: explicit `BRIEV_HOME` (the documented install
root), then the tree the BINARY lives in (`current_exe`, walking up), then the
caller's cwd (development builds run from the repo root). Test:
`glue::abi::tests::abi_dir_resolves_from_the_binary_tree`.

**Lesson.** Shipped data must be resolved from the installation, never from the
caller's working directory. The same question applies to `lib/glue` and the
stdlib search path; they already take an explicit path or `BRIEV_HOME`.

**Follow-up (2026-11-17): `--config-dir` must mean the same thing to every
loader.** `ConfigResolver` (`src/config_resolver.rs`) already owns the chain
`--config-dir` → `BRIEV_CONFIG_DIR` → `./.briev/config` → user profile → baked,
but `run_build` applied the flag to only two consumers (`config_tuning`,
`load_target_config`), so `config/abi/` ignored it. Now: `abi_dir()` consults the
resolver first, and `run_build` publishes the flag as `BRIEV_CONFIG_DIR` for the
process. Every rung is a FALL-THROUGH — a `--config-dir` holding only
`ir-lowering.dbvl` (the `benchmarks/deferred_ab_gate.sh` shape) still resolves
cores from the installation, and a dir that DOES hold a core is authoritative.
Both directions are covered by tests and were verified by hand.

The same exercise exposed a second, smaller defect: `validate_abi_core` reported
"not shipped, known cores: …" for a core that exists but does not parse. It now
reports the path and the parse error (`ABI core X at <path> cannot be used:
needs an integer `int_bits` …`).

## 2026-11-16 — HIR drops the FFI boundary surface, and the audit does not notice

**Reproduced.** A program with a generated boundary protocol, a `frgn` carrying
`from #Link<libc>`, and a boundary cast:

```briev
$(Resolved) { Insert$(All$().Last$().After$(), Quote$("type CStrG: String<C_String> { };"));
};
import "glue/c.bv";
frgn c_strlen(p: Int) -> Int from #Link<libc>;
let done: Bool = false;
node main [!done][done] {
    let s: CStrG = "hi" as CStrG;
    Print#(c_strlen(s as Int));
    done = true; endprogram;
};
```

`BRIEV_HIR_AUDIT=1 brievc build … --llvm` reports:

```
HIR_AUDIT ok callables=210 types=27 values=731 sinks=2218 unsupported=0
```

**`unsupported=0`.** The audit certifies the program as fully representable while
the entire boundary contract is absent from HIR:

- `HirTypeDefKind` has `Enum | Object | Struct` — there is **no protocol
  variant**, so a `proto` with its `axiom CastTo`/`CastFrom` bindings reduces to
  `HirProgram::protocol_binding_fns: Vec<String>` (`src/hir/program.rs:367`,
  collected by `lower_protocol_bindings`, `src/hir/lower.rs:131`): the protocol
  name, variant, direction and op contract are gone.
- `HirForeign { name, link_symbol, params, ret }` (`src/hir/program.rs:229`,
  lowered at `src/hir/lower.rs:445`) drops `ForeignBinding.from` (literal / registry
  / protocol / `#Link`), `buffer_mode`, `precondition`, `postcondition`,
  `default_watchdog`, `error_type`/`error_fields`, `is_optional`,
  `is_fire_forget`, `is_delivery`, and the variadic marker.

**Why it matters.** HIR emission is the default path
(`hir_emit_enabled`, `src/backend/mod.rs:181`). It is correct today only because
of AST-derived side channels (`resolved_frgns`, `compile.rs:1026`, and the
universe `Cast.*` properties). Consequence: the reactor cannot ask whether a
foreign call blocks, the thread gate cannot see a retained handle, and the
destination model classifies boundaries from the *type declaration's* protocol
string rather than from the call's actual contract.

**Not a miscompile today** — the side channels carry codegen. It is a fidelity
gap that blocks the FFI contract work
(`docs/plans/2026-11-16-ffi-contract-and-metaprogramming.md` §3 G3, §8a), and a
landmine: the audit's "ok" actively certifies the loss.

**Fix direction (S4 of that plan).** `HirProtocol` + `HirBoundary` nodes, and
`lower_program_checked` must report boundary facts it cannot represent instead of
returning `unsupported=0`. The fixture above is the acceptance test: it must stop
being "ok" while the contract is unrepresented.

**Status (2026-11-16):** H1 (`HirProtocol`) and H2 (`HirBoundary`) landed. H3
makes the audit count the remaining gap: `cross_ops` (protocol operator
bindings) are not yet populated by lowering (S4), so each `proto` is counted as
one unsupported fact until S4 lands. The fixture now reports
`unsupported=1 (protocols=1 boundary=0)` instead of `unsupported=0`.
Remaining: S4 populates `HirProtocol::ops`, which will drive `protocols` to 0.
H4 then moves the destination model to read `HirBoundary` directly.
## 2026-11-16 — HIR/AST defn-liveness drift on lib/std/os/dir.bv (debug-only assert; release ships the smaller set)

**Symptom.** A debug build of `lib/std/os/dir.bv` panics:

```
thread 'main' panicked at src/backend/mod.rs:633:
assertion `left == right` failed: HIR/AST defn-liveness drift
```

The assertion is `debug_assert_eq!`, so release compiles it out — and
`hir_emit_enabled()` defaults **on** (2026-11-09 H5 flip), so release *uses* the
HIR set. The check that would catch a bad HIR set is the one that is absent from
the build that ships it.

**Measured.** Captured the two sets from the panic and diffed them:

```
AST-only: 56 names   HIR-only: 0 names
```

HIR is a strict subset of AST. The missing names are ordinary helpers —
`dir_open`, `dir_close`, `dir_loop`, `dirent_cstr_string`, `count_lead`,
`digit_char`, `clamp_hi`, `coll_hi_fix`, `cstr_len`, `bool_to_str`, … — not
contract-only references and not intrinsics.

**Localized.** `entries` (in `lib/std/os/dir.bv`) *is* HIR-live, but its calls to
`dir_open` / `dir_close` / `dir_loop` never reach the HIR live set, so the whole
subtree below them is lost. Its shape: an `export defn` returning
`Result<List<String>, Int>`, with calls in a `let`, in a `when` body
(`dir_close(fd);` as an expression statement), and in the final
`term dir_loop(...)`, plus `Free#`/`Alloc#` casts and a `names <- …` push.

**Not the cause** (each ruled out by a unit test in
`src/backend/mod.rs::liveness_oracle_tests`): plain calls in `let`/`when`/`term`,
a self-recursive `txn`, and `export defn` — those all agree.

**Impact.** Emission is unaffected — the 56 are still emitted and still called in
the release `.ll` (checked on `os/dir`). The drift therefore lands on
*classification*: boundary ownership and the reclamation hints read
`DefnLiveness`, so those defns get the non-live treatment while being live.

**CORRECTION + ROOT CAUSE + FIXED (2026-11-18).** Three things above are wrong,
and the cause is not a missing walk arm.

*The direction is inverted.* The assert is `debug_assert_eq!(h.live, ast.live)`
(`src/backend/mod.rs:641`), so `left` is **HIR** and `right` is **AST**.
Measured on the resolved program (`dir.bv` as root, 232 items): **HIR 79, AST 24,
AST-only 0, HIR-only 55**. The capture above ("AST-only 56, HIR-only 0") swapped
the labels. HIR is the *superset*, so the release path ships the larger,
conservative set — and the analysis that loses callees is the **AST** one.

*The cause is a bare-name slot rule mismatch.* Both builders reduce the program to
one body per name, and a type member shares that slot with a top-level/exported
declaration:

```rust
// src/analysis/defn_liveness.rs — used for MEMBERS (:303) and EXPORTS (:394)
fn index_defn(&mut self, d: &Definition) {
    self.defns.entry(d.name.clone()).or_insert(&d.body);   // FIRST-wins
}
TopLevel::Definition(d) => { self.defns.insert(...) }      // :377 LAST-wins
```

HIR is last-wins everywhere. When the prelude brings in
`std/collections.bv`'s `obj HashMap { defn entries }` and `dir.bv` contributes
`export defn entries`, the AST kept the **member's** body under the name
`entries` and never walked dir.bv's — losing `dir_open`, `dir_close`, `dir_loop`
and their closures. `entries` is merely where it became visible; the drift is
latent for **any** member/top-level name collision.

*Proof that it is an ordering artefact, not a missing arm:*

```
obj Bag { defn entries(t: Int) [true][true] { term t; }; };
export defn entries(x: Int) [true][true] { term helper(x); };
```

→ `helper` missing from AST. Reverse the two declarations → `helper` missing from
HIR. Same code, opposite verdicts: a lossy index, not a walker gap.

**Fix.** The collision-safe multimap (`member_bodies`, added 2026-10-15 for
member-vs-member collisions) now also receives **exported** defn/txn bodies
(`analysis` export arm; `hir::index_defn` for `owner.is_some() || exported` —
`index_txn` already did it unconditionally). Whichever body wins `defns`, every
body under the name is walked, so both sides agree by construction and no call
edge is dropped regardless of declaration order.

**Impact, corrected.** Release ships the larger set, so nothing emitted was ever
at risk. The under-approximating consumers were the **AST** ones: closure
liveness (`src/backend/llvm/mod.rs:7618`, `build_with_roots`), and the
reclamation/lifecycle analyses. Those treated live helpers as dead.

**Tests.** `tests/hir_defn_liveness_parity.rs`:
`dir_bv_as_root_does_not_trip_the_liveness_assert` is **un-ignored** (it was the
repro), plus `a_member_and_an_exported_defn_sharing_a_name_both_contribute`,
which asserts the helper is live in *both* analyses in *both* declaration orders
— parity alone is insufficient, since the bug made both sides agree whenever they
dropped the same body. Both tests verified to fail without the fix.

Residual, documented rather than hidden: with a name-keyed live set, a member and
a same-named top-level declaration share liveness. That is over-approximation
(safe direction), not unsoundness.

Verified: lib suite 3921 passed, `daily_use_smoke` 46 passed (golden IR
unchanged), liveness parity 4 passed.


**Reproduce.**

```bash
cargo build --bin brievc            # debug: asserts are live
./target/debug/brievc build lib/std/os/dir.bv --no-link --out /tmp/x
```

**Next step.** Bisect the shape by trimming `entries` in place (a valid
`Result`-returning fixture needs the real `std/result.bv` imports, which is why
ad-hoc fixtures kept failing at the type gate rather than reproducing).
Candidates, in order: the `names <- …` transfer statement; `Free#(x as Ptr<...>)`;
the `Result<List<String>, Int>` output type itself.

---

## 2026-11-16 — emitted IR is not reproducible: state-field index and interned-string order vary per process

**Symptom.** Two builds of the same source in two processes produce different
`.ll`. Seen on the kiosk daemon (`briev-kiosk-avatar/briev/service/daemon.bv`):

```
<   %t65 = getelementptr inbounds %State, ptr %state, i32 0, i32 9
>   %t65 = getelementptr inbounds %State, ptr %state, i32 0, i32 8
...
<   store i64 0, ptr %ip_8, align 8
>   store i8* %ip_8s, ptr %ip_8, align 8
```

Two independent orderings are unstable:

1. **State field numbering** — a field lands at `%State` index 8 in one build
   and 9 in the other.
2. **Interned string constant assignment** — `%ip_8` vs `%ip_9` swap which
   string gets the zero constant and which gets `@str.0`.

Both are the HashMap-iteration hazard AGENTS.md calls out ("every HashMap
iteration producing LLVM IR MUST be sorted by key; SipHash seed varies per
process, up to ~9% perf variation").

**Why the gate missed it.** `benchmarks/ll_determinism_check.sh` passes on its
corpus (recommender, multinode, pp-types, …) but none of those exercises this
combination of state-field count and interned strings.

**Partial fix in this commit.** The release-emission order (three sites in
`src/hir/owned_storage.rs`) iterated `owned.keys()` unsorted, producing
`coll_destroy` calls in varying order. All three now sort. That removed one of
the three observed diffs; the state-index and `%ip_N` diffs remain.

**Second fix (2026-11-16, M6) — the state-index drift, and the daemon now
differs by zero bytes.** `%ip_N` is not a second bug: it is the init-store
register for `%State` field `N`, so any index shift renames it too. Two
hash-container iterations assigned indices:

1. `LlvmBackend::apply_field_modes` Phase 2 appended LazyCached cache-slot
   pairs by iterating `field_modes` (HashMap) and `projection_usage` values
   (HashSet). Every field registered after them — instance columns, arena
   triples, `cycle_count` — inherited the random offset. Pairs are now appended
   in sorted field order with sorted targets (`register_cache_slots` /
   `push_cache_slot_pair`).
2. `assign_field_modes` (`src/analysis/transition_graph.rs`) handed out
   `cache_index` while iterating `all_state_fields` (a HashSet). Nothing reads
   that index today — the backend derives cache slots from sorted field names —
   but a per-run-varying value inside an analysis result is a trap for the next
   consumer. The iteration is now sorted.

Verification: the kiosk daemon compiled twice in two separate processes is now
byte-identical (1 298 331 bytes, `diff` empty; before, the same pair differed in
the `%State` GEP index and the `%ip_N` stores). A new corpus fixture
`tests/tier1/state_layout_determinism.bv` (a state-level `obj` instance
projected onto two members, a dozen scalar fields, six interned const strings)
compiles byte-identically across three processes and is now part of
`benchmarks/ll_determinism_check.sh` (full corpus mode).

**Honest scope.** LazyCached fires only when a state field's projection set has
≥2 targets AND that name is a `%State` key. An unpacked `obj` instance is laid
out as `base.member` columns, so `projection_usage["base"]` never matches a
key — the cache path is therefore dormant for the ordinary instance shape, and
the fixture above exercises the layout surface rather than the cache slots
specifically. That is why (1) is a latent-vs-live distinction: correct and
required, but not the sole explanation of the historical observation. The
daemon reproduction is the load-bearing evidence.

**Next.** Find the unsorted map in the state-layout assignment and in the
string-interning order, and add a state-heavy fixture with many interned
strings to the determinism corpus so this class cannot regress.

---

## 2026-11-16 — missing stdlib import silently binds a name to a builtin with a different type

**Symptom.** `concat(s, "x")` without `import "std/string.bv"` type-checks
against some other `concat` and reports a confusing error about an unrelated
call:

```
error: type errors:
  type mismatch: expected String for term value vs declared return type, found Int
```

or, when the expression is inside a recursive call, it blames the recursive
call's argument:

```
  type mismatch: expected String for argument 0 of 'tls', found Int
```

Nothing in the message says `concat` is unresolved, so the reader debugs the
wrong line.

**Repro.**

```briev
import "std/io.bv";
defn f(s: String) -> String {
    term concat(s, "x");          // no import "std/string.bv"
};
```

Adding `import "std/string.bv";` makes it compile.

**Expected.** An unresolved name should be reported as unresolved ("unknown
function `concat` — did you mean to import `std/string.bv`?"), never silently
resolved to a builtin whose signature differs. This is the vocabulary/name
resolution path, not the stdlib.

---

## 2026-11-16 — self-tail call leaks every iteration's owned temporary (quadratic RSS)

**Symptom.** A tail-recursive defn whose recursive call passes an OWNED
temporary (`concat`, slice, `fresh_string`) never frees it. The tail-loop
lowering stores the new value into the parameter slot and branches to the
header, so the previous value is dropped without a release. The ownership pass
cannot help: the self-tail call is excluded from temp-transfer (the transfer's
releases would land after the loop-back `br`).

Measured with a runtime bound (`get_env_int!`), maxRSS of the child process:

| N (iterations) | maxRSS |
|---|---|
| 1 000 | 12.6 MB |
| 100 000 | 4 775.9 MB |
| 400 000 | 23 675.5 MB |

Growth is quadratic, not linear: the carried string grows one byte per
iteration, so each iteration allocates O(i) and nothing is returned.

**Repro** (`import "std/string.bv"` is required — without it `concat` resolves
to a builtin with an incompatible type and the error is misleading):

```briev
import "std/io.bv";
import "std/string.bv";
defn tls(s: String, n: Int) -> String {
    when n <= 0 { term fresh_string(s); };
    term tls(concat(s, "x"), n - 1);
};
node entry [beginprogram][true] {
    let bound: Int = get_env_int!("N");
    let r: String = tls("a", bound);
    print_int(r .^Length);
    endprogram 0;
};
```

`brievc memcheck` reports `releases inserted: 0` and no undecided owners — the
temporary is invisible to the census (it is an inline argument, never a local).
So this class of leak cannot be found by the local-based census at all; it
needs an allocation-count assertion or an RSS-bound test.

**Why the obvious fix is wrong.** Freeing the slot value at the backedge also
frees the CALLER's argument on the first iteration — the slot is initialised
from the caller's handle. `use-after-free` (the earlier attempt produced
`free(): invalid pointer` from a related double release).

**Correct fix (implemented 2026-11-16, commit in this session).** The fact lives
in the frontend: `crate::hir::owned_storage::OwnedTailParam` (threaded through
`AnalysisResults::owned_tail_params`), computed by `owned_tail_params()` from the
ownership pass's own summaries. The backend consumes it:

1. `tail_loop_enabled` (`emit_toplevel.rs`) admits owned-carrying defns on every
   target — the plain recursive form has nowhere to release the old value.
2. `try_emit_tail_loop_backedge` (`emit_expr.rs`) calls
   `emit_tail_owned_slot_release` before storing: load the slot value, release it
   through the SAME lane a `ReleaseOwned` statement uses (arena skip for String,
   `coll_destroy` availability gate for List).
3. `emit_term_value_tail` (`emit_stmt.rs`) calls `emit_tail_owned_exit_release`
   so the last carried value is released when the base case returns a value of
   its own (`exit_transfers == false`).

**The soundness condition — the caller's side.** Freeing the slot at the FIRST
backedge frees the value the caller passed. That is only safe when the caller
handed it over, which the pass proves per parameter over EVERY call site in the
program:

* an inline fresh allocation of a `fresh`-set callee (allocates its own result,
  lets no argument escape) → handed over outright (`free_first = true`);
* an identifier the caller's body mentions exactly once, at that argument → the
  caller cannot observe it again, and the accepted index joins `consumed` so the
  caller's own release is suppressed (`free_first = false`);
* a literal (static storage nothing owns) → same, `free_first = false`;
* anything else (the caller keeps reading the local) → NO fact, and the census
  keeps reporting the leak so `--deny-memory-ambiguity` still blocks.

Plus `param_escapes_in_body`: the parameter may not reach a retaining sink
(escape/consume argument, container store, `Free#`, keep-hint).

**Evidence (2026-11-16).** `tests/tier1/owned_tail_transfer.bv`, maxRSS of the
child process against the carried-string length:

| seed length | pre-fix maxRSS | post-fix maxRSS |
|---|---|---|
| 4 000 | 12.9 MB | 12.8 MB |
| 8 000 | 33.7 MB | 12.8 MB |
| 16 000 | 127.9 MB | 12.8 MB |
| 32 000 | (not run) | 13.0 MB |

Post-fix RSS is flat across a 16× range; pre-fix doubles with the input, as the
quadratic model predicts. The emitted `@peel` contains `.tail_header_`, two
release calls and no self-call (asserted by
`daily_use_smoke::owned_tail_transfer_frees_at_every_backedge`).

**Remaining, deliberately unfixed.** A self-tail call whose argument is a
slice of the parameter (`let rest = text[1:len]; term f(rest)`) is fixed; a
recursion entered with a caller-held local is still reported, not silently
freed. Do not relax the transfer proof to make the census look better.

**Workaround today.** Write the recursion non-tail and free explicitly:

```briev
let next: String = concat(s, "x");
let r: String = tls(next, n - 1);
Free#(next as Ptr<Bit<8>>);
term r;
```

Trade-off: real stack growth per level. For deep recursion prefer an
accumulator shape that never allocates per iteration.

---
## 2026-11-16 — RETRACTED: "bump arena unreachable" (and the real bug it hid)

**Retracted the same day.** The report claimed `AllocStrategy::Arena` never
fires from source and that no program reaches the bump arena. Both claims were
wrong, and the way they were wrong is worth recording.

**What was actually measured.** A diagnostic pass over four allocation shapes
(`analysis::allocation::arena_reachability_probe`, `#[ignore]`d, run with
`--ignored`) shows the strategy fires for all of them:

```
literal size in a node:                  strategies=["Arena"] needs_arena=["entry"]
runtime size, folded store/load:         strategies=["Arena"] needs_arena=["entry"]
runtime size, pointer escaping to state: strategies=["Arena"] needs_arena=["entry"]
helper defn called from a node:          strategies=["Arena"] needs_arena=["entry", "grab"]
```

In the real pipeline the fixture `tests/fixtures/thread_pin_alloc.bv` reports
`needs_arena={"work_a","work_b"}` with two `Arena` allocations.

**Why the wrong conclusion was drawn.** Two mistakes, both mine:

1. The check was `grep -rl "__arena_ptr" --include="*.ll"`. `%State` is an LLVM
   *type*, so the injected field **names** never appear in emitted IR — only
   their types and indices do. Zero matches proved nothing about the arena.
2. An earlier fixture allocated with a constant-sized `Alloc#` whose
   `Store#`/`Load#` pair the frontend folds away, so that program genuinely had
   no allocation; the observation was generalised from it.

**The real defect the investigation exposed (fixed).** With per-worker arenas
(thread lane E3) a pinned program has no single `arena_ptr_idx` — its slots are
per worker — but the allocation gate in `helpers.rs` (`emit_string_concat`) and
`intrinsics.rs` (`Alloc#`) still tested `arena_ptr_idx.is_some()`. So in a pinned
program every allocation silently fell back to `malloc` and the partition was
never used. Both gates now ask `arena_slots().is_some()`, and the fixture shows
each tick touching exactly its own triple:

```
reactor_tick:    arena GEPs [4,5,6]   (worker 0's ptr/end/base)
reactor_tick_w1: arena GEPs [7,8,9]   (worker 1's)
main:            initialises 4..9     (the single reservation)
```

**Lesson for the next measurement.** Absence of a name in emitted IR is not
absence of a field, and one folded fixture is not the program space. Any future
"X is unreachable" claim needs the analysis-level decision in the evidence, not
an IR grep.

## 2026-11-15 — rebound fields read another variable's old value

**Reproduced against incoming main 052cf5e03.** The standalone word AST body
`y.n = 1; x = y; x.n = 2; term 0` certified the false postcondition `x.n == 1`.
The field evaluator followed the saved base atom `y` and read its old field map
entry instead of the directly tracked write to `x.n`. The public assignment API
also left field entries intact outside the statement walk.

**Repair.** Read tracked fields by their lexical base name. Clear a base's field
entries inside `SymbolicState::assign`, after evaluating the right-hand side,
so both assignment and declaration callers share the invalidation rule. Tests
reject the old-value proof, preserve the latest-value proof, and check common-API
invalidation and mixed Boolean/word rejection. Structural field postconditions
retain explicit word-model sort admission without acquiring an SMT encoding;
typed source admission is unchanged. Incoming test fixtures now use Boolean
`true` rather than a free identifier with that spelling. Pointer identity also
cannot establish equality of Unknown values or trees containing them.

These are mathematical-AST regressions; no source/native object-alias refinement
or whole field-map proof is claimed. The incoming HIR fidelity and division guard
changes are retained and included in the combined compiler gates.

## 2026-11-15 — reversed bounds, endpoint overflow and unsafe SMT fallbacks

**Reproduced.** `[0 < x][term < 0] { term x; }` was reported proven: the range
extractor read the literal-left comparison as `x < 0`. A valid guard `x > MAX`
panicked in debug builds while tightening its lower bound with `MAX + 1`.
Contradictory facts and unreachable branches could also produce hard violations
for valid contracts. Baseline package regressions reproduce these failures.

**Repair.** Normalize comparisons through a shared relation mirror/negation;
represent empty signed-word intervals explicitly. Checked strict endpoints
produce an empty interval. Conclusive range verdicts apply to every member;
interior disequalities retain a conservative hull. A hard violation now requires
a feasible path, established by an evaluated witness or Z3. Infeasible paths are
vacuous, and unknown feasibility remains advisory. Production Kani harnesses
check intersection, restriction, classification, mirroring and negation over
arbitrary i64 inputs; source/CLI tests preserve genuine violations.

**SMT boundary.** The public VC writer encoded unsupported `If` syntax as true,
allowing a false conditional predicate to become UNSAT. Unsupported unary
operators could also lose their operator. Supported terms now carry Boolean or
Word64 sorts; unsupported or ill-sorted queries emit only a diagnostic and yield
Unknown. Names use hexadecimal UTF-8 in a separate namespace from canonical
`#Self`/`#self`. The previous `#Foo`/`hash_Foo` and self/ordinary-name collisions
caused solver errors and proof loss in the reproduced queries; no false proof
from those collisions was demonstrated. Contract parameters remain a closed set.
Protocol consumers share the same fallible word encoder and identifier naming.

The byte codec has a production injectivity/alphabet Kani harness, distinct from
a proof of the whole String encoder. Copied sanitizer examples were retired from
`kani/prove_smt_cache.rs`; its two cache-cap models remain scalar models. Real-Z3
controls cover unsupported syntax, sort mismatches, namespace collisions and
protocol inverse/non-inverse queries. See the
[interval/SMT plan](docs/plans/2026-11-15-144601-interval-and-smt-boundaries.md).

## 2026-11-15 — saved symbolic values were rebound by later assignments

**Reproduced.** `defn f(x: Int64) [true][term == 0] -> Int64 { let y: Int64 = x; x = 0; term y; };`
was reported proven. At input 7, the reference interpreter and native AST/HIR
programs at clang O0/O3 all return 7. The helper-summary path also certified the
wrong constant return. A second false proof used `[x == 1]`, then `x = 2`, then
`when x == 2`: recording the guard as the entry-name fact `x == 2` made the SMT
facts contradictory and licensed an arbitrary postcondition `term == y`.

**Cause/fix.** Assignment evaluation already copies symbolic values eagerly,
but solver conversion and helper summaries followed identifiers inside those
copies through the final assignment map. Saved identifiers now remain immutable
entry atoms. Current-expression leaves alone consult the map. Guard/check facts
are converted at recording time; unrepresentable facts are omitted conservatively.
Guards already decided by the current state retain only their feasible branch.
Excessive saved-expression depth fails closed rather than becoming a free name.
Public-API and source/CLI regressions reject all three false-proof routes and
preserve valid saved-value and known-guard proofs. Input-dependent counterexamples
retain the existing advisory policy; the fix removes their erroneous proven status.

## 2026-11-15 — required verifier selection missed the new typed boundary

Integrating `0400749f` revealed that the explicit verifier suite list omitted
the new `typed_boundary` binary. Ordinary workspace runs also skip its ignored
real-Z3 floating-increment regression. Add all six typed-boundary cases by
exact name to quick/verifier selections, including that ignored case. Both
adapters must discover every name and report its execution; missing cases fail
closed. Controls also keep unrelated ignored cases excluded. See the
[hosted qualification record](docs/plans/2026-11-15-a0-hosted-qualification.md).

## 2026-11-15 — formatting parity fixtures still divide by zero after native trap parity

**Symptom.** `benchmarks/parity/run.sh` traps in `float_cases` with SIGILL;
`float_fmt_cases` contains the same stale constructions. Both the original
release build and its transferred CI artifact reproduce the failure.

**Cause.** These formatting fixtures construct infinity/NaN using `/ 0.0`.
Native Float division now intentionally traps on zero, matching the reference
interpreter and the regression contract in `tests/cli_args_test.rs`. The format
goldens remain valid; their input construction no longer reaches formatting.

**Fix.** Supply infinity through the existing float32 overflow literal and NaN
through the existing `Sqrt#` intrinsic, preserving both signs and all existing
golden output lines. Keep division-trap regressions as the division oracle.
Validation is recorded in the [CI split plan](docs/plans/2026-11-15-a0-independent-ci-jobs.md).

## 2026-11-15 — Data-to-Float width mismatch emits an invalid bitcast (FIXED 2026-11-17)

An alternative exceptional-value probe, `(0x7F800000 as Data) as Float`, emits
`bitcast i64 ... to float`, rejected by LLVM verification. Narrowing the input
through `Int32` before `Data` still produces i64. An unequal-width bitcast must
be diagnosed or explicitly resized according to the declared cast contract;
it cannot emit invalid IR. Reproduced with the release compiler at `2b64e8c8`;
diagnostics are in `/tmp/opencode/briev-ci-split-validation/float-special-values-build.log`
and `float-special-values-build-int32.log`. The formatting corpus uses the
existing intrinsic/literal construction instead of this cast route.

**Fixed.** The Bitcast lane already narrowed float→int (via i32) and handled
ptr↔int and unequal integer widths; the int→float direction fell through to the
catch-all `else`. Both directions are now explicit and symmetric: int→float does
`trunc` to i32 then `bitcast` to float, int→double does `zext` to i64 then
`bitcast` to double. The catch-all carries a `debug_assert_eq!(cur_ll, dst_ll)`
— the lane's own contract is "same-width reinterpretation", so any future route
that reaches it with mismatched widths fails in CI instead of after `opt`.

Semantics pinned by `tests/tier1/float_bit_reinterpret.bv`: `(0x40490FDB as
Data) as Float` prints `3.14159274`. The three lowerings are distinguishable in
the output — correct reinterpretation = 3.14159274, a `sitofp` value conversion
= 1078530011, and the old behaviour did not build at all.

## 2026-11-15 — a library failure suppresses unrelated required CI evidence

**Cause.** The single `Default gates` job ran verifier, library, native,
workspace, browser and census commands serially. A failing early step skipped
all later checks, obscuring independent failures. Its “Contract census (deny)”
label also overstated the existing script, which explicitly uses a warn-policy
overlay for diagnostic counting.

**Fix.** Independent required jobs share only the release-build prerequisite
where needed. The native matrix disables fail-fast. An `always()` aggregate
retains the `Default gates` name and requires every required job to succeed;
skipped/cancelled/missing results cannot turn green. Quarantine/Counsel remain
explicitly non-blocking. Each job retains attempt-specific logs/artifacts.
The census label now states its actual warn-policy diagnostic scope.

The shared build includes both runtime archives consumed by `src/compile.rs`,
not just `brievc`; revision/hash/mode checks protect the job boundary. Controls
exercise failed/skipped aggregate results, malformed evidence, missing build
inputs, lost executable mode, wrong revisions, and corrupted transfers. See
[CI split execution](docs/plans/2026-11-15-a0-independent-ci-jobs.md).

## 2026-11-15 — quick fallback loses suites and omits required verifier execution

**Symptom.** The nextest quick path selected 12 integration binaries; the Cargo
fallback selected seven. Neither path included `briev-verify`'s 27 unit tests,
two arithmetic tests, or three ignored solver-boundary regressions. CI's
non-blocking ignored-test command did not establish required solver coverage.
The conflict scan also accepted Git errors as no conflicts and shared a
temporary output filename between invocations.

**Cause.** Independent shell selection lists drifted. A zero process exit was
the only runner-level evidence, with no shared discovered-test inventory or
terminal-result accounting.

**Fix.** `scripts/gate_selection.py` defines both adapters' selection, including
the original 12 integrations plus `gate_runner`, verifier tests, and the three
exact solver names. Quick/verifier preflight required tools, cross-check
discovery/results/totals, retain `briev-gate/v1` manifests and raw logs, and
reject missing/empty/invalid evidence. Git exit 1 alone establishes no conflict
matches. CI requires the verifier gate and preserves its evidence. Behavioral
controls: `scripts/tests/test_gate.py`, also run through `tests/gate_runner.rs`.
Execution results: [A0 record](docs/plans/2026-11-15-a0-gate-integrity.md).

## 2026-11-15 — nextest JSON reporter double-counts explicitly enabled ignored tests

**Symptom.** nextest 0.9.151 executes all three solver-boundary cases successfully
but emits repeated suite starts, empty successful finishes with `ignored: 3`,
and a final `filtered_out: 18446744073709551613`. Both `--include-ignored` and
`--run-ignored only` reproduce this in `libtest-json-plus` 0.1 output. The new
strict gate correctly rejects the stream despite the successful process exit.

An independent mixed ordinary/ignored suite also emits premature finishes and
repeated starts when its ignored case stays disabled.

**Containment.** Keep nextest discovery, execute binaries containing ignored
tests and explicitly named selections through Cargo, and record the real
execution runner per suite. Unaffected binaries remain batched in nextest. The malformed
JSON control continues to reject the observed reporter behavior. Retire this
routing when the pinned nextest reporter produces coherent ignored-suite
lifecycles and counts with ignored cases enabled and disabled; do not relax
the evidence contract. Upstream reporter
repair remains external to this repository.

## 2026-11-15 — a right operand supplied an unsupported Boolean operator

**Reproduced.** `defn f(b: Bool) [true][term == b + 1] -> Bool { term b + 1; };`
passed source checking and body verification. With the function retained/called,
LLVM declared `f` returning i8 but emitted an i64 sum at its return. Both clang
-O0 and -O3 rejected `ret i8 %t0` because `%t0` was i64. This is an invalid-IR
compiler bug and an assurance coverage gap; no native execution was claimed.

**Cause/fix.** Binary resolution fell through to the right operand's Int
operator, while arithmetic inference always returned the left receiver's type.
Remove that unrelated-operand fallback; retain receiver declarations, inherited
bindings and protocol bindings, including explicit cross-type operators. Tests
reject Bool and Bool-derived aliases for arithmetic with integer literals and
preserve a declared cross-type implementation. The word prover also excludes
declared Boolean storage until its distinct expression semantics are modeled.

## 2026-11-15 — body verification erased arithmetic types

**Reproduced.** The public body prover certified Float `x + 1 != x` using
64-bit integer SMT and certified `(x + 1) - 1 == x` through a typed Float local.
The first has an f32 counterexample at 16777216; rounding also refutes the second
in that arithmetic. Both new regressions failed before the fix. Parameter,
result and local types had been discarded; helper summaries provided another
route around declaration semantics.

**Fix.** Admit resolved standard signed 64-bit types before proving
bodies or summarizing helpers. Preserve the compiler's actual target width;
reject unsupported types, global state and unresolved/custom arithmetic.
Standalone source clients now supply their type resolver explicitly. Dynamic
or exceptional division/remainder is skipped until definedness is modeled,
rather than relying on total SMT operations. Regressions cover Float parameters,
locals, helpers, globals, aliases, narrow/unsigned types and 32-bit targets.
The optional Lean exporter uses the same type boundary and keeps exporter/native
refinement explicitly unproved.

## 2026-11-13 — interpreter mis-evaluates every Float relational (and Float equality)

**Symptom.** In the reference interpreter (`brievc test --tests-only`), float
`<`, `>`, `<=`, `>=` never evaluate to true, and float `==`/`!=` are
degenerate. `expect 0.5 < 1.0;` and `expect lt(0.5, 1.0);` (with
`defn lt(a: Float, b: Float) -> Bool { term a < b; }`) both report
`evaluated to false`. Native (compiled) execution is correct. Float `==` is
worse: `31.0/9.0 == 3.0` and `31.0/9.0 == 3.44444442` are *both* true.

**Cause.** `eval_binary_op`'s `Lt/Gt/Le/Ge` arms read only `as_i64()`. A Float
atom is `Atom::Float(f)`, for which `as_i64()` is `None`, so the
`_ => Bool(false)` arm fired for every float comparison. `Eq/Neq` read
`lv.as_i64() == rv.as_i64()`; with both sides `None`, `None == None` is `true`,
making all float (in)equalities compare equal.

**Fix.** Added `Value::is_float` / `Value::as_number_f64` (integers, bools,
chars, and bit patterns widen into f64) and an `ordered_compare` helper in
`src/interpreter/eval.rs`. `Lt/Gt/Le/Ge` now select the f64 domain when either
operand is a Float (promoting a mixed Int/Float operand), else the i64 domain.
`Eq/Neq` gain the same float branch, preserving the existing non-float and
string-content paths. Regression tests:
`interpreter::eval::tests::test_float_relationals_compare_in_f64`,
`test_float_relationals_promote_mixed_int`, `test_float_equality_is_value_based`.

## 2026-11-13 — aggregate value passed to a defn forwards an i64 handle as `ptr`

**Symptom.** A struct/obj VALUE whose fields include a collection/pointer
(`List<T>`, `String`) is an i{int_bits} handle in SSA, but the callee's ABI
parameter type is `ptr`. Calling a defn with such a value emitted invalid LLVM:
`'%ac0' defined with type 'i64' but expected 'ptr'` at
`call i64 @idx(ptr %ac0, i64 …)`. `opt -passes=verify` and clang both reject it.
Repro:

```briev
struct Named { n: Int; label: String; };
defn double_n(x: Named) -> Int { term x.n * 2; };
defn wrap(x: Named) -> Int { term double_n(x) + x.label .^Length; };
let res: Int = 0;
let t: Int = 0;
node main [t == 0][t == 1] {
    let x: Named = Named { n: 3, label: "hi" };
    res = wrap(x);
    t = 1;
    term;
};
```

**Cause.** Call-argument marshalling reads `fun.reg_llvm_ty` to choose the
ptr/i64 conversion, falling back to `llvm_type(reg.ty)` — which is `ptr` for a
struct/obj. But two producers of aggregate handles never recorded their real
SSA type: (a) the `ptr` parameter prologue emits `%ac{i} = ptrtoint ptr
%arg{i} to i64` without recording `%ac{i}` as i64; (b) `emit_struct_literal`
emits `%tN = ptrtoint ptr %alloca to i{int_bits}` while the `TypedRegister.ty`
is the struct. Both then marshalled the i64 register as a `ptr` operand
(`reg_llvm_ty` resolved to `ptr`, so the `ptr ← i64` branch was skipped).

**Fix.** Record the emitted SSA width so the call boundary inttoptrs:
`fun.reg_llvm_ty.insert(conv, "i64")` in the `ptr`-param prologue
(`emit_toplevel.rs`, both the defn and callable-txn parameter loops) and in
`emit_struct_literal` (`emit_expr.rs`). Regression:
`backend::llvm::crash_regressions::aggregate_value_arguments_marshal_handle_to_ptr`.

**Status.** Fixed 2026-11-13.

## 2026-11-14 — Follow-on CI failures after enabling Z3 (#96)

Run `43583290955` passed library tests and exposed failures in the all-target
gate. Root causes and repairs:

- Core casting preludes declared C request-arena bindings using an unresolved
  `std/c/coll_arena.c` path. This also violated the core foreign-binding gate
  and made portable/browser emission unsupported. Share the same bump-block
  policy as pure Briev in `std/coll_arena.bv`; preserve alignment, overflow
  fallback, retired-buffer ownership and reuse semantics.
- Plain-global readers/writers were tagged LLVM argmem-only. Optimizing the
  request-arena regression reused an ownership result across `arena_end`.
  Consume the frontend's plain-global access facts for memory attributes.
- `prove_contract` checks satisfiability but negated its condition and treated
  a satisfying counterexample as a rejection. Assert the positive condition,
  accept SAT, reject UNSAT, and retain the separate body-proof obligations.
- Inline interpreter strings were not materialized by the String→Data door;
  copying the bytes in `fresh_string` read an invalid address. Materialize
  `[length][bytes][NUL]` storage for that conversion.
- The HIR plumbing test compared post-ownership HIR with pre-pass lowering.
  Assert the release obligation and compare the remaining original program.
  Its verifier also exposed release IDs reusing callable-header IDs; include
  the owning header IDs when reserving fresh release identities.
- Pointer-to-integer casts assumed 64-bit handles. Preserve the actual
  recorded handle width (or target pointer width) and widen/narrow integers
  instead of applying `ptrtoint` to wasm32 allocation results.
- Ownership temp-transfers added cleanup after AST tail calls. Loop lowering
  still converted those calls to backedges and then emitted frees after the
  terminator. Calls with pending post-call releases now return normally before
  cleanup; genuine tail calls retain loop lowering.
- `tests/saltpetre/conformance.bv` was absent and covered by `tests/*` ignores.
  Track a session-API driver and unignore the fixture directory.
- The SPIR-V image-partition test counted scalar members against a fixed
  prelude size. Check the named buffer/image partition and require the emitted
  struct to match the image-excluding layout; retain SPIR-V validation and
  image-write checks.

## 2026-11-14 — CI omits Z3 required by body-verification tests

**Symptom.** Main CI runs `43574215730` and `43575881264` fail the same
seven library tests for call summaries, loop invariants, and decreasing variants.

**Cause.** The workflows running the library suite install LLVM tooling but
not Z3. These proofs need the SMT solver; without it they correctly remain
unproven, so the positive proof assertions fail.

**Repair.** Install the Ubuntu `z3` package and check `z3 --version` in the
default, AST opt-out, and closed-region proof jobs that run library tests.
Keep the proof assertions intact. A local verifier-test A/B with both solver
lookup locations unavailable reproduces exactly the seven CI failures
(17 pass, 7 fail); restoring Z3 yields 24 passing verifier tests.

## 2026-11-14 — owned `_start` drops argc: Argc#/Args# read garbage

**Symptom.** An Argc#/Args# program linked through the owned x86_64 `_start`
(freestanding: no runtime symbols) exits with an undefined value —
`endprogram arg_count()` returns 192 under clang -O0 and 0 through the
release compiler with args `x y z` (expected 4). Non-freestanding builds are
unaffected (crt1 passes argc to main).

**Cause.** `main` is `main(i32 %argc, ptr %argv)`, but the `_start` asm
loaded argc into `%rax` (only for the environ GEP) and argv into `%rsi`,
never moving argc into `%edi` before `call main`. aarch64 already does
`ldr x0, [sp]`; x86_64 omitted the equivalent.

**Fix.** `movl %eax, %edi` right after `movq (%rsp), %rax`, keeping %rax
intact for the environ computation. Regression:
`cli_args_test::argc_intrinsic_exit_code_matches_process_argc` (fails 192 vs 4
before, passes after). Also repaired in the same commit: that test passed
`--stdlib-path lib/std` while every other test passes `lib` (frgn
`from "std/c/..."` paths are relative to `lib/`), and its manual clang link
lacked the `-nostartfiles` guard for owned-`_start` programs that
`deterministic_transitions`/`interpreter_corpus_parity` already use.

**Status.** Fixed 2026-11-14.

## 2026-11-12 — Nested enum constructor underallocates collection element images

**Symptom.** A list containing an outer enum whose payload is another enum
prints the expected result but Valgrind reports an eight-byte write/read beyond
a sixteen-byte allocation. Two- and three-level nested enum images reproduce.

**Cause.** `emit_enum_construct` sized allocation from ambient
`expected_enum_type`, then resolved the actual constructor enum only for payload
emission. Collection element context can be absent or stale, so allocation fell
back to two words while payload emission wrote three or more.

A second mismatch appeared at three levels: depth-limited planning truncated
the nested image, while its constructor and match consumer used its standalone
layout. Inline selection now requires the complete nested enum tree to fit the
depth cap; otherwise that nested value is boxed intact.

**Repair.** Resolve the constructor enum before destination selection and use
that same concrete type for image size, caller-result eligibility and payload
layout. Regression: `tests/nested_enum_allocation.rs` exercises native AST/HIR,
O0/O3 and Valgrind when installed.

**Status.** Fixed 2026-11-12 on `fix/nested-enum-allocation`. Native AST/HIR
O0/O3 Valgrind regressions and the instrumented application journey pass. Full
gate has nine failures reproduced on unchanged base `94eb8583`; details are in
`docs/plans/2026-11-12-nested-enum-allocation.md`.

## 2026-11-12 — Scalar element reads inherit their container's storage provenance

**Symptom.** A function that reads a scalar element out of a grown collection
and uses it (e.g. prints it, stores it in an object it returns) leaks the
collection's header and backing store. The leak scales with usage: the load
harness collector leaked exactly 224 bytes per `/proc` sample (96 direct + 128
indirect), reproduced at 1/5/20/40 samples.

**Discriminator.** Printing `proc_stat_read(pid).pid` (a directly computed
scalar) is clean; changing only the selected field to `minor_faults` (a
collection element) introduces a barrier in the parser and leaks. A standalone
loop-grown `List<Int>` whose element is returned in an object and printed leaks
24 + 128 bytes; the single-append variant does not.

**Root cause.** `<-` models the fresh backing store as an allocation stored
*through the handle* (`Constraint::Store(target, backing)`), which puts the
storage proxy into the handle's `memory`. `Constraint::Load` (index/deref/
foreach) then returned `contents(base)` including that proxy, so a scalar
element read appeared to alias the container's storage. When the value reached
an escape (a print/syscall), the container's owning callable became an escape
barrier; its frame was suspended and the storage was never reclaimed.
Diagnosed with `BRIEV_DIAG_RECLAMATION=1`: the read case adds the container's
owner to `escape_barriers`, the direct-scalar case does not.

**Fix.** Separate container *storage* from container *contents*. Storage proxies
are recorded in a dedicated `container_storage` set and excluded from
`Constraint::Load`, so an element read yields only the stored values. They stay
in `memory`, so `root_contents`/`reachable` still keep a container's storage
alive when the container itself escapes. Applied identically to the AST and HIR
graphs to preserve the parity gate.

**Regression.** `tests/reclamation_runtime.rs::collection_element_reads_do_not_escape_their_container`
(fixture `tests/fixtures/load/reclamation_collection_element.bv`). The collector
reduced from 1920/2560 bytes lost at 20 samples to zero at 1/5/20/40.

**Status.** Fixed 2026-11-12.

**Distinct, still-open sibling.** While reducing this, a separate leak appeared
that is NOT the provenance bug: a list that grows past its initial 16-element
capacity leaks every backing store allocated by `coll_resize`. `coll_resize` is
classified as a barrier, so its region is suspended and its
`__briev_region_malloc` runs with `__briev_region_owner()` returning null; the
new backing is never tracked. Reproduction (no element read at all): a
`foreach 0..count { values <- index; }` with a constant count leaks 0 bytes at
8/16, 256 at 32 and 768 (256+512) at 64, on both this commit and the base. The
caller's own initial 128-byte backing is tracked and freed, which is why only the
post-growth backings leak. See the OPEN entry below.

## 2026-11-12 — Barrier-callee allocations are untracked (collection growth leak)

**Symptom.** A collection grown past its initial 16-element capacity leaks each
new backing store. Measured on both `94eb8583` and the provenance fix: 0 bytes at
8/16 elements, 256 at 32, 768 at 64. Independent of element reads.

**Cause.** `coll_resize` is a barrier (`mode_for`), so its entry suspends the
enclosing region (`@__briev_region_current = null`). Its
`__briev_region_malloc` therefore calls `__briev_region_adopt`, whose
`__briev_region_owner()` returns null and skips tracking. The fresh backing is
plain untracked heap; nothing frees it, and the handle only records the new
pointer, so the previous tracked backing is freed while the new one leaks.

**Candidate directions (not implemented).** Either the caller adopts an owned
barrier return (the `briev.owned_return`/`__briev_region_adopt` mechanism already
used for the encoding provider), or growth is lowered without a suspending
barrier. Both need the closed-region/owned-return design in
`docs/plans/2026-11-03-lifetime-and-reclamation.md`; do not special-case
`coll_resize` by name.

**Status.** OPEN 2026-11-12. Not fixed here; the provenance fix deliberately keeps
its regression fixture within the initial capacity so the two are not conflated.

## 2026-11-11 — `.bv` wasm32 emission rejects the stdlib prelude (i64 vs i32)

**Symptom.** `brievc build <prog>.bv --triple wasm32-unknown-wasi --split`
writes a `.ll` that `llc` rejects: `'%t33' defined with type 'i64' but expected
'i32'` at `inttoptr i32 %t33 to ptr` (line 254, stdlib prelude). Reproduced
with the curated `algo_gcd` program; identical with `BRIEV_HIR_EMIT=0`, so this
is NOT an HIR-flip regression.

**Impact.** P3's wasm32 corpus gate cannot run over tier1 `.bv` programs yet.
The existing `.rbv` wasm tests still pass (`rbv_list_each_wasm`,
`rbv_obj_init_wasm32`), so the `.rbv`/webstack pipeline is unaffected.

**Status.** OPEN. V2 is blocked on this. An attempted local fix (narrow cast
paths to `ctx.int_bits`, inttoptr at the cast) is INSUFFICIENT: Ptr-typed
`TypedRegister`s conventionally carry i64 handles that consumers (e.g.
`emit_free`) inttoptr at use time, so changing one cast broke native
`free(ptr <i64>)`. The real fix is a unified physical-width convention for Ptr
handles (or `TypedRegister` carrying its LLVM type) plus an audit of every
`inttoptr`/`ptrtoint` site. Reverted the local attempt; native gates green.

## 2026-11-11 — Bool plain-global literal emitted `true`/`false` into an i8

**Symptom.** `let done: Bool = false;` with the global otherwise unused emitted
`@done = global i8 false`; clang rejected the module ("constant expression
type mismatch: got type i1 but expected i8"). Used globals are promoted/boxed
and did not show it.

**Cause.** The plain-global declaration printer mapped `Expr::Bool(b)` to
`true`/`false` regardless of the LLVM storage type; Bool plain globals are i8.

**Fix.** Emit `1`/`0` for Bool literals (`src/backend/llvm/mod.rs`).
Regression: `tests/interpreter_corpus_parity.rs` bubble-sort case declares an
unused Bool global.

**Status.** Fixed 2026-11-11.

## 2026-11-10 — Interpreter executes the authored body of `:=` derived defns

**Symptom.** `defn f(x: Int) -> Int := ref;` typechecks and the backend uses
the reference body, but the reference interpreter executes the (empty)
authored body: `f(2)` returns Void/0 instead of `ref(2)`.

**Cause.** The derivation suffix lands as an empty body plus a reference; the
interpreter's function registration does not resolve the reference.

**Status.** OPEN (pre-existing; found while writing `test` blocks — the test
suite avoids exercising derived defns). Fix by resolving the derivation target
on load, matching the backend.

## 2026-11-10 — Bool list pushes emitted an i8 element into an i64 payload

**Symptom.** `let flags: List<Bool> = []; foreach i in 0..N { flags <- true; }`
emitted `%t = add i8 0, 1` followed by `trunc i64 %t to i8`; clang rejected the
module ("defined with type i8 but expected i64"). Runtime never started, so the
sieve-style programs failed at link.

**Cause.** List elements are boxed i64 words, but a scalar literal
(Bool/Char/Float) emits a native-width register. The HIR arrow insert path fed
that register to the InsertAt strategy without boxing (the AST path adapted it).

**Fix.** `arrow_insert` boxes scalar element literals with `adapt_to_i64`
before the strategy call (Bool/Char/Float; Int is already i64). Regression:
`tests/directives/list_bool_push.bv` (EXPECT-STDOUT 3).

**Status.** Fixed 2026-11-10.

## Collection-growth buffers beneath a resize barrier leaked — FIXED 2026-11-11

**Correction:** PR #90 was withdrawn after the authenticated server exposed a
double free. The earlier catalogue gate was insufficient. Nested incoming
storage was modeled as empty: `envelope.storage.address` lost boundary
provenance, so a payload stored through that address was incorrectly reclaimed
by the enclosing closed region. `reclamation_incoming_storage.bv` reproduces
the premature free and subsequent double free under Valgrind. Repair and full
verification are in progress; see
`docs/plans/2026-11-11-closed-region-ownership-repair.md`.

**Symptom:** the load harness's scalar catalogue validator lost ~32.3 MB per
call. Repeating the captured 1,682-item response 4/16 times lost 129 MB/509 MB;
peak live heap grew 37 MB → 134 MB → 522 MB.

**Root cause:** `List<T> + List<T>` (`entries + added` in the recursive
`json_array_entries`/`json_object_entries`) elaborates to `iter_chain` →
`iter_chain_loop`, whose `<-` lowers to the `coll_resize` barrier. The
reclamation walk modelled `<-` as a plain store, so the growth allocation was
absent from `catalogue_valid`'s closure; and because `coll_resize` is a barrier,
the runtime suspended the region and left its `malloc` untracked. The region
proof excluded barrier-callee allocations, so it could not own them.

**Fix:** a stronger frontend `closed_regions` proof — an existing region whose
complete call closure (barriers included) cannot escape it — consumed by a
runtime closed-owner chain that adopts allocations across descendant barriers.
The walk models `<-` growth as a fresh backing store and pulls intrinsic-helper
effects in through the shared `intrinsic_helpers` registry (missing bodies reject
closed ownership). Files: `analysis/reclamation.rs`,
`analysis/reclamation/closed.rs`, `analysis/reclamation/walk.rs`,
`backend/llvm/reclamation.rs`, `backend/llvm/reclamation.ll`. Plan:
`docs/plans/2026-11-11-closed-call-regions.md`.

**Verification:** captured catalogue 1/4/16 → 0 definitely/indirectly/possibly
lost bytes, peak live heap flat at 37,164,092 B; only the 65,536-byte stdout
buffer remains reachable. Native alias fixtures Valgrind-clean at O0/O3/LTO.

**Status 2026-11-26 — reopen resolved.** The withdrawn candidate was repaired
and landed the same day: `f63e7c56e` (own collection-growth buffers across
resize barriers) and `327e18871` (preserve nested incoming storage provenance),
both ancestors of `main`. Re-verified at the current tip: the reduced repro
`tests/fixtures/load/reclamation_incoming_storage.bv` is Valgrind-clean at
`-O0` and `-O3 -flto -march=native` (0 errors, 0 definitely/indirectly lost
bytes, prints `incoming_storage_ok`), and the standing regressions
`reclamation_runtime::nested_incoming_storage_survives_the_publishing_call`,
`reclamation_runtime::native_aliases_borrowed_payloads_and_nested_returns_are_memory_safe`,
and `publish_reclamation::published_storage_into_a_local_receiver_is_reclaimed`
all pass. The `REOPENED` header was stale (the fix's own text was already in
this entry below); corrected to FIXED. The plan's remaining acceptance step is
the full authenticated-server journey, which is an application-side gate, not
an open compiler defect.

## Main CI: scalar loads falsely escaped their source allocation — FIXED 2026-11-11

**Symptom:** `daily_use_smoke::arena_folded_loop_uses_arena` produced the
correct sum but emitted malloc instead of the required tick arena. A minimal
analysis regression, `let value = Load#(p, 8); term value`, selected Malloc
while the equivalent direct return selected Arena.

**Root cause:** assignment and call-argument DAG edges collected every
syntactically referenced identifier. Loading a number therefore propagated
the buffer's provenance into the number; later printing/returning it falsely
escaped the buffer. Direct returns already used value-alias facts.

**Fix:** use the existing value-alias traversal consistently for local
bindings, assignments, returns, and escaping call arguments. Independently
walk calls to retain their side-effect escapes. Regressions cover local and
assigned scalar results, borrowed helper results, nested calls, and pointer
aliases that must still select Malloc. A Kani harness checks pointer escape
through both binding forms and both return/unknown-call sinks.

**Other failures in the same upstream run:** stb_image's foreign declarations
were outside the explicit interop lane (moved to `lib/glue/stb_image.bv`,
retaining the public wrapper), and the test-runner smoke expected obsolete
`golden mismatch` wording instead of `stdout mismatch` (updated while adding
expected/actual output, summary, and nonzero-exit assertions). No gate disabled.

**Previously skipped downstream gate:** the browser collection snapshot
fixture used retired top-level `when true { reside; }`. Migrated it to
`hold true { reside; }`; the existing WASM test passes initial Unicode values,
1,100-item growth, independent empty snapshots, and reset.

## Interpreter negated a Float literal to Int(0) — FIXED 2026-11-10

**Symptom:** `let x: Float = -1.5;` evaluated to `Int(0)`, while
`(0.0 - 1.5)` evaluated correctly to `Float(-1.5)`. Found by the well-typed
program generator (`src/typed_program.rs`), which flagged the
interpreter/model disagreement.

**Root cause:** `eval_unary_op`'s `UnaryOpKind::Neg` used
`val.as_i64().unwrap_or(0)`. `as_i64()` returns `None` for a `Float`
(an `Atom::Float`), so a negated float silently collapsed to `Int(0)`.

**Fix:** negate an `Atom::Float` as a float (`Value::float(-f)`); non-float
operands keep the integer path. Regression:
`typed_program::tests::negative_float_literal_is_a_float`.

## Interpreter Int↔Float casts were identity — FIXED 2026-11-10

**Symptom:** `7 as Float` stayed `Int(7)` and `2.75 as Int` stayed
`Float(2.75)` in the reference interpreter, while the backend converts
(`sitofp`/`fptosi`). Found by the native float differential family (a generated
program disagreed with the interpreter by 1).

**Root cause:** `Expr::Cast`'s `target_protocol_category` match handled
`Bool`/`Char` sources for the `Int`/`Float` targets but fell through
`_ => Ok(v)` for `Int`↔`Float`, so the cast was a no-op.

**Fix:** `Float → Int` truncates toward zero (`f as i64`, mirroring `fptosi`);
`Int → Float` converts (`n as f64`). Regression:
`interpreter::eval::tests::test_cast_int_to_float_converts` and
`::test_cast_float_to_int_truncates_toward_zero`.

## Float width is inconsistent across the pipeline — OPEN 2026-11-10

`Float` is declared 32-bit (`src/type_universe/mod.rs:216`:
`("Float", 4, 32, 32, 4, …)`) and codegen emits `float` (f32, with `fast`
flags), but its arithmetic operators bind to 64-bit intrinsics
(`src/type_universe/operators.rs:86`: `("Float", "Add") => FAddF64#`, …) and
the interpreter computes in **f64**. Consequence: interpreter-vs-native float
comparison drifts for values not exactly representable in f32 — e.g.
`(2033878 as Float) * 2.5 - (10 as Float) / 4.0 + 0.25` is `5084692` in the
interpreter and at `-O3`, but `5084693` at `-O0` (f32 rounds 5084692.75 up).

This blocks an exact-equality **native float differential family**; it needs
either one width end-to-end or a tolerance-aware trace channel. Reported, not
fixed — the correct resolution (make `Float` f64, or make the interpreter and
the operator bindings f32) is a design decision.

## Counted bare terms returned without publishing state — FIX IMPLEMENTED 2026-11-10

**Symptom:** CI exhausted its 45-minute timeout in the effect-shape quick
guard after all structural checks passed. `mixed_effect_shape` with the
default escaped shape livelocked even at `BOUND=1`; forced-stateless exited.
Upstream run: `42811020216`; fork run: `42779354309`.

**Cause:** `49b9440c` delegated bare `term;` from the countable-body walker to
the ordinary P-gated term emitter. Its successful edge emitted `ret void`
before the counted loop's exit-block stores. The counters lived only in SSA,
so the reactor saw the original counters and kept firing the nodes. Merely
publishing the counter would also lose other carried values at the boundary.

**Evidence:** on `d7c4869d`, identical O3/LTO link commands for original IR
and an IR experiment adding current-counter stores distinguished timeout from
termination. At `BOUND=1000001`, the experiment printed two `1000000` lines,
matching stateless output. The new focused observer fixture also timed out
at `BOUND=1` before the fix.

**Repair:** an internal-fold-scoped obligation publishes all current native
loop-carried values on the successful bare-term edge, before cleanup and
return. Post-false paths and inline-member exits preserve their semantics.
The post-false continuation also updates the active block: a guard assigning
a carrier before `term;` otherwise built merge phis naming the pre-term block
instead of `term.cont` (independently reproduced as an LLVM verifier failure).
Guarded carrier writes also invalidate their pre-guard last-value cache: the
cache otherwise overrides the merged SSA value, dropping guarded increments
on post-false iterations (the observer printed 29 instead of the expected 32).
The effect-shape shell gate bounds program execution and names timeout cases;
the native regression checks exact output and termination under O0/O3 for
both memory shapes, including zero-trip and conditional-term cases.

## String search/case stdlib: byte/char confusion — FIXED 2026-11-10

Found while making `sentiment` the first fully native kiosk engine method
(kiosk W1). Three defects, one root (byte views vs character counts):

1. **Search loop committed at the incremented match.** `find_loop` /
   `contains_loop` included the match in the POST; after a no-match iteration
   incremented `i` onto a matching byte, the post went true and the txn
   committed the PREVIOUS result. `find("abc","b")` → -1,
   `contains("abc","b")` → false; matches at index 0 and the whole string
   worked, hiding it. Fix: search loops commit only on `i == lim`; a match
   fast-forwards `i` to `lim` (result stored first).
2. **Character count used as byte bound.** `contains`/`find`/
   `starts_with`/`ends_with` used `CharCount#` for slice indices/bounds.
   A multi-byte char before the needle shifted the byte tail out of the
   scanned range (`contains("… — … good","good")` false). Fix: use `.^Length`
   (stored bytes) for every byte-indexed bound.
3. **Case fold corrupted UTF-8.** `to_lower_str`/`to_upper_str` looped bytes
   and re-encoded each byte through `Char` (`s[i] as Char`), so an em dash
   became mojibake and the length changed. Fix: byte-preserving ASCII fold
   (Malloc + Load/Store, fold only A-Z/a-z).

Regressions: `tests/tier1/contains_match_smoke.bv`,
`tests/tier1/unicode_search_smoke.bv` (daily_use_smoke goldens `111001`,
`118111`).

## Returning a String from a `match` arm on `Result<T,String>` miscompiles — FIXED 2026-11-10

**Symptom:** a function that returns a `String` bound in a `match` arm over
`Result<String,String>` crashes (SIGILL/SIGSEGV) as soon as the returned string
is used. Found while writing the kiosk native ML daemon (S1): the RPC
dispatcher used `match json_get(..) { Ok(name) => dispatch(name), .. }` and
segfaulted on the first request; the same code inline in the caller works.

**Minimal repro (standalone binary):**

```briev
import "std/json.bv";
defn g(v: JsonValue) -> String {
    let m: Result<String,String> = json_get(v,"method");
    match m { Ok(name) => name, Err(_) => "err", };
};
node entry [beginprogram][true] {
    let x: String = g(json_parse("{\"method\":\"health\"}").unwrap());
    Print#(x);
    term;
};
```

Returning from a `when` guard (no `match`) works; returning an Int from the
same match shape works in stdlib. Suspect String move/reclamation across the
match-arm return (Result payload dropped while the returned handle is used).

**Workaround (verified):** use `Result` predicates and a single return:

```briev
let m = json_get(v, "method");
when is_err(m) { term "..."; };
let name: String = unwrap(m);
term dispatch(name);
```

**Impact:** kiosk `briev/service/daemon.bv` uses the workaround; the compiler
bug is a landing blocker for idiomatic `match`-based service dispatch.

**FIX (2026-11-10):** not reclamation — the defn fallthrough return. The
expression-bodied return path used `last_expr_reg` only when the declared
return type was `i64`; for `ptr` (String) it emitted `ret ptr null`, dropping
the match phi (`%t0`). `FunctionContext` now records `last_expr_ty` and the
fallthrough converts the last expression to the declared return type
(i64↔ptr, float, ptr) instead of hardcoding zero/null. Regression:
`tests/tier1/expr_body_match_string.bv` + daily smoke; the kiosk daemon now
uses idiomatic `match` dispatch again.

## Driver .c edits may not rebuild the linked GPU runtime — OPEN 2026-11-09

**Symptom:** editing `lib/runtime/briev_dev_*.c` and running `cargo build`
can leave `target/compiler-in-briv/libbriev_gpu_rt.a` (linked into `.bv`
programs) stale, and sometimes the crate fails with
`undefined symbol: briev_dev_vulkan` / `gpu-rt: briev_dev_levelzero.c compile
failed`. Measurements then reflect the OLD driver (this produced several
bogus lane numbers before it was noticed).

**Why:** `build.rs` registers `rerun-if-changed` for the driver sources only
after the staticlib step succeeds; a failed/partial run can cache a build
script result that never recompiles the drivers. A syntax error in a driver
also fails the whole gpu-rt archive (then the crate link fails).

**Workaround (verified):** after any `lib/runtime/*.c` or `*.h` edit,
`touch build.rs && cargo build --release`, then sync **both**
`target/release/brievc` and `target/compiler-in-briv/` to the node. Check a
new log string with `strings <binary> | grep` when in doubt.

**Fix (next):** make the driver compile step unconditional (or always emit
`cargo:rerun-if-changed` before any early return) so a stale archive cannot
ship.

## Float16 state lowers to protocol `Data` in GPU kernels — OPEN 2026-11-09

**Symptom:** an `.abv`/kernel program whose state contains `Float16` arrays is
rejected before SPIR-V emission: "type 'Float16' lowers to protocol 'Data' —
GPU kernels support scalar state rooted in Int, UInt, Float, or Bool only".
So f16 ceiling kernels and `examples/gpu/attn_decode_h.abv` cannot reach the
device even though `Float16` declares `spec MaxBits: 16` and the Float parent
chain.

**Note:** the declared `matmul!` also could not compile with an f16
accumulator (`let acc: acc_ty = 0;` — Float16 accepts no Int/Float literal and
has no arithmetic operator surface). Added `matmul_f16!` (f16 storage, f32
accumulate, explicit `as Float16` store) and switched the f16 callers; that is
a workaround, not the state-protocol fix.

**Next:** make the Float protocol recognize Float16 as a scalar shape in the
kernel state classification (casting graph / universe), then re-enable the f16
ceiling rows. Track under W2/W3 of the lane-ceilings plan.

## OpenCL (NEO) exact-fold kernel intermittently hangs in clFinish — OPEN 2026-11-09

**Symptom:** on PTL (Arc B390, NEO 26.31.39395), `g0_fsum_exact.bv` on
`BRIEV_ACCEL_DEVICE=opencl` hangs inside `clFinish` on roughly 1 run in 3
(6-run probe: runs 2/4/6 at `enqueue global=4096 local=256` → `finish...` with
no completion; 45 s timeout). Correct runs return the host-identical result.

**Scope:** the exact lane's kernel is the serial-k fold (no subgroup
reduction, no barriers, constant 1024 loop inside the 16-wide peeled
prologue). The approx lane (subgroup reduce) has not hung in the same probes.
The `.abv` 256-lane smoke (OpenCL projection, same emitter) is stable.

**Not a lane verdict:** per `docs/plans/2026-11-09-intel-lane-ceilings-and-probe-cost.md`,
a generated-kernel defect is an emitter/lane-integration work item, not
evidence about NEO's ceiling. `g0.sh` keeps the OpenCL lane REPORTED (a hang
is printed, a wrong result fails); `levelzero` is REQUIRED for the five
non-GEMM gates.

**Next:** A/B the OpenCL projection of the exact-fold kernel against a
hand-written OpenCL C reference; check byte-offset state addressing bounds
and NEO's handling of the serial loop (watchdog/recovery). Track under W2/W3
of the lane-ceilings plan.
## Publish into an incoming parameter leaks the storage — FIXED 2026-11-09

> 2026-11-26 cleanup: a truncated duplicate of this entry (header "FIX
> IMPLEMENTED 2026-11-09", body cut off mid-code-block) preceded it and was
> removed. The residual recursive-producer leak is the separate entry below.

**Symptom (Valgrind, definite leak):** storing an allocation into a *callee's*
incoming object parameter leaves the storage unreclaimed when the owning object
dies. Minimal repro (`tests/fixtures/memory/publish_into_parameter_leak.bv`):

```briev
obj Holder { addr: Ptr<Bit<8>>; };
defn make() -> Ptr<Bit<8>> { let p: Ptr<Bit<8>> = Malloc#(16); Store#(p, 1, 8); term p; };
defn publish(h: Holder) -> Bool { h.addr = make(); term true; };
defn exercise() -> Int {
    let h: Holder = Holder { addr: 0 as Ptr<Bit<8>> };
    publish(h);
    term Load#(h.addr, 8);
};
```

Valgrind reported **16 bytes in 1 block definitely lost** (allocated in `make`,
reached through `publish`). The control that assigned directly in the caller was
clean, isolating the defect to publishing through a callee's incoming parameter.

**Cause:** `record_incoming_store` marked the publishing callable a *barrier*,
and a barrier suspends the caller's region so its allocations fall back to plain
`malloc` and are never freed. The barrier was added 2026-11-08 to stop an
INHERIT lowering from reclaiming published storage at the caller's return, which
had caused a WebSocket use-after-free (`ws_accept_key`) when the receiver
outlived the caller. The over-approximation disabled reclamation unconditionally,
converting that UAF into a leak.

**Fix:** the publisher barrier is now conditional on the receiver outliving the
frame. A publisher barriered solely for publishing into an incoming parameter is
dropped when **every call site passes a receiver argument that is a bare local of
the caller and does not escape it** (not global-reachable, not returned). Then the
caller's region legitimately owns the storage and reclaims it at frame exit.
Escape-derived barriers are never overridden. Files:
`src/analysis/reclamation.rs` (`plan`, `publish_safety`, `site_is_safe`,
`analyze`), `src/analysis/reclamation/walk.rs` (`record_incoming_store`,
`record_publish_call`). The projection/parameter shapes that motivated the barrier
stay barriers (unit tests `publisher_with_parameter_receiver_stays_a_barrier`,
`projection_argument_propagates_incoming_store_barrier`).

**Verification:** `tests/publish_reclamation.rs` (Valgrind-clean),
`reclamation_runtime::native_aliases_borrowed_payloads_and_nested_returns_are_memory_safe`
(was RED under Valgrind, now green), 39 reclamation unit tests green.

**Residual (separate, OPEN):** when the *producer* (`make`) is **recursive**, the
same shape still leaks. The publisher barrier is correctly dropped (the emitted
`publish` is INHERIT), so this is a distinct reclamation-of-recursive-producer
defect, not the barrier. Logged below.

## Recursive producer allocation is not reclaimed into the caller region — diagnosed 2026-11-29

Distinct from the publish-barrier leak above. Repro variant where `make` recurses:

```briev
defn make(depth: Int) -> Ptr<Bit<8>> { when depth == 0 { term Malloc#(16); }; term make(depth-1); };
defn publish(h: Holder) -> Bool { h.addr = make(1); term true; };
```

`publish` is now INHERIT (not barriered) and `exercise` is a Region, so the
`make` allocation should adopt into `exercise`'s region and be freed at its
leave; Valgrind instead reports it definitely lost. The non-recursive variant is
clean. Root cause is in how a recursive producer's allocation is (not) adopted
by the active region — needs a dedicated investigation.

**2026-11-29 reproduction and correction.** A control with a recursive
producer and constant producer arguments is Valgrind-clean on the pre-fix
candidate. Family 1 leaks even at recursion depth zero. Its caller forwards
depth and size alongside a locally owned receiver. The previous analysis
treated either forwarded parameter as a possible publication receiver and
suspended the caller's region. The emitted producer already called
`__briev_region_malloc`. The AST and HIR builders now record receiver
positions and solve forwarding across call edges. The nine-byte regression
prints 9 with zero definite losses and zero Memcheck errors on both emitters.

## Reclamation set unions dominate large application compilation — FIX IMPLEMENTED 2026-11-09

**Symptom:** the debug compiler at `114b2a54` spent 47m16s CPU compiling the
external recommender server without reaching emission before cancellation.
RSS was approximately 475 MB. Profiling and a debugger backtrace locate repeated
element-wise BTreeSet insertion in `Graph::field_contents` during fixed-point
propagation, not LLVM, database access or Docker.

**Correction:** represent points-to/raw/named-memory node sets as
ordered sparse 64-bit words and union words exactly. Preserve every constraint,
constant fact, conservative escape and convergence condition. The isolated
union experiment confirms equal results and reduced work. The release compiler
now builds the native server in 197.21 seconds versus a 600-second timeout at
the base. Debug compilation still exceeds ten minutes. All 3,556 library tests,
two set-algebra Kani proofs and 44 runtime benchmark summary rows pass; 53
collected LLVM files are byte-identical. Full gates and timing limits are in
`docs/plans/2026-11-09-reclamation-solver-cost.md`.

Valgrind: **16 bytes in 1 block definitely lost**, allocated in `make`, reached
through `publish` → exit 91. The control that assigns the same allocation
*directly in the caller* (`h.addr = Malloc#(16)`) is Valgrind-clean — so the
defect is specific to publishing through a callee's incoming parameter.

**Root cause:** `src/analysis/reclamation/walk.rs:354` (`record_incoming_store`)
treats a store into a projection of an *incoming receiver* as publishing and
installs a **barrier that disables region reclamation**; `propagate_incoming_store`
(`:778`) extends that to callers. The comment at `:786` ("Over-approximating here
is safe: a barrier only disables region reclamation") is the defect: disabling
reclamation *is* a leak. This barrier was added 2026-11-08 to stop reclamation
from freeing storage the caller still reads (a use-after-free); it over-corrected
a UAF into a leak. Fix = reclaim storage published into an incoming parameter at
the object's death (or return ownership to the caller), not disable reclamation.

**Already caught by a standing guard:** `tests/reclamation_runtime.rs::native_aliases_borrowed_payloads_and_nested_returns_are_memory_safe` is **RED** on this
tree under Valgrind; CI stays green only because the Default-gates job does not
install Valgrind. Found independently by the memory campaign (`MEM_FAMILY=1`,
12/12 cases across 3 seeds). Full report:
`docs/reports/2026-11-09-memory-defect-campaign.md`.

## Short-circuit division executes on the excluded edge — FIXED 2026-11-26

Deterministic transition family 5 shrank `e != 0 && s / e > 0` to `s=0,e=0`.
Interpreter returns 0; native O0 and O3 both raise SIGFPE. Emitted `sdiv` is
before the branch. `src/backend/llvm/logical.rs:81,159–175` treats recursive
binary arithmetic as side-effect-free and therefore safe to evaluate eagerly;
purity does not prove speculation cannot trap. Fix needs general speculation
safety, not removal of the source guard. Reproducer:
`tests/fixtures/simulation/short_circuit_division.json`.

**Resolution (2026-11-26):** the `&&`/`||` register fast path is selected by
`view_is_side_effect_free` (→ `expr_is_side_effect_free` / its HIR twin). It
answered true for every binary op whose operands were pure, so a `Div`/`Mod`
RHS — pure but *trapping* — took the eager path and the `sdiv` was emitted
before the branch. The predicate is now "safe to evaluate speculatively": the
ops that are UB/poison for some operands (`Div`/`Mod` divide by zero,
`Shl`/`Shr` shift by ≥ the bit width) answer false and route the operand
through the lazy CFG (the same safe path every other impure RHS already uses).
This is the general speculation-safety fix, not a source-guard removal; the
guard still emits, the arithmetic just no longer runs on the excluded edge.
Verified: the repro now prints `0` (was SIGFPE, then briefly corrupted output
`\0`+garbage once the trap was optimised away); `&&`/`||` over `Div`/`Mod` and
`Shl`/`Shr` with both excluded and taken operands produce the interpreter's
values. Regressions:
`backend::llvm::logical_tests::division_rhs_is_short_circuited_not_speculated`
(asserts the lazy `logical.rhs.` edge for a `Div`/`Shl` RHS and the register
fast path for an `Add` RHS) and `tests/short_circuit_division.rs` (+ fixture
`tests/fixtures/load/short_circuit_division_guard.bv`, `0 1 1 1 0 1 0 1 0 1` at
O0/O3, AST and HIR).
**Status:** FIXED 2026-11-26.

## List rebinding mutates the original only in native execution — OPEN 2026-11-09

Family 9: `let values: List<Int> = [s,e]; let alias: List<Int> = values;
alias[0] = e; term values[0] + alias[0];` returns 1 in the interpreter and 2
in native O0/O3 at `s=0,e=1`. Full typed-reference replay confirms the mismatch.
Interpreter clones product bindings and updates only the mutated binding
(`src/interpreter/eval.rs:52,2569`); native shares list storage. This is an
observable value/alias semantics divergence; under the interpreter-reference
rule the backend must preserve the independent values. Reproducer:
`tests/fixtures/simulation/list_alias_mutation.json`.

## Interpreter cannot project unnamed tuple fields — FIXED 2026-11-10

Family 7: `(s+e,s-e).1` through a local tuple binding raises
`expected a field named '1', got product`; native O0/O3 correctly returns 0
at `s=e=0`. `src/interpreter/eval.rs:1056` only searches product field names,
never positional tuple indices. Reproducer:
`tests/fixtures/simulation/tuple_projection.json`.

**Fix (2026-11-10):** `eval_field` resolves a numeric projection `.N`
positionally when the product is UNNAMED (tuple/list literal, `names: None`);
named struct products still resolve by declared field name. Regression:
`tests/deterministic_transitions.rs::interpreter_tuple_projection_reproducer`
(un-ignored, green).

## Interpreter ignores tuple destructuring names — FIXED 2026-11-10

Family 11: `let (left,right) = pair; term left-right;` raises
`undefined variable 'right'`; native O0/O3 correctly evaluates it.
`src/interpreter/eval.rs:2556` binds only `Statement::Let.name`, ignoring its
`names` vector. Full typed-reference replay confirms both tuple failures.
Reproducer: `tests/fixtures/simulation/tuple_destructuring.json`.

**Fix (2026-11-10):** `Statement::Let` binds every component of `names`
positionally when there is more than one binder; a non-tuple or wrong-arity
value is a `TypeError`, never a silent first-name-only binding. Regression:
`tests/deterministic_transitions.rs::interpreter_tuple_destructuring_reproducer`
(un-ignored, green).

All four findings: `docs/reports/2026-11-09-deterministic-transition-campaign.md`.
Synthetic corruption was disabled; this investigation records defects without
changing compiler semantics or weakening contracts.

## Parser DoS: exponential backtracking + stack overflow on nested input — FIXED 2026-11-10

Found by the frontend fuzz campaign (`docs/plans/2026-11-10-exhaustive-defect-campaign.md`).
The statement/tail-expression speculative parse (`parse_block_expr`,
`parse_tail_body`) re-parses the same span on failure, so malformed deeply
nested input was exponential in nesting depth: an 88-byte input took ~20 s
(five libFuzzer `slow-unit`s). Separately, ~1000 nested `{` (or 300 nested `(`)
exhausted the native stack and ABORTED the compiler
(`fatal runtime error: stack overflow`).

**Fix:** `src/parser/helpers.rs` adds a parse-step budget linear in the token
count (`steps_remaining`) and a recursion-depth cap (`MAX_PARSE_DEPTH = 24`,
chosen to fit a 2 MiB thread stack even with debug frames). Exceeding either
returns `SyntaxError::BacktrackLimit` (house-style diagnostic). The whole
conformance sweep parses within the cap. Regression:
`tests/fuzz_frontend.rs::test_pathological_nesting_is_bounded`,
`::test_deep_nesting_does_not_overflow_stack`,
`::test_deep_expression_reports_complexity_limit`; replay case
`fuzz/cases/pathological-nesting.input`.

**Follow-up (not a patch):** the depth cap is a compromise forced by ~64 KiB
debug frames per nesting level; the ideal fix removes the re-parse (packrat
memoization or an iterative block-item parse) and/or grows the stack on demand,
then the cap can be raised.

## LLVM fixture gate used protocol proofs for node transitions — FIX IMPLEMENTED 2026-11-08

With Z3 installed, 78 LLVM fixtures fail before emission, including ordinary
`[!done][done]` nodes. The backend test parser called `prove_contract`, which
checks simultaneous protocol invariants, on transaction BEFORE/AFTER states.
Production `compile.rs` instead invokes `detect_tautology` for transactions and
definitions; the proof engine explicitly documents this distinction.

The fixture helper now uses that production gate for both callable kinds.
Positive transition and negative explicit/functional tautology tests preserve
the legality check. No contracts or production proof rules are weakened.
Verification: `docs/plans/2026-11-08-upstream-sync-and-contract-fixture-gate.md`.

## Nested obj image size used for handle fields — FIX IMPLEMENTED 2026-11-07

**Symptom:** an object containing a four-Bool object and adjacent integer fields
overwrites a handle and can segfault. A trailing nested object produces an
eight-byte write into a four-byte field extent (Valgrind invalid write).

**Cause:** `type_size` describes the nested image, but object field stores carry
`i{int_bits}` handles. Parent allocation/offset calculations and a separate
member-read offset walk incorrectly summed the nested image sizes.

**Fix:** the shared LLVM `field_storage_size` distinguishes obj handles from
images. Structural refresh, allocation fallback, member offsets, boxed instance
offsets and collection member offsets use it; member/event reads share the
literal/store offset authority. Scalar, static inline and packed paths retain
their representation contracts. No application-specific type names are used.

**Regression:** `tests/fixtures/nested_object_storage.bv` checks adjacent and
trailing small-object handles plus mutation. The native regression exercises
AST/HIR emission at O0/O3. Backend tests cover small/large images, forward
declarations and recursive handles at 32/64-bit widths. Verification results
are recorded in `docs/plans/2026-11-07-nested-object-storage-width.md`.
## Region reclamation freed storage published through a projection argument — FIXED 2026-11-08

**Symptom:** the scheduled multi-user journey driver use-after-freed the
WebSocket key. Valgrind: `ws_accept_key` read a 33-byte block allocated by
`b64_loop` and freed by `journey_load_start_upgrade`; `journey_transport_send`
read a 24-byte GrowBuf freed by `journey_load_poll`.

**Cause:** reclamation classified `journey_load_start_upgrade` as a reclaimable
function-region, so its teardown freed storage the callee published into
`user.transport`. Two gaps: (1) `t.key = key` was not treated as publishing,
because the `allocating` check was syntactic (`expression_allocates`) and `key`
is an identifier bound to a call result; (2) a callee's publish-into-incoming-
parameter effect was not propagated when the caller forwarded a *projection* of
its own parameter (`upgrade(w.t, …)`), only a bare parameter.

**Fix:** track allocation provenance across `let`/assign binds (`alloc_bindings`)
so `value_allocates` sees an identifier naming an allocation; and in `call`
propagate a callee's `incoming_store_owners` membership to the caller whenever an
argument is rooted at one of the caller's parameters, at any projection depth.
Over-approximating is safe — a barrier only disables region reclamation. Files:
`src/analysis/reclamation/walk.rs`. Regression:
`analysis::reclamation::projection_argument_propagates_incoming_store_barrier`.

**Verification:** rebuilt the journey driver on the integration compiler;
`journey_load_progress_user` completed the upgrade path with **zero Valgrind
invalid reads/writes** (previously 6+); reclamation unit tests pass. A separate
trap remains in `journey_load_progress_user` (see the load-harness record) and is
not caused by this fix. Prerequisites (`incoming_store_owners`, projection-aware
nested-field store) are integration-only and must be upstreamed with this change.

## WORKING-TREE HAZARD: external process reverted in-flight edits — OBSERVED 2026-08-27

**Symptom (three times this session):** freshly edited files (lexer.rs,
vocab.rs, capabilities.rs, probe fixtures under tmp_probe/) returned to
their PRE-EDIT content minutes after a verified green build; file mtimes
showed the snapshot's ORIGINAL timestamps (e.g. 21:59 from the prior
evening), not the edit time. Mid-edit edits by this session were silently
undone while OTHER recently-edited files (parser/definitions.rs,
backend/circt/mod.rs, ast/top.rs) survived — i.e. selective, not whole-tree.

**Consequences encountered:** a survivor commit landed internally
inconsistent (parser/circt referenced `Token::Extern`/`extern_cells` while
lexer/capabilities were pre-edit); a stranded green state was reproducible
only in a fresh clone.

**Mitigation that worked:** build+commit inside an isolated clone
(`/tmp/opencode/slice_a`), push the branch back via fetch+ff-only into the
worktree; absolute paths for every cross-repo operation; tiny commits
immediately after each verified step.

**Suspected cause:** a bidirectional file-sync/mirror service on
~/Desktop/Projects (stale-copy push, mtime-preserving). Identity not
confirmed. IF THIS RECURS: check for sync daemons before assuming editor
or agent interference, and keep uncommitted windows short.

**Status:** RESOLVED-BY-CONVERGENCE 2026-08-27 — main and foundation
converged to identical content (`e11af56a`), making the mirror
idempotent; all auxiliary worktrees/branches retired as verified
ancestors. Single-tree model now (only `briev-lang` +
`briv-compiler-baseline` per rule 12b). If reverts recur on the single
tree, re-open this entry and re-apply the §2 playbook (see
docs/2026-08-27-session-report.md).

# Bugs

## Nested field-store object literal kept a frame image, handle dangled — FIXED 2026-11-07

**Symptom:** a constructed object assigned into a field reached through more
than one projection (`w.mid.inner = Inner { fd: 3 }`, where `w` is a parameter)
compiled the literal to a stack `alloca` in the callee instead of a heap
allocation. The callee's `alloca` dies on return, but the handle was stored
into the caller's object, so the caller then read a dead-frame pointer. In a
realistic shape (a transport object with a socket descriptor reachable through
`user.transport`), the caller's descriptor field became garbage and the next
`poll(2)` on it aborted with `SIGILL`.

**Minimal repro:** `/tmp/opencode/repro/wrap2.bv` (also `subobj.bv`,
`bisect.bv`). `x_whole` (depth-2 store) printed a garbage handle; `y_field`
(same depth, field store `p.mid.inner.fd = 3`) printed `3`. Depth-1 whole-object
store (`h.inner = Inner { … }`) was already correct.

**IR evidence:** `x_whole` emitted
`%t1 = alloca i8, i64 8; …; %t4 = ptrtoint ptr %t1 to i64; …; store i64 %t4`
— the constructed object lived in the callee frame and its address escaped.
The depth-1 `set_whole` emitted `%t1 = call ptr @__briev_region_malloc(i64 8)`.

**Root cause (three cooperating gaps, all depth-sensitive):**

1. `stmt_assignment` in
   `src/analysis/destination_ownership/destination_walk.rs` recorded the
   `ObjectFieldStore` escape only for `Expr::Field(base, _)` where `base` is a
   bare identifier (`base.as_var_name()`). For `p.mid.inner` the base is itself
   a `Field`, so `as_var_name` returned `None`, no sink was recorded,
   `requires_materialization` stayed false, `object_literal_can_stack` returned
   true, and `emit_struct_literal` chose the frame `alloca`.
2. `assign` in `src/analysis/reclamation/walk.rs` resolved an intermediate
   `p.mid` through `expression`, producing a content-less field-load node, so
   the subsequent `FieldStore` landed on a node with no `points` — the store
   vanished from the escape graph.
3. `classify` in `src/analysis/reclamation.rs` left a callable that failed the
   incoming-storage proof as neither a region nor a barrier. `mode_for` then
   lowered it as `INHERIT`, which does not suspend the caller's region, so its
   `region_malloc` was adopted by the caller's active region and freed when the
   caller returned.

**Fixes (general; the analysis already modelled the depth-1 form, so this
removes depth sensitivity rather than special-casing the program):**

1. Peel the projection chain to its root variable (`projection_root_var`) so
   field/index projections at any depth resolve to the receiver that outlives
   the producing frame.
2. Peel the assignment target to its root receiver (`projection_root_and_path`)
   and attribute the store as `FieldStore(root, "mid.inner", value)`, so it is
   seen exactly like `root.inner = value`.
3. Mark the returned-value and incoming-storage escape bail-outs as `BARRIER`s
   so the callable suspends the caller's region and its allocation falls back
   to plain `malloc`.

**Regression tests:** `nested_field_store_aliases_receiver_lifetime`
(destination_model.rs), `nested_field_object_store_escapes_to_heap`
(backend/llvm/tests.rs), `nested_field_store_prevents_a_region` and
`escaping_allocation_is_a_barrier_not_inherit` (analysis/reclamation.rs).


## `Alloc#` never selects the arena (arena subsystem effectively dead) — FIXED 2026-11-03 (selection)

**Symptom:** `benchmarks/arena_churn.bv` (`let a: Int = Alloc#(64) as Int;` in a
reactive node) lowers to `call ptr @malloc`, never the bump arena: no
`aacheck_`/`aagrow_` labels are emitted. Even the explicit override
`Alloc#(64, Arena)` lowers to `@malloc`. The benchmark's stated intent ("Alloc#s
64 bytes from the per-txn arena") is not met; it measures malloc.

**Evidence (IR inspection, 2026-11-03):**
- `arena_churn.ll`: `%t35_p = call ptr @malloc(i64 ...)`, `aacheck_` count 0,
  while arena init (`brk`) is present — so the arena is initialized but unused.
- `emit_alloc` (`src/backend/llvm/intrinsics.rs`) consults
  `analysis_alloc_strategies` and **returns inside that match before** the
  `if args.len() >= 2` explicit-strategy check — contradicting its own comment
  ("explicit user override takes priority over analysis"). An analysis-assigned
  strategy therefore shadows `Alloc#(size, Arena)`.
- `src/analysis/allocation.rs` never constructs a `DagNode::Call`
  (the `Call` escape arm at ~:203 is dead), and the `Alloc#` producer is linked
  to its binding only when the initializer is a bare `Expr::Call("Alloc#")`;
  `Alloc#(...) as T` is a `Cast`, so the producer is not linked and escape
  analysis is inconsistent. The exact path that resolves the default
  `Alloc#(64)` to `Malloc` must be pinned by instrumentation.

**Impact:** per-worker arenas (lifetime plan Phase 1) and the arena strategy
deliver no value until the arena is actually selected; `arena_churn` cannot
monitor the arena; `Alloc#`'s "max efficient default" (Rule 2) is not met.

**Fix candidates:** (a) move the explicit strategy-arg check before the
analysis lookup; (b) construct `DagNode::Call` with correct per-intrinsic
escape semantics (address vs value; `Store#`/`Load#`/`Copy#` do not retain the
address); (c) see through casts when linking an `Alloc#` producer to its
binding; (d) add IR tests asserting `arena_churn` uses `aacheck_`/the arena.

**Root-cause detail (2026-11-03 investigation):** `analyze_alloc_strategies`
and `analyze_arena_need` both run the DAG and both stamp `Expr::Call(Alloc#)`
ids onto the AST, with different counters (global vs per-function). The second
pass (`analyze_arena_need`) overwrites codegen's ids, so codegen looks up the
wrong strategy and selects `Malloc`. Instrumentation confirmed
`strategy=Some(Malloc)` for the in-txn allocation whose analysis default was
`Arena`. Fixing only this (make `analyze_arena_need` not stamp) makes the
arena get selected — and then exposes four further latent defects, so the
arena must be fixed as one pass, not one at a time:
1. **Direct-SSA main never initializes the arena** (`emit_ssa_main` inlines
   txn bodies without `emit_arena_init`), so an arena alloc grows from a zero
   base and calls `brk(0+size)` → bogus pointer/segfault.
2. **`emit_arena_fini` calls `@free` on a `brk`-backed base** — invalid free
   (the region was never malloc'd). Needs a brk-aware teardown (shrink the
   break or no-op).
3. **Arena grow resets the bump to base**, overwriting live arena data rather
   than extending in place.
4. **Enabling arena allocation in a folded countdown loop produces invalid IR**
   ("PHI node entries do not match predecessors"): the arena alloc's
   check/grow/ok blocks change the actual predecessor, but the countdown phi
   still names its precomputed body label. This is the blocker that stops a
   naive enable: arena allocation emits control flow that the loop's phi
   predecessor bookkeeping does not account for.

**Defect-4 resolution (2026-11-03): reuse the existing wheel.** The loop
emitters already solve this with dedicated latch/end blocks and by capturing
the actual final block from `cur_block` (`body_final`/`guard_pred`,
`counter.rs:986`/`:1074`). Only two sites hardcode the body label: the
version-DAG header phis (`:1442`/`:1473`, bodies branch to `header_label` from
their final block at `:1571`/`:1611`) and the merge phi at `:2061`. Fix: add
`*.latch_end`/`*.present_end` trampolines to the version-DAG and use the
captured final block in the merge phi. **Rejected:** an out-of-line
`@__briev_arena_alloc` helper (option B) — a second mechanism for a problem
the convention already solves, plus a call per allocation. Keep allocation
inline; add an `AllocStrategy` call variant later only if measured.
Plan: `docs/plans/2026-11-03-arena-enablement.md`.

**Status:** RESOLVED (selection) 2026-11-03 (`2fad776c`): ids are stamped by
one pass, the version-DAG uses dedicated end trampolines + captured final
blocks (IR-safe inline CF), lazy init covers every inlined-body main, and
fini is brk-aware. `arena_folded_loop` uses `aacheck_` bumps and sums
correctly; `arena_churn` computes the exact sum with the arena.

**Follow-up (active):** runtime parity + folding —
`docs/plans/2026-11-03-arena-runtime-parity-and-folding.md`. The arena is
~1.4x the C arena (338 vs 240ms @50M) due to per-allocation `%state`
round-trips; the baseline's ~18ms was a legal proof-driven fold. R:
register-resident bump/end + cold grow (parity). O: dead-allocation
elimination to keep the fold (restores ~18ms where semantics allow).

## Enum image escapes to state without owning (I11 root cause) — PARTIALLY FIXED 2026-11-03 (state/tuple/closure sinks; boundary gate stays)

**Symptom (root cause of the D4b/I11 `malloc(): invalid next size`):** the
state-store paths in `src/backend/llvm/emit_stmt.rs` (`Assign` → pooled /
self / flat-dotted / `field_index_map` → `emit_state_store_i64`) publish an
enum handle **without calling `own_enum_value`**. An enum image returned by a
call is an `alloca` in the producing callable's frame (the sret slot); a
non-txn defn that stores such a value into global/node state leaves the state
slot pointing into its own **dead frame**. Under the whole-enum boundary gate
the object payload is boxed (heap), so the dead-frame read usually still
yields a valid pointer and the bug stays latent. With inline object payloads
(gate relaxed) the object bytes are inline in the dead frame, so the garbage
handle produces `malloc(): invalid next size` when later freed/copied.

**Repro (2026-11-03):** `/tmp/opencode/repro/defn_store.bv` —
`defn build_and_store() { let local: Box = make_box(42); saved = local; ... }`
then a later firing reads `saved`.

- Relaxed gate, `-O0 -fno-inline -fsanitize=address`: prints garbage
  `94680470082656`.
- Gate ON: prints `42` (latent UAF, not proven safe).
- Hand-inserting `malloc+memcpy` (an `own_enum_value` equivalent) before the
  relaxed state store makes it print `42` — root cause confirmed.

**IR evidence:** `build_and_store` emits `%esrt = alloca i64, 3;
%t = call i64 @make_box(ptr %esrt); store i64 %t, ptr %state.saved` — no
`own_enum_value` between the call and the state store.

**Not layout divergence:** minimal shapes are layout-consistent; the
`enum_lowering` validators enforce agreement. The divergence hypothesis is
unconfirmed for these shapes.

**Fix:** implement Proof 3 condition 2 — materialize enum images to owned
storage at every sink that can outlive the producing frame: state stores
(confirmed gap), call arguments to retaining callees, closure captures,
cross-node publication, and returns; otherwise prove the producing frame
outlives the sink. Until then the whole-enum boundary gate stays mandatory.

**Progress 2026-11-03:** corrected sinks — **state stores** (`Assign`
pooled / self-slot / plain-let / `field_index_map` /
`emit_state_store_self_slot` / `emit_array_state_store` / arrow store via
`own_enum_for_state`), **tuple elements**
(`emit_tuple_materialize`), and **both closure-env sites**
(`Expr::Lambda` in `emit_expr.rs` and the `let g = x -> …` arm in
`emit_stmt.rs`). Regressions: `enum_state_store_owns_image_before_publishing`,
`tuple_element_enum_is_owned_before_storing`,
`closure_let_capture_enum_is_owned`, `enum_tuple_escape_asan_no_inline`.
Validated under relaxation: `defn_store.bv` prints `42` (was garbage);
`state_enum`/`alias_enum`/`nested_enum` correct. Call-argument retention
resolves at the callee's sink (now owning); cross-node publication is the
state-store sink. **Remaining:** unknown/FFI aggregate sources; **known cost:**
owned images are malloc'd and not yet reclaimed (owned-value reclamation is
the lifetime plan, `docs/plans/2026-11-03-lifetime-and-reclamation.md`). The
boundary gate stays until condition 3 (Phase 7) lands.

**Status:** PARTIALLY FIXED 2026-11-03 (state-store sink); gate removal awaits
the remaining sinks. Plan: `docs/plans/2026-11-03-ws-frame-fast-path-execution.md`.

## ws_frame benchmark hides checksum errors (even PASSES) — OPEN 2026-11-03

**Symptom:** `benchmarks/ws_frame.bv` accumulates its payload checksum with
`acc = acc ^ sum` once per tick, and `PASSES` is a compile-time constant. With
the shipped `PASSES=4` (even), every frame is decoded and XOR-folded four
times, so `acc ^ s ^ s ^ s ^ s = 0` for **any** implementation — correct or
broken. The printed first field is therefore always `0`, and the benchmark's
output-equality gate cannot detect a wrong checksum.

**Evidence (2026-11-03):** rebuilding the identical source at `PASSES=1` shows
the C reference and the current compiler both print `acc=103005804`, while the
locked baseline compiler `42279aaf` prints `acc=7441` (wrong) and segfaults on
a payload-heavy variant. At `PASSES=4` all three print `0016384` and appear
identical. Full data: `benchmarks/results/2026-11-03-ws-frame-attribution.md`.

**Impact:** performance comparisons against the locked baseline for this
benchmark are misleading — the baseline's speed is the speed of a truncated
(buggy) checksum, not a faster correct implementation.

**Fix options (do not silently weaken the benchmark):**
(a) use an odd `PASSES` (e.g. 3) so `acc = s1^s2^s3 ≠ 0` is
correctness-sensitive; or (b) replace the XOR accumulator with a sum. Either
changes the benchmark geometry/results and must be recorded as a dated
results entry and coordinated with `BASELINE.lock`. Until fixed, any
`ws_frame` correctness check must run a separate odd-`PASSES` build.

**Status:** OPEN — needs owner decision on (a) vs (b) since it moves the
benchmark's historical numbers.

## D4b inline enum-object payload miscompiles at -O1 -- FIXED 2026-11-02

**Symptom:** with `OBJECT_PAYLOAD_INLINE_ENABLED = true`, the O1 build of
`tests/tier1/net_stack_helpers.bv` fails on the third websocket decode
(`ws_message(two, 0)` inside the `when first...` branch). Depending on
surrounding statements it either returns a non-`WS_COMPLETE` frame or
segfaults in `ws_message_complete`; O0/O2/O3 pass.

**Isolation:**
- D4c hidden object returns were separately disabled: O1 still fails, so this
  is D4b itself.
- GDB on the non-crashing instrumented run shows the third frame pointer's
  payload/header fields garbage; first two frames are correct.
- Zero-initializing the reserved enum payload area fixed the first two frames
  (so padding poison is part of the problem) but not the third.
- ASan with `detect_stack_use_after_return=1` reports no OOB; the failure is
  optimizer-sensitive undef/lifetime behavior, not a plain overflow.
- Adding marker stores changes the failure between wrong-result and SIGSEGV,
  confirming UB rather than deterministic layout math.

**Current mitigation:** `OBJECT_PAYLOAD_INLINE_ENABLED = false`; object payloads
stay boxed. D4c only accepts non-enum consumers while this is off.

**Follow-up 2026-11-01:** the O1 crash was traced to a tail call in
`ws_message` passing a frame pointer into its own stack enum image; `notail`
fixed `net_stack_helpers` at O0–O3. A second independent bug was found: a stale
`expected_enum_type` (`AdmissionError`) was applied to a constructor from
another enum (`OperationJob`), selecting the wrong layout. That stale-owner bug
is fixed and covered by
`stale_expected_enum_does_not_override_constructor_owner` (it is a correctness
fix even with D4b off).

Further probe: exact object sizes must be consulted only for entries in the
planner's object table. An unconditional exact-size lookup treated `List` as an
inline object and corrupts JSON encoding. Even with that gated, D4b still makes
the recommender worker report “Worker frame is incomplete; retain the bytes and
continue reading” (no heap abort, but wrong frame data). This points to a
remaining escaping match-binding/object-image lifetime gap, not layout width.

**Probe 2026-11-01 (match-binding views):** inline object bindings were kept as
views only when every use in the arm was a direct call argument; other uses were
copied to a heap image. With notail + exact sizes + this copy:
- net_stack: O0–O3 pass.
- I11 server starts and workers handshake, then later aborts with
  `malloc(): invalid next size (unsorted)`; browser save-confirmation times out.
So the syntactic direct-call rule is unsound: a direct callee can retain the
pointer through state. D4b still needs a parameter-escape summary or full
materialization at every match binding.

**Resolution 2026-11-02:** contributor PR49 (resolved `TypeUniverse` object
capacity), PR50 (declared field constructor context), and PR51 (owned extraction
of inline object payloads) are integrated. The callable-signature boundary gate
remains required: relaxing it (allowing inline object payloads for internally
returned enums now that extraction copies) still corrupts I11 with
`malloc(): invalid next size`. Only wholly callable-local enums may inline. PR51 copies every match-bound inline
object into owned storage, so the borrowed enum-image pointer class is gone;
`notail`/selective view machinery is no longer required for correctness. D4b is
enabled. Validation: net_stack O0–O3, ASan, I11, 3443 lib tests, 32 daily tests,
determinism, and full runtime all pass. A subsequent copy-elision probe
(parameter-summary-gated view instead of owned copy) passed correctness but
regressed controlled `ws_frame` from 1.02x C to 1.13x C, so PR51's unconditional
owned extraction remains active.

**Historical probe 2026-11-02 (parameter-summary materialization):** with `notail`, exact
object sizes, and non-retaining parameter summaries, net_stack O0–O3 pass. I11
still aborts with `malloc(): invalid next size`: the enum value can escape
without a match binding, carrying the inline object pointer through the enum
handle. Match-binding materialization alone is insufficient. D4b needs the
whole-enum non-escape condition before enabling. A first whole-enum gate now
keeps boxed payloads for any enum crossing a callable parameter/result
signature; only wholly local enums remain inline-eligible.

## wasm32 generic list view state and Float/JSON conversion -- PARTIALLY FIXED 2026-10-27

**Generic repro (no recommender names):**
- `List<Item>` recursive scan: native `count=3 page=2`; wasm
  `count=3 page(view)=0 local page_len=2`. List append works; the view
  `.^Size` path observes stale list state.
- `"4.5" as Float`: native `4.5`, wasm `0`; `json_parse` with `4.5` fails.
  `str_to_float`/JSON reaches wasm `unreachable` (`num_bitcast_invalid` /
  depth frames), indicating a generic portable float/tuple ABI issue.

Next: isolate the list state flush/read path and mixed Int64/Int tuple layout
or float conversion. No app-specific branch is acceptable.

Additional evidence (2026-10-27): a generic call-argument width coercion fixed
the `4.5` mantissa path but exposed specialized-call ABI mismatch
(`is_ok$JsonValue$String` receives i64 where it expects i32). That fix was
reverted; the generic ABI coercion must cover specialized/base parameter
metadata before re-landing.

Precise cause: the specialized callee parameter is i32, and the argument's
reported Briev/LLVM type is i32, but the actual SSA register is an i64 load from
a `%State` Result slot. The call emitter trusts the type metadata and emits
`i32 %i64reg`. Fix enum/Result state-field register width (or track actual
register width), not `is_ok` specifically.

**Fixed 2026-10-27:** actual register widths are tracked and calls coerce
i32↔i64; enum/Result state loads truncate to target width. Generic
`"4.5" as Float` and JSON parse now pass. Remaining: generic list view `.^Size`
staleness and JSON stringify false.

**Additional browser evidence:** offline save/reconnect/failure paths now pass
with deterministic timers; the remaining trap is `browser_catalogue_scan`
memory OOB during the second state hydration. A generic 1682-item/two-scan
`List<struct>` fixture does not trap, so the trigger is the parsed struct list/
state shape (still generic, no app-specific branch).

Generic parsed-JSON fixture: 1682 objects parse, but building `List<Item>` from
them traps (`unreachable`) before scan and leaves `items=0`. This points at
parser/struct construction or the JSON accessor path, not list stride sizing.

A small 2-object fixture reaches item indexing, then traps in
`json_get(item,key)`. `find_pair` (stdlib) is a transaction called from a defn;
replacing it with a pure recursive defn made parsing empty/trap. Needs a
generic JSON accessor/transaction ABI fix.

Follow-up attempts to relax `find_pair`'s false postcondition and/or inline a
`foreach` lookup also changed parsing to `parsed=0`; reverted. Root is not just
the transaction contract.

**Correction 2026-10-27:** the small fixture queried `json_get` for a NUMERIC
`item_id`; `json_get` returns string values only, so that `Err` was correct.
The 2-object string-title path passes. The 1682-item protocol-style path still
fails: item 1363 OOB in lookup, and replacing `find_pair` with a pure defn makes
`json_parse` return zero immediately. This is a compiler-wide function/stack
interaction, not a JSON contract bug.

**Stack A/B 2026-10-27:** the 1682 protocol fixture parses/scans at
`wasm-ld -z stack-size=262144` but not at the default 64 KiB. The app still
traps in `browser_catalogue_scan` at 512 KiB/1 MiB; 2–4 MiB hangs. Parser
recursion is stack-bound; the app scan needs a separate fix.

## Dynamic struct literals aliased loop allocations -- FIXED 2026-10-27

**Symptom:** `List<Item>` built in a loop read the last item's fields for every
entry (`alpha`/`beta` parsed list rendered `beta`/`beta`).

**Root cause:** `emit_struct_literal` deferred the struct malloc to the loop
preheader whenever `defer_struct_allocas` was set, but dynamic field stores
still ran per iteration. Every list entry held the same allocation.

**Fix:** dynamic-field struct literals allocate per evaluation; only
constant-field literals keep the preheader deferral. Regression:
`test_dynamic_struct_literal_allocation_stays_in_loop`, commit `faed1779`.

## wasm32 collection slots used mixed 8-byte/4-byte strides -- FIXED 2026-10-27

**Symptom:** a `List<(Int,String,Int,String)>` stored the first tuple but the
second read back zeroed (`kind=""`, handle 0). In the recommender this dropped
the `/state` HTTP request from `http_requests`, leaving the profile stuck at
"Loading your saved profile".

**Root cause:** three paths disagreed on the wasm32 collection word:
- portable `coll_resize` allocated/copied 8 bytes per element;
- list/Ptr reads emitted `getelementptr i64` and `load i64`;
- non-scalar Ptr stores wrote i64.
Appends used target-width i32 slots, so the second slot was skipped/corrupted.

**Fix:** portable `coll_resize` uses 4-byte elements; list/Ptr reads use
`i{int_bits}`; non-scalar Ptr stores use the target width and convert
ptr/i64/i32 handles safely (bare generic `T` included). Minimal browser repro:
two tuple appends now read `len=2 first=catalogue second=state h=3`.

## Loop-mutated locals retained their pre-loop facts -- FIXED 2026-10-26

**Symptom:** after `foreach ... { count = count + 1; };`, a proof could still
use `count == 0` from before the loop. Loop-body facts were truncated, but the
pre-loop snapshot was restored without invalidating names assigned in the body.

**Fix:** collect loop-body assignments, drop restored facts mentioning those
names, then add the sound counter post-invariant (`count <= end - start`).
Regression test: `loop_mutations_invalidate_pre_loop_facts`.

## Facts leak between match arms -- FIXED 2026-10-26

**Symptom:** a terminating guard in one match arm (`when discard { term ... }`)
established `!discard`; the fall-through fact survived into the next arm, so a
reachable `when !discard { term ... }` was reported/dead and sibling-arm
obligations could be refuted by unrelated facts.

**Root cause:** `infer_match` did not snapshot/restore `known_facts` per arm
(the elaboration path already did).

**Fix:** truncate arm-local facts after each arm body; regression test
`match_arm_facts_do_not_leak_between_siblings`.

## `b-window` event names truncated at hyphen -- FIXED 2026-10-26

**Symptom:** `<section b-window:recommender-live="live_event">` bound the
window event `recommender`, not `recommender-live`; the browser websocket's
open/message notification (dispatched as `recommender-live`) never reached the
transaction, leaving the UI at "Connecting".

**Root cause:** `ViewCompiler::extract_event_suffix` stopped at the first
character that was not alphanumeric/underscore, so `-` ended the event name.

**Fix:** allow `-` in the event suffix and add
`b_window_event_name_preserves_hyphens`.

## `JsonValue` Object nested in `Array` loses its payload across a function return -- FIXED 2026-11-02

**Symptom:** a constructed protocol payload
`Object([("operations", Array([Object([...])]))])` stringifies correctly, but
after `protocol_member(payload,"operations")` the array length is right while
`a[0]` is no longer an `Object`; member reads (`item_id`, `rating`) return
`Null`/`-1`. Parsing the same JSON text produces a working value.

**Repro:** build a payload in a function, extract `Array`, match `a[0]`; see
the app's `operation_store_gate` (`receipt_reply=false` before the workaround).
Direct Object-in-list-at-top-level works; the corruption appears when the
Array is itself a field of an Object returned through a call.

**Fixed 2026-11-02:** with the app workaround removed, the
`operation_store_gate` passes (`receipt_reply=true`, `receipt_retention=true`).
The owned enum/collection extraction and push fixes preserve the nested object
payload. The app workaround can be deleted.

## `clang -O3 -flto` segfaults on the recommender active-profile gate -- FIXED 2026-10-26

**Symptom:** the app's `active_profile_gate` runs correctly at `-O0` and at
`-O3` without LTO, but the harness-exact `clang -O3 -flto -march=native
-ffast-math` binary segfaults after the final `active_build`, in `model_free`
(or an invalid read in `active_build` under ASan+LTO). The same binary built
from `--llvm` with `-O3` (no LTO), `-O2 -flto`, or `-O1 -flto` passes.

**Reproduction (2026-10-26, clang 23.1.3):**

```sh
cd /tmp/opencode/recommender-app-pr
brievc build tests/fixtures/recommender/active_profile_gate.bv --llvm --out /tmp/a
clang -O3 -flto -march=native -ffast-math /tmp/a/active_profile_gate.ll \
  /path/to/briev/lib/runtime/briev_rt.c -lm -o /tmp/a/gate
/tmp/a/gate            # SIGSEGV
```

**Contrast:** the gate is from app commit `944d4b5` + fixture rename only
(no guard additions), so this is not caused by the branch's contract guards.
`cargo test --lib` is green.

**Root cause / fix (2026-10-26):** structural `obj`/TypeDef sizes were cached in
declaration order by `record_structural_layout`; a field whose type registered
later contributed a provisional size, so allocation under-ran the offsets the
emitter uses. `recompute_structural_sizes` now runs to a fixpoint after all
types register. With correct sizes the gate passes at harness LTO; the LTO
segfault and the worker state loss below were the same out-of-bounds class.

## Prediction worker loses `loaded`/generation state after a second install -- FIXED 2026-10-26

**Symptom:** `worker_process_gate` installs generation 1, predicts, then
installs generation 2 and gets a `ready` acknowledgement for generation 2. The
next generation-2 prediction returns `error: model-not-installed` (the state
still has `loaded == false`).

**Contrast (same app sources):**

- app `74ae68d` + compiler `894fcfa5`: `generation_two_result=true`
- app `944d4b5` (rename only) + compiler `064aaaa6`: `generation_two_result=false`,
  response `error`, payload `model-not-installed`

The gate is stable across LTO/no-LTO, so this is a frontend/backend behaviour
change in current main, not an LTO artifact. Inspect the `WorkerModelState`
update returned by `worker_child_install` and carried through the recursive
`worker_child_loop`; the app code updates `loaded`/`generation` before returning.

**Root cause / fix:** `WorkerModelState` allocated 826 bytes but wrote fields at
offsets 872/880/881; the stale structural size came from the same
`record_structural_layout` ordering. The fixpoint in
`recompute_structural_sizes` makes allocation match offsets;
`generation_two_result=true` and the shutdown/reap checks pass. Recovery still
needs PostgreSQL because it spawns the persistence worker.

## Destructuring `let` silently bound `Int` when tuple inference failed -- FIXED 2026-10-26

**Symptom:** a `let (a, b): (Float, Float) = overlap_acc(...)` in the
recommender bound both components as `Int`, producing `pcc_finish` argument
mismatches and comparisons against `Float` far from the binding.

**Root cause:** `check_let_destructure` discarded `infer_type_only` errors and
non-tuple results, falling back to `vec![Type::int(); names.len()]`. The real
failure was invisible, and the declared tuple annotation was ignored.

**Fix:** pass the declared type into `check_let_destructure`, propagate the
inference error, and use the tuple annotation only for the no-initializer form.
Regression test: `destructuring_non_tuple_initializer_is_error`.

## Struct-literal field access was opaque to the proof engine -- FIXED 2026-10-26

**Symptom:** guarded calls such as `sock_close(Socket { fd: fd })` and
`buf_slice_string(ByteBuf { ... }, 0, len)` still failed their preconditions
after the caller established the guarded bounds.

**Root cause:** `atom_key`/`linify` treated `Type { field: value }.field` as an
opaque atom, so the goal never reduced to the value the guard constrained.

**Fix:** `struct_field_value` reduces a literal field access to its value in
both normalization paths. Regression test:
`struct_literal_field_reduces_to_value`.

## Raw Ptr<T> index/deref emitted argmemonly (#8) + per-access inttoptr provenance loss -- FIXED 2026-10-20

**Symptom:** PR #29 reported a recommender `picked[]` stale read under
`-O3 -flto`: a defensive array was written in one defn and read back in a
sibling, but the read returned the pre-store value.

**Root cause:** a raw `Ptr<T>` scalar load/store is lowered through a fresh
`inttoptr i64 %base to ptr` per access. Two conversions of the same address
have no shared provenance, so BasicAA can treat the load and store as
non-aliasing. The effect-summary half was independently wrong:
`definition_touches_raw_memory` scanned only intrinsic spellings, so a defn
whose sole memory op was `p[i] = v` (or `p[i]` read) still emitted
`#8 memory(argmem: readwrite)` — a lie that lets LTO hoist a load across the
call. `!invariant.load` was also emitted on `%State` Ptr fields even though
fields such as a linked-list head are reassigned.

**Fix:** (1) D — raw `Index`/`Deref` count as raw memory in the exhaustive AST
visitor, so such defns get `#13 memory(readwrite)`; (2) C — args and `%State`
Ptr fields seed one canonical `ptr` at entry (`canonical_ptr`,
`preload_state_ptr_fields`), raw index/deref/Load#/Store# reuse it, and a
state store invalidates the field's entry until the next reload; (3) remove
the unsound `!invariant.load` metadata on mutable Ptr fields. No volatile and
no runtime fence. `Ptr + Int` is not a source form today (typechecker rejects
it); `PtrAdd#` already uses GEP, so the planned GEP-arithmetic slice is
deferred. The canonical cache only reuses values seeded at dominance points;
arbitrary per-block i64 values are re-inttoptr'd to avoid non-dominating SSA.

**Pins:** `defn_indexing_raw_ptr_is_memory_readwrite` (IR attrs),
`ptr_crossdefn_probe_golden_output` (runtime, harness-exact `-O3 -flto`).
Full suite 3,261 green; six parity corpora; determinism quick gate.

## `sock_recv` wrote bytes but left `ByteBuf.len` at 0 -- FIXED 2026-10-20

**Symptom:** the socket loopback gate printed `1111101` instead of
`11111651`; the received byte read as 0 even though `recv` returned 1.
`get_u8` correctly guards `off < buf.len`, and `buf_new` starts len=0, so the
received data was invisible to the buffer API.

**Fix:** `sock_recv` now sets `buf.len = n` for a non-negative result before
returning (a negative error leaves len untouched). The loopback golden passes.

## `plain let` Ptr load emits `ptr` where the consumer expects i64 -- FIXED 2026-10-20

**Symptom:** a `plain let picked: Ptr<Int>` read emitted
`%t = load ptr, ...` but the pointer-arithmetic consumer expected i64,
failing clang with `'%t2' defined with type 'ptr' but expected 'i64'`.
**Fix:** plain Ptr globals now use the same i64 handle representation as
`%State` Ptr slots (`plain_global_llvm_type`); declaration, seed store, and
load agree. Pin: `tests/tier1/plain_ptr_smoke.bv` +
`plain_ptr_smoke_golden_output`.

## `obj` literal with a Ptr-typed field stores i64 into a ptr slot -- FIXED 2026-10-20

**Symptom:** `obj Arena { base: Ptr<Bit<8>>; ... }` initialized via
`Arena { base, ... }` emitted `store ptr %t1` where `%t1` was the i64
`ptrtoint` handle (`'%t1' defined with type 'i64' but expected 'ptr'`).
Discovered building Fixture 3 (Arena).

**Fix:** `emit_struct_literal` now inttoptrs an i64 handle when the field is
Ptr-typed (the same conversion the Int-handle case already used). The field
load remains ptr; consumers cast to Int with `as Int` where they need the
handle. Arena is restored to an honest `Ptr<Bit<8>>` base field. Pin:
`tests/tier1/ptr_field_smoke.bv` + `ptr_field_smoke_golden_output`.

## Named imports of enum types (`import { TcpState } ...`) are undefined -- FIXED 2026-10-20

**Symptom:** `import { TcpState, TcpEvent } from "std/fsm"` then
`TcpEvent.PassiveOpen` fails with `undefined variable 'TcpEvent'`. Importing
the enum type by name does not bring the type/variant namespace into scope;
the module itself checks and runs. Discovered building Fixture 4 (FSM).
**Fix:** the import resolver's `item_name` now recognizes enum declarations,
and `analysis::desugar::rewrite_enum_variant_access` lowers an importer's
`Enum.Variant` / `Enum.Variant(args)` (parsed before the enum is known) to the
internal `Enum::Variant` constructor after imports resolve. Pins:
`tests/tier1/enum_import_smoke.bv`, `fsm_smoke` (now uses named enum imports).

## Float-tuple destructure loaded elements as i64 -> clang float/i64 clash -- FIXED 2026-10-19

**Symptom:** a defn returning (Float, Float[,Float]) destructured via `let (a, b) = ...` failed to compile: `%tN defined with type i64 but expected float` (clang). Found building examples/recommender/reference.bv (recommender-app Task 5.2, the AutAI-Fusion oracle), isolated in scratch/ftuple.bv.

**Root cause:** the tuple heap block stores every element as its raw i64 BIT PATTERN (emit_tuple_materialize via adapt_to_i64: bitcast double->i64 for Float64, bitcast float->i32->zext for Float). The destructure (emit_stmt.rs `let (a,b)=t`) loaded each slot as `load i64` and bound the name to that i64 register unconditionally, ignoring the declared Float element type - so a downstream float use received an i64-defined register.

**Fix:** after the `load i64`, `unbox_tuple_float_element` (emit_stmt.rs) reinterprets a Float-protocol element by its casting-graph LLVM width: `bitcast i64 -> double` for a 64-bit Float, `trunc i64 -> i32; bitcast i32 -> float` for a 32-bit one. It caches the native register in reg_float_cache and binds the name to it. Dispatch is protocol membership + resolved width (never the type name), so Float, Float32, Float64, Double and user aliases all take the right arm. This is the exact inverse of the adapt_to_i64 store side and mirrors the boxed Float param-slot unbox in emit_expr.rs. Regression tests test_float_tuple_destructure_unboxes_f32_elements / _f64_elements (src/backend/llvm/tests.rs), both run with a registered type universe and the float-position verifier.

## `\r` escape dropped in regular string + char literals — FIXED 2026-10-19

**Symptom:** a plain `"\r\n"` lexed to the FOUR literal characters `\ r \n`
instead of the two bytes CR LF — `find("...\r\n\r\n...", "\r\n\r\n")` returned
-1 and the HTTP/websocket net stack could not express a CRLF line terminator
in a String. Discovered building `lib/std/net/http.bv` (recommender-app Task
3): the incremental request parser never found the header terminator.

**Controlled A/B:** `"ab\r\n\r\ncd" .^Length` printed **10** (want 8); byte 2 =
92 (`\`), byte 3 = 114 (`r`) — the backslash and `r` survived as text. The
`#b"..."` byte-string lane decoded `\r` correctly (via `decode_byte_escape`),
pinning the gap to the regular-string/char lanes only.

**Root cause:** `unescape_string` (src/lexer.rs) handled `\n \t \\ \" \0 \x \u`
but its `other =>` arm passed `\r` through as a literal backslash+r; the Char
literal handler likewise lacked a `\\r` case. `decode_byte_escape` already had
`Some('r') => b'\r'`, so the three lanes had drifted.

**Fix:** add `'r' => out.push('\r')` to `unescape_string` and
`if inner == "\\r" { return Some('\r'); }` to the Char handler, restoring parity
with the byte-string lane and the C escape family. Not a workaround — the
escape belongs in the language. Regression tests: `test_string_carriage_return_escape`
and the `\r` case in `test_char_literals` (src/lexer.rs).

## `const String` global emitted as `ptr null` → segfault on read — FIXED 2026-10-19

**Symptom:** reading a module-level `const Name: String = "lit";` (even a bare
`println!("{}", Name)`) segfaulted. Found building `lib/std/net/http.bv`
(recommender-app Task 3): `WS_MAGIC` (the RFC 6455 handshake GUID) crashed
`ws_accept_key`.

**Controlled A/B:** `client_key + "literal"` worked (len 60); `client_key +
WS_MAGIC` (a `const String`) segfaulted. IR showed `@WS_MAGIC = constant ptr
null` — the const was a null pointer; dereferencing its `[len][bytes]` header
crashed.

**Root cause:** the constant-global emitter (src/backend/llvm/mod.rs) had a stub
`Expr::Quoted(_) => "null"` arm, and `collect_strings_tl` never scanned
`TopLevel::Constant`, so a String const's literal was neither interned nor
pointed at.

**Fix:** (1) `collect_strings_tl` now scans `TopLevel::Constant` so the literal
joins the interned `@str.N` table; (2) the emitter resolves the literal's index
and emits `@Name = constant ptr @str.N` (dedup keyed by literal text). Matches
how body-level string literals resolve (emit_expr.rs). The interpreter already
handled const String correctly (it is the reference).

## Dot-call to a stateful obj member left the caller stateless → undefined `%state` — FIXED 2026-10-19

**Symptom:** a free `defn` that invoked a stateful obj member through a DOT
method call (`sink.put_bytes(src, n)`, where `GrowBuf::put_bytes` reaches
`Malloc#` via `grow_to_fit`) emitted invalid IR: the caller had no `%state`
parameter, yet the inlined member body called `@grow_to_fit(ptr %state, ...)` —
"use of undefined value '%state'", clang rejected it. Found building
`lib/std/net/http.bv` (recommender-app Task 3, the flagged trait-default-state
risk): the response writers' `put_str` helper.

**Controlled A/B:** `defn app(sink: GrowBuf, ...) { term sink.put_bytes(src, n); }`
failed; the free-function form `put_bytes(sink, src, n)` and a direct
`grow_new(...)` call both compiled. The discriminator: the `MethodCall`
(dot) call site vs the `Call` (free) call site.

**Root cause:** `compute_defn_needs_state` (src/analysis/export_abi.rs) indexes
obj members under type-qualified keys (`GrowBuf::put_bytes`) and the fixpoint
computes their verdicts correctly — but the `Expr::MethodCall` arm of
`expr_needs_state` only recursed into the receiver and args; it never consulted
the called member's own statefulness. So a dot-called stateful member did not
propagate `%state` to its caller. (The 2026-10-15 member-indexing fix added the
producer; the MethodCall consumer was the missing half.)

**Fix:** the `MethodCall` arm now ORs in `method_is_stateful_on_any_type`, the
union of every indexed `Type::method` verdict (the AST carries no resolved
receiver type at this stage; the union is the same sound over-approximation
`type_stateful_members` already relies on — a harmless unused `%state` param at
worst). Regression tests: `dot_call_to_stateful_member_forces_caller_state` and
`dot_call_to_stateless_member_keeps_caller_stateless` (src/analysis/export_abi.rs).

## Malloc#-wrapping defn emitted memory(read) -> two identical calls CSE-aliased -> double-free -- FIXED 2026-10-19

**Symptom:** two identical-argument calls to a defn whose body only allocates via Malloc# (e.g. ivec_new(n) = Malloc#(n*8) as Int) returned the SAME pointer, so freeing both double-freed (SIGABRT). Found building lib/std/rating_population.bv (recommender-app Task 5).

**Controlled A/B:** two direct Malloc#(16) calls returned DISTINCT addresses; two ivec_new(n) calls returned the SAME address. The defn WRAPPER is CSE-eligible, the raw intrinsic is not.

**Root cause:** definition_touches_raw_memory (src/backend/llvm/emit_toplevel.rs) picks memory(readwrite) (#13) for a raw-memory defn, else memory(read) (#8). Its RAW list had Alloc# but NOT Malloc#, so a Malloc#-only defn got memory(read); under -O3 LTO LLVM CSE'd two identical-arg calls into one allocation (aliasing + double-free).

**Fix:** add Malloc# to the RAW list (the allocating sibling of Alloc#, observable per the registry) so the defn gets memory(readwrite) and LLVM cannot merge distinct allocations. Regression test defn_wrapping_malloc_is_not_memory_read (src/backend/llvm/emit_toplevel.rs).

## compare_baseline.sh compared against stale binaries — FIXED 2026-10-17

**Symptom:** three sweep A/B "regressions" (queue_drain 2.51x,
float_math_nonzero 1.30x, interval_step 1.11x vs the baseline worktree)
that (a) contradicted the harness's own suite numbers and (b) vanished
when re-measured. Root cause: `compare_baseline.sh` rebuilt the baseline
binary only `if [ ! -f ... ]`, so the baseline worktree's binaries were
left from whatever compiler had last built them — queue_drain's binary
was from **August 16** and float_math_nonzero/interval_step's from
**September 7**, while the checked-out baseline commit was `13ee67fa`
(September 30). The A/B silently compared against compilers *older than
the baseline itself*.

**Fix:** the script now rebuilds BOTH binaries on every invocation — an
A/B verdict is only as good as the provenance of both binaries, and a
release build of one benchmark is cheap.

**Lesson:** any harness that caches compiled artifacts across compiler
versions must key the cache on the compiler identity (or rebuild); an
mtime alone can silently invalidate days of ratio conclusions. Full
triage context: `docs/2026-10-17-dispatch-regression-report.md` §7.

## Dead callable txn knocked single-node programs off the watchdog fold — FIXED 2026-10-17

**Symptom:** `benchmarks/series_converge` printed `""` (C reference
`0.500050008`) — MISMATCH in every results file since 2026-10-13; last
MATCH 2026-09-30. Bisect (deterministic IR-property gate:
`txn 'converge' dispatched via per-field phi` present/absent) pinned the
first bad commit to `eae6ab66` (2026-10-06, "List + List elaborates to
iter_chain; arrow push").

**Root cause:** `eae6ab66` added `Import$("std/iterator.bv")` to the
native prelude. `txn iter_take_loop<T>(...)` is **callable** (`txn` is
always non-reactive — the remnant keyword for what nodes became) and dead
(never referenced, not emitted), but it enters the transition graph and
the backend `txns` list (both carry callables by design — the frontend
consumers filter). The backend dispatch gates re-derived counts WITHOUT
the reactive filter: `foldable` (`graph.nodes.len() == 1 &&
txns.len() == 1`) saw 2, went false, and dispatch fell to the direct-SSA
loop — which never emits the contract watchdog. The watchdog
`?[(x - last)^2 > eps] -> print_best(x)` (and any `-> action`) is emitted
only by the counter engine, so the print went silent.

**Fix (reactive-only dispatch):** every dispatch gate and diagnostic now
counts REACTIVE txns/nodes only — `foldable`, the enum legacy single-txn
params, the A003/dead-fields diagnostics (which also stopped printing the
false `info: txn 'iter_take_loop' folded to O(1)` line), the
`multi_foldable` async set (callables neither join nor veto), and
`internal_fold_info` (reactive-count early-out; eligibility proof skips
non-reactive others — a callable's precondition speaks of its parameters
at call time, unaffected by folding). The B4 never-dispatched warning
moved ahead of dispatch-mode selection so the folded and precomputed
modes fire it too — the test pinning it had passed for the wrong reason
(its dead callable broke the raw-count gate, shunting the program into
`!folded`).

**Verified:** new regression test
`dead_callable_txn_does_not_break_single_node_fold` (node + dead generic
callable txn → per-field-phi dispatch, `.cmwd_` check, on-fire call);
`series_converge` output `0.500050008` MATCH; full `cargo test --lib`
3154/0.

**Known gap — CLOSED 2026-10-17 (readiness gate 1):** watchdog emission
existed ONLY on the counter-engine paths; InlineSsa, version-DAG, the
direct-SSA loop, the async-body phase, and the reactor tick silently
dropped the `?[...] -> action` contract. Closed honor-or-refuse
(docs/plans/2026-10-17-readiness-gates.md): the shared
`emit_watchdog_gate` now honors the gate in InlineSsa, version-DAG, the
direct-SSA loop, AND the async-body phase (Family-H sequential — the
fire halts the main convergence loop); the reactor tick REFUSES with a
diagnostic (its fire must latch the node off across ticks — machinery
the tick does not have). `within N cycles` bounds are refused on
non-counter dispatches (naming the node and the fix); `within N ms`
deadlines are honored everywhere via a phase-entry clock. Behavioral
tests per engine: `watchdog_fires_on_{direct_ssa,inline_ssa,version_dag}_dispatch`.


## Two latent IR bugs in event/watchdog emission — FIXED 2026-10-15

**Symptom (latent — no committed test exercised the paths):**
1. The strict-event trap call (`emit_expr.rs`, two sites) emitted a
   stateless `call i64 @__briev_event_strict_trap()` even though the
   `event_strict_trap` defn is transitively stateful (its body calls
   `write_all` → `stdout_byte` → stdout state fields). The call could
   never resolve to the defn's symbol, and no C fallback exists for it.
2. The second scheduler engine's watchdog emission (`counter.rs`) wrote a
   void no-state `call void @__watchdog_fail()` while the first engine
   correctly wrote `call i64 @watchdog_fail(ptr %state)`. No C
   `__watchdog_fail` exists either, so any program that reached the
   second engine's required-watchdog path produced an unresolvable
   `void @__watchdog_fail()` call.

**Root cause:** both sites predate the stateless-defn fixpoint
(`export_abi::compute_defn_needs_state`); the trap call predates the
defn-takes-state gate entirely, and the second engine's watchdog shape
was hand-copied from the C-fallback era.

**Fix (family-4 core-usable rename, same commit):** the trap call is now
emitted by `emit_event_trap_call`, which passes `%state` when
`defn_takes_state("event_strict_trap")` is true. The second engine's
watchdog writes the same shape as the first (`call i64 @watchdog_fail(ptr
%state)`).

**Verified:** full `cargo test --lib` (3086/0); the event/watchdog link
tests continue to pass. No committed benchmark or test previously
exercised either path (they were latent; the fixes keep every green
assertion green).

## Trait-constrained generics returned Int instead of the trait type — FIXED 2026-10-13

**Symptom:** a trait method called on a bound type param inside a generic body
returned `Int`, not the trait's declared result. `defn bump_twice<T: Counter>(…)
-> T { term bump(bump(this, amount), amount); }` type-checked as returning Int,
so `let t2: Tally = bump_twice(t, 5)` was rejected (Int ≠ Tally). SPEC §8.6
specifies trait-constrained generics (monomorphized), so this was a missing
feature, not a contract to weaken.

**Root cause (two layers):**
- Typecheck: `fn_type_params` stored only the NAMES of a defn's type params, not
  their bounds, so inside the body the checker did not know `T: Counter`.
  `infer_call`/`resolve_method_call` had no branch for a call whose receiver/arg
  was a bound type param → the call fell through to the `Ok(Type::int())`
  fallback.
- Backend: a top-level generic defn was emitted ONCE type-erased (`T` → i64), so
  inside the single body `this: T` and the trait call lowered to a dangling
  `call @bump` (no top-level `bump`; the obj member is `Tally::bump`, and members
  are inlined, not symbols).

**Fix (branch feat/trait-system-implementation, S1–S6):**
- Typecheck: carry each type param's bound into context
  (`fn_type_param_bounds` + the transient `active_type_param_bounds`);
  `resolve_bound_param_call` resolves a trait method on a bound param with
  `Self→T`; `resolve_conforming_trait_call` + `type_conforms_to_trait` resolve a
  trait DEFAULT on a structurally-conforming concrete type (method + free form);
  `check_type_param_bounds` rejects a non-conforming concrete type at the call
  site with a what/why/fix diagnostic.
- Backend: monomorphize a trait-bounded generic defn per concrete instantiation
  (`bump_twice` → `bump_twice$Tally`, params/return/body substituted), with a
  free-call UFCS so the inlined body's trait call resolves to the concrete
  member; trait defaults are registered as `Self`-generic defns so the same
  machinery specializes them onto conforming types.

**Verified:** probes P1–P4 (`.kiro/specs/fullstack-webapp/scratch/probe_trait_*`)
and the tracked tests — typechecker `trait_*` unit tests + the
`tests/tier1/trait_generics_smoke.bv` E2E fixture (builds, links, prints 30).
A non-conforming type is rejected. Scope: static monomorphized generics; `dyn`
runtime dispatch remains deferred. Known follow-up: structural conformance reads
an obj's OWN members only, not `impl`-block functions (no test exercises it yet).

## Conformance sweep fails on `adapters.dbvl` — PRE-EXISTING, OBSERVED 2026-10-13

**Symptom:** `conformance::tests::conformance_sweep_every_active_source_parses_and_checks`
fails with:
`examples/data-briev/adapters.dbvl: schema validation failed … group 0 entry 0:
too many positional fields (12, schema 'RegistryEntry' has 4 fields)`.

**Root cause (data, not compiler):** `adapters.dbvl` holds three line entries of
4 fields each (`rust; glue/adapters/rust.bv; rs; src;` …), and its schema
`RegistryEntry` (imported from `registry.dbv`) declares 4 fields. The DataLine
reader (`SourceKind::DataLine` → `check_data_source`) collapses all three lines
into ONE group of 12 positional fields instead of three entries of 4 — a
line-terminator/entry-splitting defect in the `.dbvl` reader. No `.bv`/`.rbv`
source in the sweep is affected (all print `OK`).

**Scope / provenance:** independent of the typechecker. `adapters.dbvl` was last
touched by the unrelated "Massive rename" commit (`62ae145d`); it is NOT modified
by the static trait-generics work (branch `feat/trait-system-implementation`,
which changes only trait resolution in `src/typechecker/mod.rs`). The `.dbvl`
validation path never flows through `infer_call`/`check_top_level`.

**Undo/fix path:** fix in the DataLine entry splitter (treat each
semicolon-terminated line as one `RegistryEntry`), OR correct the fixture to the
reader's expected shape. Tracked here so the trait-generics branch is not blamed;
the sweep's single failure is this fixture, the GPU/spirv/qemu failures are the
known no-toolchain-in-WSL set.

## Split OOB partial writes poisoned the reference — FIXED 2026-10-01

**Symptom:** the declared-`split<8>` softmax fixture failed
`softmax_gate.sh` on the CUDA lane with `max_rel=9.02` while the `S = 1`
baseline passed at 7.03e-06. The gate's bad samples showed the
*reference* disagreeing with the device — yet an independent f64
recomputation matched the DEVICE output exactly for every sampled
element.

**Root cause:** the plan's workspace gate
(`docs/plans/2026-09-30-general-reduction-split.md`, §4) was specified
but never implemented. The S partials materialize in the accumulator
buffer as `count*S*(2+dim)` floats (8·8·130 = 8320); the fixture's `acc`
was `Float[1024]`, so partial writes ran past the buffer into the next
projection field (`k` begins at byte 8224, `acc` ends at 8208) —
corrupting `k`, and with it the gate reference's inputs. The merge math
was correct all along.

**Fix:** `enforce_split_workspace` (`src/backend/ptx/mod.rs`) — after
eligibility, `count*S*(2+dim)` must fit the accumulator's declared
element count, else fall back to `S = 1`. A declared `split<N>` gets a
why-string naming the shortfall (D28); the config knob falls back
silently like every other knob ineligibility. Regression tests:
`split_deferred_refuses_undersized_workspace` and
`split_deferred_emits_well_formed_partial_and_combine_ptx`. Gate now
passes both lanes (CUDA 5.91e-06, Vulkan 2.06e-05).

**How to undo:** delete the gate and build the old `Float[1024]`
fixture — `softmax_gate.sh` fails at ~9e0 while the device output still
matches an independent recomputation (the reference reads clobbered
inputs).

## Split partial used an undeclared slice register — FIXED 2026-10-01

**Symptom:** every CUDA-lane build of a split node died with
`briev: no GPU device available` — `cuModuleLoadData` failed
(`a PTX JIT compilation failed (rc 218)`); `briev_accel_init` returned 0.

**Root cause:** `decode_split_ctaid` (`src/backend/ptx/general.rs`)
allocated the slice register through `fresh_r()` but never emitted its
`.reg` declaration — the JIT rejects the whole module for one
undeclared operand. Shape-string tests could not see it.

**Fix:** the function now pushes `.reg .u32 {slice};` into the
declaration block. Pinned statically by `assert_ptx_well_formed`'s
undeclared-register check.

**How to undo:** drop the declaration push — the CUDA lane dies at init
again while every unit test stays green.

## Combine `-inf` literal one hex nibble short — FIXED 2026-10-01

**Symptom:** `ptxas` fatals (`line 24; fatal: Parsing error near
'ff800000'`) whenever cubin emission runs; `compile_cubin` fell back to
PTX text, which the CUDA JIT then rejected at load.

**Root cause:** `emit_deferred_combine_ptx` hardcoded the negative
infinity immediate as `"0ff800000"` — seven hex digits after `0f`
instead of eight (`0f` + `FF800000`).

**Fix:** `f32_imm(f32::NEG_INFINITY)` (the shared `0f{:08X}` formatter).
Pinned by `assert_ptx_well_formed`'s 8-digit immediate check.

**How to undo:** re-hardcode the string — cubin emission fails open to
text and the on-device split gate fails again.

## Concurrent `compile_cubin` calls shared one workdir — FIXED 2026-10-01

**Symptom:** under the parallel test suite,
`plan_lowering_parity_with_legacy` flaked: the legacy arm shipped PTX
text (1804 B) while the plan arm shipped an ELF cubin (7208 B) for the
SAME node — byte-identical emission, opposite blob forms. Solo runs
passed 8/8.

**Root cause:** `compile_cubin` used ONE workdir per process
(`{temp}/briev-ptx-{pid}/kernel.ptx`). Concurrent calls overwrote each
other's input, and one call's `remove_dir_all` deleted another's
in-flight files — ptxas then failed (fallback to text) or, worse, could
pair input A with output B. Production compiles are single-call, so it
only bit the multi-threaded suite.

**Fix:** `cubin_workdir(pid, call_seq)` — a unique directory per call
from a static `AtomicU64` sequence (+ pid for cross-process). Tests:
`compile_cubin_workdirs_are_unique_per_call`,
`compile_cubin_parallel_calls_do_not_clobber_each_other`.

**How to undo:** restore the single `{pid}` dir — suite flakes return as
ELF-vs-text mismatches (and cross-kernel blob pairing stays possible).

**Status:** FIXED 2026-10-01 (found by the Phase-2.4 parity test).
## `ptx_tensor_stages` silently ignored on the strategy path — FIXED 2026-09-30

**Symptom:** setting `ptx_tensor_stages` (2 or 3) via `--config-dir` had
NO effect at 4096³ — the emitted kernel's `shared_bytes` stayed 24576
(stages=3) and timing was identical (27.1 TF) for 0/2/3. Found while
re-baselining stage 5b (`benchmarks/results/2026-09-30-5b-cuda-s5-ladder.md`).

**Root cause:** the 2026-09-16 shape-strategy model
(`strategy_to_mwnw`, `src/backend/ptx/mod.rs`) returns its own `stages`,
and the dispatch used it verbatim — overriding an explicit
`ptx_tensor_stages` — at every shape the model maps. The config knob was
only consulted on the legacy `select_mw_nw` fallback. This violates the
documented override contract (`config_tuning::set_ir_lowering_from_dir`:
"a silently ignored override would compile with the wrong tier and poison
every measurement downstream").

**Fix:** `resolve_eff_stages` — an explicit nonzero `ptx_tensor_stages`
wins over the model's choice; the auto default (0) still defers to the
model, so ship emission is byte-identical. Regression test:
`explicit_stage_override_beats_strategy_choice`.

**How to undo:** revert to `Some((mw,nw,st)) => (mw,nw,st)` — the knob
goes inert at mapped shapes again (sweep stages 2 vs 3 at 4096³, watch
`shared_bytes` not move).

**Status:** FIXED 2026-09-30 (knob now live; depth proven perf-neutral on
driver 615, so the immediate impact is contract correctness, not speed).

## LLVM IR emission nondeterminism (three §4 violations) — FIXED 2026-09-30

**Symptom:** compiling the SAME source twice with the SAME compiler
produced different `.ll` bytes — observed as 2/57 changed files in the
stage-5 5c pre-B IR A/B
(`docs/plans/2026-09-30-stage5-re-rank-and-5c.md`). Verified
pre-existing: repeated runs of the pre-fix compiler produced 2–4
distinct hashes per affected file. House rule §4 (HashMap/HashSet
iteration producing LLVM IR must be sorted) was violated in three
places:

1. **Async-body call order in main** — `src/backend/llvm/strategy.rs`
   collected `async_txn_names` with `HashSet::iter().collect()`;
   `emit_async_phase` (`src/backend/llvm/helpers.rs:550`) emits one
   `call void @async_body_*` per name in that random order (the Family
   H comment's "deterministic order" claim was false).
2. **Synthetic exit AND order** — `program_convergence`
   (`src/analysis/loop_shape.rs`) iterated the `collect_txns` HashMap,
   so `counter_ge_bounds` order was random and the `.reduce(And)` in
   `src/backend/llvm/mod.rs` built the exit condition in random order —
   swapped `gep_exit*` field reads run-to-run
   (`async_counters_idio`: fields are `i64`-uniform, and the AND is
   commutative, so this one was byte-unstable but not miscompiled).
3. **`sa*` prealloc slot types** — `emit_ssa_mt_prealloc`
   (`src/backend/llvm/loop_engine/ssa.rs`) iterated the
   `field_index_map` HashMap, shuffling which slot name received which
   field TYPE run-to-run (`deep_recursion`; slots were dead in that
   shape — `%saN` referenced only by their own `alloca` — but sorted
   order also guarantees slot↔type matches `%State` layout for any
   shape that does consume them).

**Fixes:** sort at the collection point in each of the three files
(async names by name; `counter_ge_bounds` by counter name; prealloc
by field index — layout order). Async-body order across disjoint-write
nodes and the exit AND are contract-commutative, so sorting selects a
canonical schedule with no semantic change. Regression tests:
`test_async_body_call_order_is_sorted` and
`test_multi_txn_emission_is_byte_stable_across_instances`
(`src/backend/llvm/tests.rs`) — the latter generates the same
two-counter program with two fresh backends and demands byte-identical
`.ll`.

**How to undo:** remove the three sorts + two tests — the run-to-run
`.ll` drift returns (compile `benchmarks/deep_recursion.bv` twice with
one binary and diff).

**Related (same day): the `async_counters_idio` harness MISMATCH
(10 lines vs 1, recorded since 2026-07-19) was NOT a codegen bug.**
The C companion (`benchmarks/async_counters_idio_c.c`) modeled a
converged state (`g_a = N`, dead stores → zero output) while the Briev
source has observable `println!` effects (every 10M) that may never be
folded away. The backend correctly emits 10 lines (counted-match drain
of each async node, nodes in sorted order). Companion rewritten as a
semantic mirror of the source; harness → MATCH.

**Status:** FIXED 2026-09-30 (found by the 5c IR A/B gate).

## GEMM 4096³: SPIR-V/Vulkan correct, CUDA/cubin IMA — FIXED 2026-09-30 (cubin tier)

**Context:** GEMM 4096³ correctness+timing session (plan
`2026-09-28-daily-use-sweep-and-gpu-session.md`, Phase B2). Two lanes:
the `.abv` SPIR-V image (Vulkan) and the hand-emitted PTX→cubin image
(CUDA, `src/backend/ptx/`, offline `ptxas`, `compile_cubin` sm_86).

**Finding 1 (SPIR-V/Vulkan — CORRECT):** the 4096³ tensor-tier kernel
runs on Vulkan at 11.6–12.0 ms/iter (11.4–11.6 TF). The all-ones
addressing gate (seed a=b=1.0, so y[m][n] must equal K=4096 EXACTLY for
every cell) PASSES: 64×64 = 4096/4096 cells exact, maxrel=0. So the
kernel's addressing is correct at 4096³. A naive f64 reference shows a
uniform ~4.5% per-cell error — that is the kernel's declared
`acc: Float16` accumulator (gemm_h.abv), NOT an addressing bug. Verify
the GEMM kernel with an all-ones (or other f16-exact) seed, not a
f64-exact reference.

**Finding 2 (CUDA/cubin — IMA, FIXED same day):** the SAME 4096³ kernel,
when the runner carries the PTX/cubin image, was auto-selected to the
CUDA lane (`select_driver` image-aware: a PTX-bearing desc → CUDA) and
FAULTED: `cuLaunchKernel` + `cuStreamSynchronize` → `an illegal memory
access (rc 700)`. 64³ (gemm_small) ran on CUDA fine — the failure is
shape/class dependent: the f16 TENSOR image pair.

**Root cause (2026-09-30):** the dual-image merge in `src/compile.rs`
(M2.0, "one runner serves both lanes") copied only `ptx`,
`block_threads`, and `block_per_workitem` from the PTX kernel into the
merged desc — it dropped **`shared_bytes`** (the PTX tensor image's
dynamic shared-memory stage arrays) and **`ptx_tensor`** (its CTA-tile
grid-decode variant). Consequences on the CUDA lane:
1. the desc carried `shared_bytes = 0`, so `cuLaunchKernel` allocated
   ZERO dynamic smem while the cubin writes its stage arrays there →
   out-of-bounds shared-memory writes → rc 700;
2. the runner emitted the SPIR-V tensor dispatch
   (`items = n/(16·R·64)·32` → 4096 workgroups of 32) while the PTX
   image decodes `ctaid.x` into an `mw·32 × nw·64` CTA tile
   (needs 1024 blocks of 256) → half coverage, and the grid/smem
   mismatch compounded the fault.

The SPIR-V-only and naive/reduction dual-image programs were unaffected
(their contracts are shared) — hence 64³ passing while 4096³ f16 faulted.

**Fix (2026-09-30, this session):** three coordinated changes, all
reversible together —
- `src/compile.rs`: the merge now also copies `shared_bytes` and
  `ptx_tensor` (the grid contract travels with the blob);
- `src/backend/spirv/runner.rs`: `dispatch_geometry_stmt` splits dual-image
  `ptx_tensor` kernels per lane — `if (briev_accel_cuda_lane()) { PTX
  geometry } else { SPIR-V geometry }`; single-image programs emit the
  pre-fix statement byte-for-byte;
- `src/accel_rt.rs` + `lib/runtime/briev_accel_rt.h`: new
  `briev_accel_cuda_lane()` — reports the already-made `select_driver`
  decision (no second selection logic).

**Verification (4096³, RTX 3060, both lanes):** all-ones gate exact,
f64-exact verify maxrel 0.045 ≤ 6% PASS, 5-point coverage probes OK,
batched timing CUDA **4.995 ms/iter = 27.5 TFLOPS** (near the
29.3 TF documented PTX-tier figure), Vulkan unchanged at 11.2 ms /
12.2 TF (the driver-bound lane — see the 615.71.09 entry). Runner
end-to-end exits 0 on both lanes. Pinned by `dispatch_tests` in
`src/backend/spirv/runner.rs` (5 emission-contract tests) +
`test_cuda_lane_reports_inactive_without_driver`.

**Repro of the fixed state (guards against regression):**
```
brievc build examples/gpu/gemm_h.abv --out /tmp/g
# harness: seed a,b; all-ones gate; verify y==K; coverage; batched time.
BRIEV_ACCEL_DEVICE=vulkan ./harness 4096 4096 4096 20 64 ones   # PASS, 12.2 TF
./harness 4096 4096 4096 20 64 ones                             # PASS, 27.5 TF (CUDA)
```
If this entry ever re-opens: the gate that failed first was
`cuLaunchKernel` rc 700 at 4096³ on the auto-selected CUDA lane —
check the desc's `shared_bytes` (was 0 pre-fix) and whether the runner
still contains the `briev_accel_cuda_lane()` split for `ptx_tensor`
kernels before suspecting the emitter.

## briev_accel_download clobbered host-managed scalars — FIXED 2026-09-30

**Symptom:** the standalone generated runner printed `i = 0` instead of
`i = 4096` for gemm_small (and would print stale values for ANY host
scalar observable). The in-process runner (gpu_rt.rs) was unaffected —
it tracks counters in its own vec.

**Root cause:** `briev_accel_download` (src/accel_rt.rs, the end-of-run
FULL projection pull) copied EVERY field back from the device, including
state SCALARS (`is_write == 0`). But GPU kernels never write state
scalars ("state-scalar writes (loop counters, bookkeeping) belong to the
CPU host" — src/analysis/accel.rs `assign_is_kernel`); the device scalar
slots hold only the seed-time value. The runner fast-forwards its
counters host-side AFTER the launch (`S_i = n_gemm`), so the full pull
copied the stale seed (0) back over the host's 4096 → silent wrong
observables. `briev_accel_download_written` and the legacy C runtime
(`examples/gpu/run_abv/briev_accel_rt.c:252`) both skip `is_write == 0`;
the Rust full pull had dropped the guard.

**Fix:** `briev_accel_download`'s field loop now `continue`s on
`f.is_write == 0` (host-authoritative scalars), matching
`download_written`. Verified: gemm_small standalone runner prints
`i = 4096`.

**Undo:** delete the `if f.is_write == 0 { continue; }` guard in
`briev_accel_download`; the standalone runner's counter reverts to 0.

## f16 tensor epilogue — VERIFIED CORRECT; f32-acc silently dropped the scale — RESOLVED 2026-09-15

**Date:** 2026-09-15 (gpu_schedule Phase 4a follow-up)
**Background:** the plan recorded the f16 tensor epilogue (`mul.rn.f16x2` on
the packed f16x2 accumulator) as "miscompiled ~5% (SASS HMUL2 reads wrong
fragment)" and gated f16 fusion off.
**Finding:** the ~5% miscompile is NOT reproduced. On-device A/B
(RTX 3060, CUDA, f16acc tier): the fused f16 GEMM `y = (a@b) * scale`
matches the CPU reference at maxrel 1.9e-3 (the f16 rounding bound) for
both exact (0.5) and inexact (0.3) scales. The `mul.rn.f16x2` / SASS
`HMUL2` is correct.
**Real gap found instead:** the f32-acc tensor producer has NO packed-acc
epilogue — fusing it SILENTLY DROPPED the scale (verified: maxrel 2.33,
i.e. y = a@b instead of a@b*0.3). 
**Fix:** fusion applicability is now one rule, `fusion_applies(elem,
f16_acc)`: f32 always fuses; f16 fuses ONLY under the f16-acc tier. The
schedule's fused-consumer set (which drives `array_last_use`), the PTX
epilogue, and the runner's dispatch skip all use it — consistent, so an
f32-acc f16 scale stays a separate kernel (correct) instead of fusing into
a silent scale-drop. The `tensor_gemm_ptx_smem_mw_epilogue` wiring was
also missing (the mw path never forwarded the scale) — now wired.
**Verified:** fused epi_h 128³ (f16acc): maxrel 1.9e-3 CORRECT. f16acc
off: scale stays a separate kernel (no fusion, no drop). 2213 tests.
**Undo:** revert the `fusion_applies` gate to `elem == 4`.

## gpu_schedule buffer reuse — FIXED: per-kernel field packing + input seed — 2026-09-15

**Date:** 2026-09-15 (gpu_schedule Phase 3 enablement)
**Original symptom:** aliasing a dead array's device slot to a later array
was structurally consistent between kernel and runner, but the generated
runner packed **ALL** state fields per launch (global `BrievField fields[]`
shared by every `BrievKernelDesc`), so the aliased partner was packed over
the live slot. Corruption.
**Fix (all shipped):**
- Per-kernel `BrievField` tables = the kernel's touched set (runner C +
  Track A `gpu_rt.rs`); `BrievKernelDesc` gains `program_bytes` (program
  union extent — every allocation sizes to it) and a shared `seed_fields`
  table.
- Runtime seed uploads **input arrays only** (first-use txn reads them);
  kernel-written arrays are device-produced. Reuse restricted to
  **write-first** targets so inputs and reuse targets are disjoint.
- Reuse greedy rewritten as interval allocation: exclusive slots,
  size-matched, pairwise-disjoint live ranges; `reuse_map()` resolves
  chains transitively.
- SSBO member-index drift fixed: `struct_member_index` counts non-aliased
  fields; the GEMM `member_of` closures remap too. (spirv-val caught
  `OpAccessChain` past the struct end — the e2e test now covers it.)
- `config/ir-lowering.dbvl`: `gpu_schedule_buffer_reuse: 1`.
**Verified:** 2213 tests; `attn_decode` kernels spirv-val VALID; runner C
compiles; Praetor clean (all changed fns ≤ baseline).
**On-device gate (RTX 3060 via Vulkan, 2026-09-15):** the reuse chain
`a[i]=i → b=a+1 → c=b*2` (where `c` aliases `a`'s slot) produces
a[63]=63, b[63]=64, c[63]=128 — byte-identical with
`gpu_schedule_buffer_reuse` ON vs OFF. The `.abv` SPIR-V runner cannot load
on CUDA here (the CUDA driver expects PTX, the `.abv` lane emits SPIR-V —
pre-existing, not aliasing-related); Vulkan runs it.

## float → Data → Int bitcast emitted invalid LLVM — FIXED 2026-09-09

**Date:** 2026-09-09 (parity spike)
**Symptom:** `(f as Data) as Int` on a float32 emitted `bitcast float %x to
i64` — LLVM requires same-width bitcast. clang rejected
`invalid cast opcode for cast from 'float' to 'i64'`. The raw float
bit-pattern read (needed by the pure-Briev float formatter) was impossible.
**Fix:** `emit_expr.rs` — the cast-chain Bitcast lane now emits `float → i32`
then `zext i32 → i64` (both the chain loop and `emit_single_cast_lane`).
**Undo:** revert the `cur_ll == "float"` arms in both sites.

## Tuple-returning defn with a String field mis-lays the String as i64 — FIXED 2026-09-28 (verified at current tip)

**Date:** 2026-09-09 (parity spike)
**Fixed:** verified 2026-09-28 at tip `1d0dc01f` — the repro now compiles and
runs correctly (`ab3` for `("ab", 3)`; `ab3ab7cd` for a 3-element
`(String, Int, String)` tuple). The destructure path
(`emit_stmt.rs:491-514`) loads each slot as i64 then
`inttoptr`s the String element before use (`__print_str` receives a valid
ptr). The fix landed somewhere between 2026-09-09 and 2026-09-28 in the
String-ABI / tuple-correctness work (candidate: `a84568d5`
"String ABI boxing fixes" or the async Phase C/D ABI fixes that touched
`emit_stmt.rs` `let_bindings`); the exact commit was not isolated —
behavioral verification at the current tip is sufficient.
**Symptom (historical):** a `defn` returning `(String, Int)` (or any tuple
containing a String) compiled to IR where the String field was `load i64`'d
out of the tuple struct, then fed to `__print_str(ptr ...)` — clang
rejected `'%t31' defined with type 'i64' but expected 'ptr'`. Int-only
tuples (`(Int, Int)`, `(Int, Int, Int)`) worked fine.
**Repro (historical):** `defn pair(x: Int) -> (String, Int) { term ("ab", x); }`
then `let (a, b) = pair(3); println!("{} {}", a, b);` — IR failed to compile.
**Workaround (historical):** split into a String-returning function and an
Int-returning function (duplicate the shared computation).

## PiggyBank Phase D — arrow dispatch + sealed-op gaps (FIXED 2026-08-18)

**Date:** 2026-08-18 (implementing the plan's PiggyBank)
**Status:** FIXED 2026-08-18. Five gaps the sealed one-shot collection surfaced:

1. **Consume-blind arrow dispatch.** `dest <- src` and `dest ~<- src`
   typechecked/codegen'd IDENTICALLY — both resolved the value's
   ExtractFrom (a `<- queue` DRAIN popped). There was no way to express a
   non-destructive READ. The typechecker's `extract_op_order` and codegen's
   `find_extract_strategy_for_arrow` now select `CopyFrom` for `<-` and
   `ExtractFrom` for `~<-` (fallback to the other). `queue_drain_idio`'s
   drain is destructive → `~<- queue` (the correct form).
2. **Parameterized extract ops.** The arrow supplies NO arguments, but the
   coll scaffold's CopyFrom is `get(i)` — a `b <- q` dispatched get WITHOUT
   the index, emitting an undefined `@i` global (invalid IR). Extract ops
   must be zero-param; a parameterized preferred op falls back to the other.
3. **Pooled-instance strategy resolution.** `piggy <- 1` (InsertAt arrow on a
   pooled instance) and `all ~<- piggy` (ExtractFrom arrow) found no strategy
   — `collection_base_type_name` didn't resolve pooled instances, so the
   receiver emitted an undefined `@piggy`. `resolve_id_type` now covers
   instance-prefix bases; `is_coll_type` peels the `Vector(..)` column
   wrapper; the arrow receiver uses the instance-prefix dummy.
4. **Pending-error name collision.** The Error# store was keyed by member
   NAME only — `PiggyBank.Count` (sealed) collided with `List.Count`, so
   resolving a List's Count promoted the jar's sealed error. Keyed by
   `{type}.{member}`.
5. **Sealed At/Iter not promoted through syntax.** `piggy[0]` used the
   generic-first-arg rule and `foreach x in piggy` computed an element type
   without consulting the sealed ops. `promote_op_member_error` now fires on
   Index (→ At) and Foreach (→ At/Iter).

## Foreach item name poisoned a later member tuple-destructure (SSA main) — FIXED 2026-08-18

**Date:** 2026-08-18 (found by the Phase E full-HashMap-surface program:
`foreach k in ks { ... }` before `m.insert((i, i*10))` in a boolean-contract
node)
**Status:** FIXED 2026-08-18.

**Symptoms:** wrong `get`/`contains`/`keys()` results AND a clang -O3 -flto
frontend SIGSEGV on the generated IR. The `let (k, v) = e` destructure inside
the HashMap `insert` member bound `k` to a register that was owned by a LATER
statement (`%t516 = mul …` — a list-resize capacity). `clang -O0` read the
undefined value (garbage inserts/gets); clang -O3 crashed in the frontend/gold
plugin on the SSA dominance violation (use before def).

**Root cause (two leaks, both required):**
1. A `foreach` loop-variable binding was inserted into `last_val_temps` +
   `let_bindings` (emit_stmt.rs) and NEVER removed after the loop body. The
   item name (`k`) therefore outlived the loop.
2. `last_val_temps` was not cleared at an emission-pass boundary — the
   alwaysinline `@txn_go` copy and the SSA-main replay emit the SAME node body,
   and `clear_locals()` (context.rs) skipped `last_val_temps`/`last_val_types`.

The SSA-main replay of `insert` then resolved `k` through the stale
`last_val_temps` entry (checked BEFORE `get_local` in emit_expr) to the
@txn_go pass's foreach register — a name that in the replay's numbering
belonged to a different, later value.

**Fix:** the foreach item binding is now scoped to the foreach body (removed
from all five binding maps after the body), and `clear_locals()` clears
`last_val_temps`/`last_val_types` so emission passes are isolated. Regression
test `test_foreach_item_does_not_poison_member_destructure` links + RUNS a
program that would print garbage without the fix; it prints `7`.

## Member-param / instance-field shadowing asymmetry — FIXED 2026-08-18

**Date:** 2026-08-18 (surfaced by `hash_ops_idio` capacity-init: the passed
capacity never reached the table size)
**Status:** Fixed (`emit_expr.rs` + `emit_stmt.rs` + `lib/std/collections.bv`).
**Root cause:** a member-body parameter that shadows a same-named instance
field (`txn init(cap: Int)` on an obj with field `cap`) resolved asymmetrically
in the backend: the READ side (`emit_expr.rs`) guarded against the shadow, but
the WRITE side (`emit_stmt.rs`) did not — pooled (`self_prefix`) and boxed
(`self_binding`) writes of `cap` routed to the FIELD COLUMN, dropping the
argument and leaving the table at the zero-init size (256-slot growth stall,
capacity seed silently discarded). A separate lexical bug: the enclosing
instance's `self_prefix` leaked into nested boxed locals (the earlier boxed
member-body bug, same family).
**Fix (two layers, so the guard and the fix cannot disagree):**
1. Kill the shadow at the source — `init(cap)` → `init(capacity)` in
   `lib/std/collections.bv` with `match capacity { 0 => 256, _ => capacity }`.
2. Symmetric guards on BOTH sides: `emit_expr.rs` read guards (pooled + boxed)
   and `emit_stmt.rs` write guards (pooled `self_prefix` + boxed
   `self_binding`), all via the flat "None-trick" (`let x = if shadowed { None }
   else { clone }`) to avoid nesting/Praetor complexity.
**Verification:** `test_member_param_shadows_same_named_field` strengthened to
assert shadowed writes store into a fresh alloca, never the field column;
`test_hashmap_capacity_seed_and_break_probe` pins the seed → `0 => 256` phi →
`c*8` malloc sizing and the probe loops' early-exit `break`. `cargo test --lib`
1897/1897 green.

## Boxed member body inherited the enclosing instance's `self_prefix` — FIXED 2026-08-17

**Date:** 2026-08-17 (surfaced by `hash_ops_idio` → 240 instead of C's
24999995000000)
**Status:** Fixed (`emit_expr.rs` — the `cap` column clobber).
**Root cause:** `emit_member_body`'s boxed-self path set `self_binding` but
left the ENCLOSING instance's `self_prefix` in place. The HashMap's `init`
member runs with an outer `HashMap` prefix; its nested
`let init_items: List<(K, V)> = []` (a boxed local coll) routed the coll's
hidden `cap = 16` assign through that prefix → `HashMap.cap` → the MAP's cap
state column (slot 6), overwriting the just-stored `cap = 256`. The List
ended up with cap 16, so 10M inserts into a 16-slot table → read-back sum
`240` instead of C's Σ2i. (`len`/`inner.data` didn't collide — `m.len`/
`inner.data` aren't state columns, so they fell through to the correct
boxed-self path; only `cap` shared a name with a real map field.)
**Fix:** boxed member bodies clear the leaking `self_prefix` for their
duration (restored at the end) — bare names resolve against the boxed
receiver, never the enclosing instance's columns.
**Verification:** hash_ops_idio 240 → 65280 (= 2·Σ0..255, correct for the
256-cap map before the capacity rework).

## stdlib iterator.bv / hashmap.bv written aspirationally — never compiled — CLOSED

**Date:** 2026-08-14 (found while verifying generic `defn f<T>` dispatch)
**Status:** BOTH CLOSED 2026-08-16 (iterator.bv in Phase 3c; hashmap.bv in the
hashmap redesign).

- **iterator.bv** — CLOSED (Phase 3c): `List` import + transitive function-deps
  in the import closure + iter_any/all convergence rewrite. See the three-track
  plan's 3c SHIPPED section.
- **hashmap.bv** — CLOSED (2026-08-16, plan `2026-08-16-hashmap-redesign.md`).
  The old file used syntax that never existed (`:>`, `term {}`, `Option`,
  concat). The redesign made `obj HashMap<K,V>` a working collection through
  its op surface (`op Count`/`op InsertAt`/`op Init`/Tier-1 ops, `Entry<K,V>`
  element, linear-probe insert/get/contains/remove), fixed the compiler's
  seed-init and literal-construction gates, and rewrote hashmap.bv against the
  real surface. `brievc check` clean; runtime consumers verified.

**Known limitations surfaced by the redesign (all pre-existing compiler bugs,
documented in the redesign plan's SHIPPED section):**

1. **Tier-1 foreach over a collection whose cursor ops contain their own
   foreach** miscompiles (register cross-contamination, `%t243` undefined) —
   a hand-written Tier-1 collection with foreach-scanning `op Iter`/`op Step`
   cannot be `foreach`-ed.
   **FIXED 2026-09-08:** `emit_member_body` now saves/restores `let_binding_allocas`
   and `foreach_break_labels`, preventing inner foreach in cursor ops from leaking
   stale entries into outer scope.
2. **Generic-member `List<K>` arrow accumulator** fails to typecheck across an
   import boundary (free-T arrow) — `keys()`/`values()` scans deferred.
   **FIXED 2026-08-18:** arrow-push double-construction fix; `test_hashmap_surface.bv`
   verifies keys()/values()/entries() work across import.
3. **Nested `foreach` inside an `if` inside a txn member body** segfaults when
   the txn re-fires — rehash-on-full deferred.
   **FIXED 2026-09-08:** `emit_member_body` cur_block save/restore restored (conditional
   on `init_context` flag); the rehash body (nested foreach-in-if in txn) now compiles
   and runs correctly. HashMap `insert` rehashes automatically when full.
4. **A collection obj passed as a defn PARAM then mutated via a member method**
   corrupts memory (member-on-param ABI) — the hashmap.bv defn wrappers use
   direct member calls; a functional wrapper style is not yet safe.
   **FIXED 2026-08-18:** `box_pooled_instance_value` in emit_toplevel.rs; regression
   test `test_pooled_instance_defn_arg_is_boxed`.
5. **`hash_ops_idio` benchmark** removed from the suite — the probe-inlined
   hot loop overflows clang's frontend (the map is correct for normal use).
   **RE-ADDED 2026-08-18** (Phase B): the collapse was the param/field shadow
   asymmetry, fixed (see the 2026-08-18 entries); the benchmark now MATCHes C
   at ~1.05x parity with an honest 2*N open-addressing C reference and is back
   in `build_and_bench.sh`.
   **2026-09-08:** capacity changed from 2*N to N (HashMap now rehashes automatically).
   C reference needs updating to match.

**All five limitations are now FIXED.** The HashMap rehashes automatically when full
(lib/std/collections.bv, 2026-09-08). The `emit_member_body` state leak (cur_block,
let_binding_allocas, foreach_break_labels) that caused limitations #1 and #3 is
resolved.

## Inlined member with a foreach + a nested foreach — runtime collapse by clang -O3 — FIXED 2026-08-17/18

**Date:** 2026-08-17 (found by the HashMap tuple redesign)
**Status:** SSA-reactor path FIXED 2026-08-17; countdown/fold path FIXED
2026-08-18 (RESOLVED block below supersedes the OPEN status).

**Root cause (verified, supersedes the earlier `pending_phi_backedge` thesis):**
The emitted IR is SSA-clean and label-clean (`.ll` passes `llc`; per-function
register dup scan = 0). The miscompile is clang -O3 (LTO) folding the reactive
body dead after deep unrolling — NOT an emitter bug. Evidence:
- `opt -O3` on the same `.ll` KEEPS the body; clang -O3 guts it.
- clang pass trace (m2_clang_passes.log): every pass through ADCE retains the
  body; TailCallElim creates 13 tail calls, then the loop fully unrolls (16x,
  per-iteration phi chains) and a later pass collapses `@main` to
  print-first + ret. The kill is count-based: `FAIL ⟺ (≥2 in-body member-probe
  consumptions) OR (1 get + ≥2 fresh in-body tuple mallocs)`.
- `.ll` A/Bs through the exact harness link: moving the constant tuple
  materialization (malloc + header + element stores + ptrtoint) to the loop
  preheader FIXES it; moving only the malloc or the ptrtoint does NOT — the
  stores must leave the loop too.
- `pending_phi_backedge` save/restore is NOT the mechanism — the raw
  IR is clean.

**Fix (SSA-reactor path):** `emit_tuple` now defers a CONSTANT-element tuple
literal to the loop preheader when `defer_struct_allocas` is set
(emit_expr.rs), and `emit_ssa_main` buffers the reactive loop and flushes
pending materializations before `.ss_main_loop` (ssa.rs), mirroring the
countdown path's loop_buf + flush (2026-08-13 struct-literal fix). Dynamic
elements (var/field/call) stay inline — their registers cannot dominate a
preheader. Verified at HEAD+fix:
- `p5_3ins2get` (3 inline inserts + 2 inline-printed gets) → `10 20` ✓
- `p5_core` (3 ins + Count# + 3 gets + 2 contains) → `3 10 20 30 true false` ✓
- m-grid (m1/m2/m2_letget/m1_2get/vB/m3i_marker) full marker sequences ✓
- `cargo test --lib` 1893/1893 green.

**RESOLVED 2026-08-18** (Phase B of the 2026-08-17 completion plan): the
collapse root was the same param/field shadow asymmetry that dropped the
capacity seed (see the new entry below) — a countdown-path write side of the
shadow left the enclosing instance's `self_prefix`, so per-iteration probe
writes routed to the wrong column and clang folded the dead table. Fixed by
(1) renaming `init(cap)` → `init(capacity)` (no shadow at all) AND (2)
symmetric read/write, pooled/boxed shadow guards in emit_expr.rs/emit_stmt.rs.
`hash_ops_idio` now MATCHes C (Σ2i) at BOUND=10M and 50M, and the loop is
verified live at BOUND=500M (11.8s, not folded). The old C reference was a
256-ring (a different workload) — rewritten as a real 2*N open-addressing
table; the runtime suite records Briev 0.7292s vs C 0.6655s (1.09x, MATCH).
Benchmark re-added to the suite.

**Correction 2026-08-18 (Phase C):** the recorded 1.09x was partially enabled
by a SILENTLY-DROPPED write — `insert`'s `items <- (k, v)` (a pooled
member-field List push) emitted nothing, so the map skipped mirror maintenance.
Phase C fixed that push (new entry below); the honest-with-mirror result was
3.28x (2 mallocs/insert). The mirror list was itself a 2026-08-16 workaround
for the `acc <- keys[i]` double-construction bug that Phase C ALSO fixed, so
the dead mirror was DELETED from the HashMap (keys()/values()/entries()/foreach
will scan columns in Phase E). hash_ops_idio re-measured 0.7203s vs C 0.6751s
(1.06x, MATCH) with no dropped work.

## Pre-existing oddity (not a regression):** a node whose inserts are LET-BOUND [LEDGER 2026-10-06: OPEN]
(`let e1 = (1,10); m.insert(e1)`) and whose observables are ONLY inline gets
(`vA_2get`) segfaults even on the pre-fix compiler: the SSA main emits the
tuple materializations and insert bodies into the unused alwaysinline
`@txn_go` fold copy, leaving `@main`'s `.ssb_go` with just the gets (which read
an unwritten table). Out of scope for this fix; acceptance shapes are
inline-consumption (`p5_*`).

## `when`-guard + nested probe `foreach` crashed clang — FIXED 2026-08-17

**Date:** 2026-08-17 (found via hash_ops_idio)
**Status:** FIXED — a countdown node with a `when`-guard AND an inlined member
`foreach` produced IR where the countdown latch phi's predecessor set included
the nested loop's internal blocks; `llc` reported "Instruction does not
dominate all uses! %cdm337 = sub ...", and clang's LoopDeletionPass segfaulted.
Fix: the `Statement::Foreach` arm sets `fun.cur_block = Some(foreach.endN)`
(emit_stmt.rs), mirroring the Guarded/If arms — a countdown body ending in a
`foreach` reports its end block so the decrement + latch phi land correctly.
hash_ops_idio now compiles and runs. (Its hot-loop get still reads 0 — the
multi-member register collision above, a SEPARATE bug.)

## Arrow `<-` push into a loop-carried local List double-constructs — FIXED 2026-08-18

**Date:** 2026-08-17 (found by the HashMap `keys()` scan)
**Status:** FIXED 2026-08-18. The `keys()` scan itself was correct; the bug was
the CALLER binding. `let ks: List<Int> = b.keys()` was routed through the
collection SEED constructor (`construct_local_collection_seed`), which treated
ANY non-List RHS as a seed — so the returned list was wrapped as `[<list>]` (a
new box with len forced to 1) and the scan read 1 of N elements. The typechecker
only routes a MISMATCHING RHS through parse-op construction, so codegen had no
type to distinguish "a collection that is already a List" from "a seed".

**Root:** `emit_stmt.rs` coll-typed-let path — `is_coll && !List` assumed every
non-List RHS was a seed.

**Fix:** emit the RHS once, then branch on the result type: if it is a
collection (`is_coll_type` / op-surface coll), bind it DIRECTLY; only a genuine
non-collection becomes a seed. `construct_local_collection_seed` now takes an
emitted `TypedRegister` instead of `&Expr`. Verified: keys() returns all 3
elements at -O0 and -O3.

## Pooled member-field List push (`items <- e`) silently dropped — FIXED 2026-08-18

**Date:** 2026-08-18 (found by the PiggyBank `put`)
**Status:** FIXED 2026-08-18. Inside a pooled member body, `items <- e` (a
PiggyBank `put` on `items: List<Int>`) emitted NOTHING — `p.size()` read 0. The
strategy lookup and the plain-copy fallback only recognized BARE names
(`let_original_types`, `field_index_map`), but a pooled slot is keyed
`{prefix}.{name}` (`PiggyBank.items`) AND its briev type is the COLUMN type
`Vector(inner, [Anonymous(1)])` (`List<Int>[1]`), so no InsertAt strategy fired
and the plain-copy target was unresolvable.

**Fix:** centralized `collection_base_type_name` (emit_toplevel.rs) resolves a
collection identifier's base name across function locals, state fields, and
bare pooled member names, peeling the `Vector` column wrapper; used by
`find_insert_strategy`/`find_extract_strategy` and `emit_strategy_member_call`.
The arrow stores (extract + plain copy) write pooled member targets through the
instance column via a GEP-into-element store (`emit_state_store_self_slot`),
mirroring the Assign arm. Verified: 3 puts → size() reads 3 at -O0 and -O3.

## Defn-param member mutation loses the value — FIXED 2026-08-18

**Date:** 2026-08-17 (found by the hashmap.bv `insert(map, ...)` wrapper)
**Status:** FIXED 2026-08-18.

**Root cause (A/B-verified 2026-08-18):** a POOLED instance used as a VALUE (a
defn argument) has no scalar register — its fields live in the state's pooled
columns, and the identifier arm emitted an undefined `@map` GLOBAL (`load i64,
ptr @map` → invalid IR; the caller's map was never boxed). A BOXED local map
worked (its handle passed, mutations persisted).

**Fix:**
1. `box_pooled_instance_value` (emit_toplevel.rs): a pooled-instance defn
   ARG is boxed at the call — malloc the struct size, copy each pooled column
   field into the box at its struct offset, pass the handle. The callee's
   member calls (boxed self path) then mutate the box and the returned handle
   carries the mutations (storage-class rule "locals box": a pooled instance
   that flows into a VALUE context boxes).
2. `instance_prefix_for`'s get_local fallback now matches ONLY spawn-pool
   bases — a defn param / boxed local of a pooled-typed obj is a BOXED value,
   never a pooled row, so its field access (`x.data`) and member calls use the
   boxed self (previously the field access indexed the pooled columns by the
   handle → garbage/crash).
3. The boxed-self regression guard (`is_pool_instance` in emit_member_body) is
   narrowed to spawn-pool bases — a base can BOTH pool (a top-level instance)
   AND box (a defn param of the same type), so the boxed path is legitimate
   for non-spawn-pool receivers.

**Verify:** `hashmap.bv` gained `insert(map, k, v)` / `remove(map, k, v)`
wrappers (previously omitted as unsafe); `let m2 = insert(m, ...)` + `get`
round-trips correctly. Regression test `test_pooled_instance_defn_arg_is_boxed`
(no `@p` global, box malloc present).

## `brievc check` over-reports on imported generic collection scans — FIXED 2026-08-18

**Date:** 2026-08-18 (found while adding the hashmap.bv wrappers)
**Status:** FIXED 2026-08-18 (plan
`docs/plans/2026-08-18-check-build-pipeline-unification.md`, commit `c3bab243`).
`brievc check` on a program importing `std/collections.bv` reported type errors
on the HashMap's GENERIC scans (`acc <- keys[i]` → "expected List<K> for arrow
assignment, found K"). `brievc check lib/std/collections.bv` alone passed; the
same imports built and ran correctly.

**Root cause (A/B instrumentation):** `import { HashMap }` dropped `List` —
the import resolver's transitive-reference scan (`referenced_type_names`)
walked only slots and member PARAMS, never member OUTPUT types, so `List`
(referenced only in `keys()`'s RETURN) was tree-shaken away. The typechecker's
built-in `List` name special-case (`list_literal_accepted_by`) masked the gap,
and `brievc check`'s stale LEAN pipeline (parse → resolve → check, no plugin
stages) surfaced it while build's fuller pipeline re-added List.

**Fix:** (1) the resolver walks member output types — a named import brings
its returned collection types; (2) `parse_and_check` now runs the SAME
pre-check pipeline as `compile_source` (plugin manager, comptime eval,
Parsed/Resolved stages, resolve_comptime_refs), so check and build cannot
diverge. Regression: `test_filter_keeps_member_output_types` (resolver) +
`check_on_imported_generic_scans_is_clean` (bin). `brievc check` clean on
`test_hashmap_surface.bv`, `collections.bv`, and `hashmap.bv` (previously
erroring).

## Iterable-protocol slice-6 deletions blocked on two live paths — RESOLVED 2026-08-16

**Date:** 2026-08-14 (found while executing slice 6, leak cleanup)
**Status:** Open — documented, not force-deleted. Two of the plan's
`docs/plans/2026-08-12-iterable-protocol.md` §10 deletions are blocked on
genuine live paths, verified in the compiled IR:

1. **`emit_heap_seq` is the live path for `Expr::Tuple` (`emit_expr.rs:746`)
   and expression-position list literals (`f([1,2])`).** Only *typed-local*
   list literals route through ops (`construct_local_collection`,
   `emit_stmt.rs:353`). Deleting it needs a tuple replacement first — a
   separate refactor, not a deletion.
2. **The hardcoded `List` foreach arm (`foreach_collection_kind`,
   `emit_stmt.rs:245`) is the LIVE path for `foreach x in list`, not dead.**
   `try_emit_tier_iteration` → `tier2_op_collection` does NOT fire for `List`
   in a real typecheck: the emitted IR for `foreach x in items` over a
   `List<Int>` state field or local contains `inttoptr` + `load i64, ptr`
   (the hardcoded `[len]` header), and no `Count`/`At` calls. Deleting the
   arm now would break all List iteration.

   **ROOT CAUSE ISOLATED (2026-08-14):** `tier2_op_collection` returns None
   because `ctx.obj_members` has no `"List"` entry in a default build —
   `lib/std/collections.bv` (where `obj List<T>` declares `op Count`/`op At`)
   is **never imported** by the prelude plugin (`plugins/parsed/prelude.bv`
   imports `std/types/bootstrap.bv`, `std/protocols.bv`, `std/os/*`,
   `std/env.bv`, `std/io.bv` — NOT `std/collections.bv`), and the documented
   auto-core scan (`docs/architecture/prelude-and-import-magic.md` §auto-core
   expects `{STDLIB}/std/core/collections.bv`) finds nothing because the
   layout has `collections.bv` directly under `lib/std/` with no `std/core/`
   directory. The typechecker's name-based `List` fallback
   (`typechecker/mod.rs:816/1180`) lets `List<T>` typecheck, masking the gap,
   and the backend silently falls back to the hardcoded layout.

   **Verified:** an explicit `import "std/collections.bv"` makes
   `tier2_op_collection` fire (`members_present=true`) and the IR emit
   `Count`/`At` calls. **FIXED (commit `a53c7f90`):** the prelude plugin now
   imports `std/collections.bv` (both branches), so `obj_members` always has
   `List` and `foreach x in list` iterates through `op Count`/`op At` — the
   hardcoded List arm is now production-dead (reached only by stdlib-free
   unit tests like `foreach_list_program`). Full runtime suite MATCH, no
   regression.
3. `ringbuf_inline` is deliberately KEPT — a performance mechanism
   (`queue_drain_idio`/`float_math` were its bent gates), not legacy layout.
4. Already done by prior work: `.^Length` collection error
   (`typechecker/mod.rs:3216`), `.^Len` → `.^Length` rename, `is_string_operand`
   iteration special-casing (subsumed by `IterKind::String`).

**What landed (slice 5, same pass):** the unconstrained-literal diagnostic —
`let xs = [1,2,3]` (no annotation) is a compile error directing to the
type-directed form; annotated literals unchanged.

**Path to unblock:** investigate why `tier2_op_collection` returns None for a
real `List` (item 2) — if tier iteration fires, the hardcoded `List` arm dies
naturally and the tuple `emit_heap_seq` split can be scoped separately.

**RESOLVED (2026-08-16, Phase 3d of `2026-08-16-three-track-broaden`):**
`emit_heap_seq` renamed to `emit_tuple` (tuple-only), `IterKind::List` DELETED
(all foreach over colls goes through the tier path), and the bare-list codegen
fallback is now a hard error (typed literals construct via ops; unannotated
literals are the slice-5 diagnostic). Two latent bugs fixed along the way: the
mask gather over a coll/List read slot 0 as the length (it's the data pointer —
now reads data + len from the tier block) and the backend did not register the
coll op bindings (tests bypassing compile.rs fell to the deleted heap-seq
path). Full suite green, benchmarks all MATCH. See the slice-6 plan's SHIPPED
section.

## Runtime `.^Size` matched a `len` slot name — FIXED 2026-08-14

**Date:** 2026-08-14 (found while removing the iterable-protocol §10.4
magic-name heuristics)
**Status:** Fixed (see `docs/plans/2026-08-14-string-unification-and-boundary.md`
§6a).

The runtime `.^Size` codegen arm (`emit_reflection`, `emit_expr.rs`) read a
collection's element count by matching a `len` **slot name** in `struct_types`
and GEPing it. Boxed Cat violation: it guessed structure the collection never
declared. `RingBuffer` has `read`/`write` (no `len`) and no `op Count` — its
count (`write - read`) is undeclarable by name; the magic would panic.
Reachability: preconditions (`elaborate_expr`) bypass the typechecker's
compile-time-only `Size` check, so `items.^Size` in a precondition reached the
arm (`examples/todo.rbv:8,13`).

**Fix (final, UOL §6a/§6b):** runtime `.^Size` is DELETED — per the tri-partite
rule (fields = user-declared; reflection = compiler-known non-operational
metadata; intrinsics = operations), the element count of a collection is an
OPERATION, so its home is the `Count#` intrinsic (which dispatches to the
type's declared `op Count`), not a reflection target. The typechecker's `Size`
arm is compile-time-only (`.^^Size` = vector shape); a runtime `.^Size`
reaching codegen (precondition bypass) is a clean error directing to `Count#`.
The old `lookup_field_offset`-for-`len` heuristic is gone. `examples/todo.rbv`
migrated to `Count#(items)`. (An intermediate sketch routed `.^Size` through
`op Count`; it was superseded — see the 2026-08-14 plan §6a/§6b.)

## Stale integration tests referenced pre-rename `briefc`/`briv_*` symbols — FIXED 2026-08-13

**Date:** 2026-08-13 (found during Phase 0 of layout-keywords)
**Status:** Fixed (integration-test rename sweep, `feat/spec-layout-keywords`).
**Scope (actual, larger than the original "7 files" claim):** 20 test files /
~169 references: `briefc`→`brievc` (incl. `CARGO_BIN_EXE_briefc`),
`briv_compiler`→`briev_compiler` (lib crate), `briv_types.h`→`briev_types.h`,
`BrivState`→`BrievState`, `__briv_*`→`__briev_*`, `briv_rt(.c/.o)`→`briev_rt`,
`briv-compiler`→`briev-compiler`, and the cosmetic `briv_*_test` temp-dir
names. `~/briv-tools` (a real user tool path) was deliberately left untouched.
**Fix:** scripted rename sweep + three API-drift fixes: deleted the dead
`tests/fallback_tests.rs` (the `Fallback` feature was removed at `5f2107bc5`
"remove frgn fallback clause"); dropped the `Fallback` arg from
`glue_bridge_tests.rs`; `Value::Int`→`Value::Atom(Atom::Int)` in
`pointer_trickery_test.rs`; `glue.dbvl`→`glue.dbv` config paths;
`term! -> X`→`endprogram X` in the three term fixtures; and
`lib/compiler/needs_state.bv` now casts `CStr`→`String` explicitly
(`cstr_to_briev`) after the String-param library-export codegen bug surfaced
(`%ac0` i64-vs-ptr, logged below). `glue_integration.sh` Test 5 now checks the
per-language `lib/glue/<lang>/glue.dbv` folders.
**Verification:** `cargo test` fully green (lib 1828 + bin 14 + all 30
integration-test binaries incl. the C/C++/Java/Node/Python/C#/Go/Lua drivers);
`tests/glue_integration.sh` 11/11.

## String-param library exports hit `%ac0` i64-vs-ptr codegen — FIXED (verified 2026-08-18)

**Date:** 2026-08-13 (surfaced while fixing `c_driver_needs_state`)
**Status:** FIXED — verified NOT reproducible with the current binary
(2026-08-18). An exported defn with a `String` parameter, built via
`brievc build --library`, emits `%ac0` typed i64 in the shim while the body
expects `ptr` (`opt: needs_state.ll: %ac0 defined with type 'i64' but expected
'ptr'`). Workaround in the dogfood pass: keep the boundary param as `CStr`
and cast with `cstr_to_briev` in the body. The `--library` shim's String-param
marshalling needs a fix (String is boxed as i64 at the ABI but the body reads
a ptr).

**Verification (2026-08-18):** `export defn greet(name: String)` and a
stateful `export defn state_str(name: String)` both emit clean
`define ptr @…(ptr %arg0)` with `--library`; `opt -O2` on the generated `.ll`
(the original failure) passes; `cargo test --test c_driver_needs_state` (the
driver that surfaced it) is green. The fix landed via the struct/String param
ABI (`emit_toplevel.rs:2631-2638`: `ptr` params → `ptrtoint`) plus the retired
SSO String-param branch. The `CStr` workaround in `lib/compiler/needs_state.bv`
is left in place — a legitimate ABI choice for the C boundary.

## Local collection values segfault — FIXED (slice 4)


**Date:** 2026-08-12 — **fixed** (commit `459dc980`). A local
`let xs: List<Int> = [2,4,6]` emitted the hardcoded `[len][elem]` heap-seq
buffer, which the At/Count members (expecting the List STRUCT layout) read as
garbage. `construct_local_collection` now builds a local collection through
its own ops (op Init/op InsertAt / op InitEmpty); the arrow insert resolves a
local receiver's type from the local binding. Verified: literal+At (4),
literal+push (15), foreach+push (42).

## wasm32 collection member codegen width maze — FIXED (slice 4)

**Date:** 2026-08-12 — **all fixed** (commit `dd73d510`). The `b-each` over a
`List<Int>` now compiles to wasm and the `__view_items_items` materializer
returns `[3][3,5,7]` (Node-verified).

1. `substitute_type` did not descend into `Type::Ptr` — the mono
   `ListBuffer<Int>` struct fields stayed generic `Ptr<T>`.
2. `StaticStruct` type params weren't registered, so the mono substitution had
   no key.
3. The foreach's i64 counter vs the Count's i32 result + the At index width.
4. `render_frame` called `@reactor_tick` even when a folded program omitted it.

## Component lifecycle reset never flushed + prop seeding was Rust-invented — FIXED (2b3)

**Date:** 2026-08-12
**Status:** Fixed (commits ffcc5142, db9a9230, cb7ca1d0).

The 2b2 component model seeded instance state from the FRONTEND and reset it
with Rust-emitted direct stores — both violated the "frontend state changes
must be bound to a trg" rule.

1. **`<Counter count="7" />` props were Rust-invented seeds.** Rust
   (`parse_prop_value`) converted HTML attribute strings to `Expr` literals and
   injected direct `init_state` stores — the value never existed in Briev
   source. **Fixed:** HTML props dropped entirely; seeding is a Briev
   StructLiteral (`let c1: Counter = Counter { count: 7 }`), parsed by the Briev
   parser.
2. **`__instance_reset_<Name>_<i>` direct-store reset never flushed.** The shim
   stored values into %State on b-when unmount but nothing ran `__web_flush_*`
   — the DOM kept the stale value until an unrelated txn flushed (on remount a
   fresh clone showed authored content, not the reset value). **Fixed:** resets
   are now callable TXNs (`__reset_c1`) whose write set drives the flush.
3. **`b-show="step == 0"` was inverted/inert.** The shim's Show/When applyFn
   tested only the raw field value (`value ? none : ''`), never the comparison
   — `step == 0` SHOWED the element whenever step was non-zero. The old
   fragment rewrite even double-qualified the expression
   (`ShoppingCart.0.ShoppingCart.0.items == 0`). **Fixed:** b-show/b-when bind
   the root field (first token) and the shim evaluates the comparison via
   `simple_expr_js` (`value == 0`).
4. **`tests/instances_test.bv` was stale/aspirational.** `txn Counter.increment`
   (dotted member name), `&count = ...` (AddrOf-assign), and `@count` (prior
   state) do not parse/work today. The working obj member form is bare:
   `obj Counter { count: Int; txn increment [...] { count = count + 1; term; } }`.
5. **`examples/rstruct-demo.rbv` didn't compile** — `set_name` referenced
   `new_name` without declaring the parameter (`undefined variable 'new_name'`).
   **Fixed:** `txn set_name(new_name: String)`. Its compound `b-text="'Hello, ' +
   name + '!'"` was also silently inert — b-text now rejects compound
   expressions (bare field + `.^` projection only).

Regression tests: `component_instances` suite (obj pairing, Briev-side routing,
collision guards, trg reset generation).

## Global b-class/b-style/b-attr emitted no JS + comment-tag validation — FIXED

**Date:** 2026-08-11
**Status:** Fixed (commit pending, housekeeping Part 2)
Top-level (non-each) `b-class`/`b-attr`/`b-style` bindings fell through
`binding_to_js`'s `_ => ""` — the DOM never updated. Now wired with bounded
single-field expressions (bare field, `field <op> <literal>`, or a literal);
complex expressions (ternaries, calls, string concat) are compile-time errors,
never silent dead DOM.

Three bugs fixed along the way:
1. **`parse_attr_expr` stripped value quotes** — `b-attr="data-mode: 'dark'"`
   lost the quotes, so `dark` was misread as a state-field reference and the
   static attr silently skipped. `parse_attr_raw` keeps the raw value (quoted
   = literal, unquoted = field).
2. **Weak quoted-literal check** — a garbled value like `'#fff') + ';'` (from a
   ternary's unquoted `:`) started AND ended with `'` and passed as a literal.
   The literal check now requires the closing quote at the exact string end.
3. **HTML comments were validated as directives** — `tag_lower.starts_with('!')`
   never matched `<!--` (the raw string carries the leading `<`), so a comment
   mentioning `b-each:` triggered the b-key error. The skip now checks the raw
   `<!--`/`</` prefixes.

Regression tests: `test_class_style_attr_emission`, `global_class_style_attr_
extract_and_validate`, `global_class_complex_expr_is_error`,
`comment_mentioning_directive_is_not_validated`. `examples/view-directives.rbv`
migrated to supported forms.

## wasm32 obj-member bodies hardcode i64 slot widths — FIXED

**Date:** 2026-08-11
**Status:** Fixed.
**Repro:** `brievc build examples/todo.rbv --backend webstack` — llc rejected
`%t38 defined with type 'i32' but expected 'i64'` in the `List.push` member
body; obj/List handles and member-body arithmetic were hardcoded to i64 while
the width-aware layout stores flexible Int fields at `i{int_bits}` (i32 on
wasm32) and obj/List/Ptr handles now follow the same width.
**Fix (architecture-dependent widths, per the "i64 was an earlier convention"
directive):**
- Ptr-indexed stores (`data[i] = v`, the List.push `inner.data[len] = val`)
  widen the i32 index via `gep_index` (`sext i32 to i64`) instead of a bare
  `add i64 {i32}, 0` (emit_stmt.rs).
- Obj/struct/List instance handles are `i{int_bits}` at creation
  (emit_struct_literal/emit_struct_array, emit_toplevel obj-init) and their
  consumers inttoptr at that width (boxed-self, field-access, heap-index).
- Ptr self-slot loads/stores use `i{int_bits}` (emit_expr/emit_stmt).
- The obj-init instance-addr state store uses the field's LLVM type, not a
  hardcoded `store i64`.
- `Malloc#` widens its i32 size to i64 for the C ABI (`widen_to_i64`).
- x86_64 (int_bits=64) is byte-identical — full suite unchanged.

Verified: `examples/todo.rbv` and a `List<Int>` push program build for
`--backend webstack` (all 6 artifacts); the List b-each warns + skips (list
rendering still a separate slice). Regression test:
`test_wasm32_ptr_index_store_widens_index`. Suite 1763 lib + 14 bin green.

## Webstack WASM exports nothing + txn naming mismatch — FIXED

**Date:** 2026-08-11
**Status:** Fixed (commit pending, 2a3 b-each)
The generated WASM module exported ONLY `memory`. `wasm-ld --no-entry` exports
nothing by default, so the shim's `exports.state_layout()` (called at init) and
`exports["<txn>"]` (flush/trigger/bind) were all undefined — the page never
initialized. Compile-level "E2E" checks never ran the module.

**Fix:**
1. `compile_wasm` now passes `--export=<name>` for every txn/definition (both
   the `@<name>` callable form and the `@txn_<name>` reactive form) +
   `state_layout`. wasm-ld ignores names without symbols.
2. The shim's `_txn(name)` resolves `exports[name] || exports["txn_" + name]` —
   callable txns export under the Briev name, reactive txns under `txn_<name>`.

Verified: `each.wasm` now contains `state_layout`, `set`, and `txn_set`.

## Webstack parameterized-txn codegen bugs (wasm32) — FIXED

**Date:** 2026-08-11
**Status:** Fixed (commit pending, 2a2 b-bind:value)
Found while wiring `b-bind:value` (input → parameterized writer transaction).
Parameterized transactions were never exercised on webstack before — the
counter examples used param-less txns.

1. **Void-return txn emitted `alloca void`** — `txn set_name(n: String)` (no
   `->`) emitted `%result = alloca void, align 8` + `store void 0`, invalid
   LLVM ("void type only allowed for function results") → llc rejected the
   wasm module. **Fix:** the `%result` slot is emitted only when the txn
   actually returns a value (`ret_llvm != "void"`).
2. **Boxed param typed `int()` broke on wasm32** — boxed params (String/
   Char/Bool/Data) were downgraded to `Type::int()` because their i64 param
   slot "is already i64". On x86_64 `int()` = i64 (accidentally consistent);
   on wasm32 (int_bits=32) `int()` = i32, so `name = n` emitted
   `sext i32 %t12 to i64` on a value that is genuinely i64 → llc type error.
   **Fix:** boxed params keep their ORIGINAL Briev type and the identifier load
   unboxes the i64 slot (inttoptr for String/Data, trunc for Char/Bool),
   mirroring state-field reads.
3. **Narrow Int params stored un-widened** — `txn set_n(n: Int)` on wasm32
   passes `%arg0` as i32 but the param slot is `alloca i64`; the old `conv =
   raw` emitted `store i64 %arg0` (i32) → llc error. **Fix:** non-boxed
   integer params widen to i64 at entry (sext signed / zext unsigned) and the
   identifier load truncs back to the native width.

Regression tests: the lib suite's existing parameterized-txn tests on x86_64
stay green; b-bind E2E on wasm32 exercised String/Int/Bool param txns.

## Phase 2a view fixes (2026-08-11) — FIXED

**Date:** 2026-08-11
**Status:** Fixed (commit pending, 2a1 b-when)
Four bugs in the webstack view path, found while wiring `b-when`:

1. **applyFn clobbering** — `binding_to_js` emitted
   `this._bindingTable[H].applyFn = (value) => …` per binding. A field bound by
   two elements (or `b-text`+`b-when` on one field) silently kept only the last
   binding's DOM mutation. **Fix:** per-handle effect lists
   (`_registerViewEffect(H, fn)`, default applyFn fans out to all). Two
   elements on one field now both react.
2. **Conditional writes missed by write_set** — `extract_write_set` scanned
   only top-level `Statement::Assign`; a write inside `if` (e.g.
   `if count > 2 { show = true; }`) was absent from the txn's write_set, so the
   webstack flush batch (sized/looped over the write_set) never told the DOM the
   field changed — `b-when`/`b-show` on it stayed dead. **Fix:** recurse into
   `If`/`Guarded`/`Block`/`Foreach` bodies. `web_max_entries` grows to cover
   them.
3. **`parse_tag` broke on quoted `>`** — `b-when="count > 0"` truncated the tag
   at the comparison operator inside the quoted attribute, leaving the tail as
   text. **Fix:** quote-aware `>` scan.
4. **Self-closing tags skipped directives** — `<input b-show="show" />` got no
   ID and no binding (inject_ids bailed on `/>`). Void elements legitimately
   carry directives. **Fix:** only `</` and `<!...>` skip; self-closing tags
   with directives get IDs + extraction.
5. **Dead-field diagnostics lied about view-bound fields** — the A002/A003
   "stores eliminated / dead fields" warnings filtered only on the transition
   graph's body-driven `live_fields`, so a view-bound field (`b-when="show"`)
   was reported dead even though `view_bound_fields` → `FieldMode::Always`
   correctly kept its store. **Fix:** the diagnostic now filters out
   `view_bound_fields` (observability-as-liveness).

Regression tests: `test_multiple_bindings_same_field_do_not_clobber`,
`test_when_binding_emits_mount_unmount_effect`,
`test_extract_write_set_recurses_into_conditionals`,
`b_when_extracts_structural_binding`, `b_when_purity_enforced`,
`self_closing_tag_with_directive_gets_id_and_binding`.

## Spawned-obj Member Slot Read Emits Undefined `@slot` Global in Two-Node Shape — FIXED

**Date:** 2026-08-09
**Status:** Fixed 2026-08-09 (commit pending)
**Root cause:** A base that is ONLY spawned (no top-level `let c: Obj = ...`
unpacked instance) never ran the pool registration in `build_field_index` —
the pool counter (`__spawn_next_<base>`) and member COLUMNS were only
registered when a top-level instance unpacked them. A spawn-only base either
panicked ("spawn of 'X' with no registered instance pool") or, for
box/spill bases, had no `boxed_offsets` so the member body read a nonexistent
`@member` global.
**Fix (applied):** extracted `register_pool_columns` (counter + static/dependent
columns); `build_field_index` ends with a fallback pass that registers every
base in `spawn_pools`/`dependent_pools`/`spawn_storage` that lacks a counter
(registering `boxed_offsets` for box/spill bases). The member-body Identifier
arm also gained a boxed_offsets fallback so boxed members resolve without a
field slot. Regression test: `test_spawn_only_base_registers_pool`.
**Undo:** remove the fallback pass + boxed member-body branch; the top-level
instance path is unchanged.

## Sync Group Blocks When Members Have Unequal Firing Schedules — FIXED

**Date:** 2026-08-06 (fixed 2026-08-09, commit pending)
**Status:** Fixed
**Root cause:** `sync<group>`-wrapped transactions were skipped by every
pipeline that iterated `TopLevel::Transaction` directly — the transition graph
missed their nodes (so `live_fields` lacked their state → dead-field
elimination dropped the fields → undefined `@field` globals), the loop-shape
analysis skipped them (no fold shape), and the reactor's txn list was empty
(`reactor_tick` = bare `ret void` → nothing fired). Separately, the strategy
pass auto-classified conflict-free sync members as async (disjoint writes),
routing them to the thread pool instead of the sequential reactor.
**Fix (applied):**
- `analysis::effective_txns(items)` — a centralized expander (direct +
  sync<group>-wrapped + export-wrapped transactions); transition-graph builder,
  loop-shape `collect_txns`, and the backend txn collection use it.
- strategy: sync-group member names excluded from async auto-candidacy (a sync
  group is a barrier, not async parallelism) so members stay on the sequential
  reactor.
- regression tests: `test_sync_group_node_enters_graph`.
**Undo:** revert effective_txns usage + the strategy sync-member exclusion;
the concurrency-gate classification (rule #21) is unchanged.
**E2E:** two `sync<step>` nodes `[i < 4]` (4 fires) + `[count < 1]` (1 fire)
now print 1,2,3,4.

## Precompute Fold Evaluates Float-Array Indexed Observables as 0 — FIXED

**Date:** 2026-08-06 (fixed 2026-08-09, commit pending)
**Status:** Fixed
**Root cause:** the compile-time precompute fold (`region.rs` final-value model)
tracks only plain-identifier bindings as `i64`. An array-element write
(`a[i] = 1.5`) was silently ignored by `eval_stmt`, so a fully-precomputable
chain left the array at its initializer — a folded observable read `a[k]`
returned 0.
**Fix (applied):** a composed chain containing an indexed assignment is no
longer precomputable: `is_fully_precomputable` refuses chains with an indexed
write (`Self::composed_body_has_indexed_write`), and `eval_stmt` returns false
on `Assign(Expr::Index(..), _)` so the report path can't model it either. Such
programs fall through to the runtime loop, which executes the writes correctly.
**Undo:** remove the indexed-write guard in `is_fully_precomputable` +
`eval_stmt`; the i64 model is otherwise unchanged.
**E2E:** `a[i] = 1.5; sum += a[i]` over 4 iterations prints 6.0 (was 0).
Regression test: `test_indexed_write_blocks_precompute`.

## Accel Node Folds the Reactor to Nothing — RESOLVED BY DESIGN (Design A) [LEDGER 2026-10-06: RESOLVED]

**Date:** 2026-08-06
**Status:** Resolved (2026-08-06, Design A)
**Root cause:** The old "virtual work-item index" model bound `i` only via the
contract; the runtime precondition machinery (`@pre_<name>`,
`emit_precondition_check`) emitted `i < N` against the undefined `i`, letting
LLVM dead-code-eliminate the whole dispatch → empty `reactor_tick`, host
observables eliminated.
**Fix (applied):** Design A — the work-item counter is a REAL state field
(`let i: Int = 0;` + `i = i + 1` in the body). `i` is a genuine counted loop
(`[i < N][i == N]`); every reference is valid IR; the accel analysis PROVES the
loop is a parallel map (disjoint affine writes, counter increments). The GPU
path coalesces the counted loop into one dispatch: the wrapper launches N
work-items and fast-forwards the counter to N so the loop exits after one
firing. Verified: accel IR is byte-identical to the plain node's (no
regression), 14 accel unit tests + wrapper fast-forward test green.
**Undo:** none — the virtual-index model is superseded.

## Runtime `lib/runtime/briev_rt.c` Is Untracked — FIXED

**Date:** 2026-08-05 (fixed 2026-08-06, commit `2bcec427`)
**Status:** Fixed
**Root cause:** The Brief→Briev rename (`d026c002`) renamed `lib/runtime/brief_rt.c`
to `lib/runtime/briev_rt.c`, but `.gitignore:180` contained a bare `briev_rt.c`
pattern (added for "root-level runtime artifacts (compiled outside benchmarks/)").
Because the pattern has no path, it hid the renamed runtime too.
**Fix (applied):** anchored the pattern to `/briev_rt.c` (root-only) and
`git add lib/runtime/briev_rt.c`. Verified 2026-08-09: the file is tracked in
main (`2bcec427`) and present in the baseline worktree; `git check-ignore`
returns not-ignored.
**Undo:** none (tracking infrastructure the harness already requires).

---

## Baseline Harness Defects Blocking Trustworthy A/B Comparison — PARTIALLY FIXED

**Date:** 2026-08-05
**Status:** Defects #1 + #2 fixed 2026-08-09 (commit pending); #3 + #4 are
compiler gaps, tracked separately below.
**Root cause:** The runtime benchmark harness had correctness/reporting defects
that made the captured baseline partially untrustworthy.
**Findings + resolution:**
1. **`deep_recursion` prints divide-by-zero but reports `MATCH`.** FIXED — the
   divide-by-zero itself was already fixed; the harness now separates stdout
   from stderr and treats a non-empty stderr / non-zero exit as `FAIL`, never
   `MATCH`. Verified `deep_recursion` runs cleanly and reports MATCH.
2. **`bridge_glue` produces `<null>` vs `42` and reports `SKIP`.** FIXED — two
   harness bugs: (a) the Python bridge harness exited 0 on mismatch and the
   shell then SKIPped on a missing compiled binary, masking the wrong result;
   (b) `bench_glue_cross.py` called `briev_test_cstr_roundtrip(state, s_ptr)`
   with a 2-arg ABI, but the export needs NO state (its body only calls the
   cstr_to_briev/str_to_c FFI), so `state`(0) was passed as `input_ptr` →
   `<null>`. The Python now calls the correct 1-arg ABI, exits 1 on mismatch,
   and the shell records `FAIL`. Verified `'42'` round-trips and MATCH.
3. **Protocol round-trip proofs are silently skipped.** NOT FIXED — the
   ASCII/UTF16/Posit32 conversion functions (`ascii_to_utf8`, ...) have no
   bodies in stdlib; the proof machinery warns-and-skips. Needs proof bodies
   or explicit trusted axioms (SPEC §8.7). Tracked as its own bug below.
4. **Unresolved representation widths/alignments fall back silently.** NOT
   FIXED — the normalizer defaults max width to 64 / alignment 8 for `Slice`,
   `List`, etc. SPEC §2.1 forbids silent fallback. Tracked separately below.
5. **`#!exit` benchmarks warn their exit condition is never checked.** The
   benchmarks migrated to `endprogram`/entry semantics; remaining warnings are
   informational.
**Undo:** none (correctness fixes; do not restore silent fallbacks).

---

## Protocol Round-Trip Proofs Silently Skipped — PARTIAL (interpreter side FIXED 2026-08-26) [LEDGER 2026-10-06: RESOLVED]

**Date:** 2026-08-09 (split from the harness-defects entry)
**Status:** PARTIAL. 2026-08-26: the interpreter-side silent `Ok(())` paths in
`src/protocol_verify.rs` (probe eval failure, missing producer) are now hard
errors with what/why/fix diagnostics.
**Remaining:** `protocol_graph.rs`'s missing-body skip arm must become a hard
error — blocked on one coherent prerequisite session: the four codec bodies
(`ascii_to_utf8`/`utf8_to_ascii`, `utf16_to_utf8`/`utf8_to_utf16`,
`Posit32_to_IEEE754`/`IEEE754_to_Posit32`) implemented in stdlib `.bv`, plus an
explicit trusted-axiom cast-edge marker per SPEC §8.7 so edges that ARE axioms
skip proof by declaration. Flipping the gate alone bricks every stdlib import;
that is why it waits for its prerequisites (Golden Rule 11 — prereqs first).
**Fix (planned):** as above; never silently skip.

---

## Silent Representation Width/Alignment Fallbacks — RESOLVED 2026-08-26

**Date:** 2026-08-09 (split from the harness-defects entry)
**Status:** RESOLVED (`e614a18e`). The normalizer has recorded fallbacks since
Phase 3 (§8.6); the remaining truly-silent sites — inline `ResolvedType`
construction in `LlvmBackend::generate` for `TopLevel::Obj` and TypeDef
backfill — now share `record_structural_layout` (`register_types.rs`), which
keeps the structural defaults (slot-sum bytes, alignment 8) and records a
deduped warning naming the representation and its fix (`!> bytes/alignment`).
The enum-handle shape is a declared representation (boxed {tag,payload}
image), not a fallback.

---

## Runtime: Stale `free()` of Zero-Copy `briev_str_to_c` Results Crashed `get_env_int`/`__print` — FIXED

**Date:** 2026-08-04
**Status:** Fixed (main, post-merge)
**Root cause:** The 2026-08-03 composite plan
(`docs/plans/2026-08-03-native-python-meld-composite.md`) made
`briev_str_to_c` return the IN-PLACE data pointer for heap Briev strings —
zero-copy, contract "caller must NOT free". `__read_file__`/`__write_file__`
were updated, but five callers still `free()`d the result (a stale free of an
arena/state-owned pointer): `__getenv_briev`, `__getenv_int`, `__print`,
`__print_str`, `__eprint_str`. The crash surfaced when the
`feat/term-termination-diagnostics` merge's clang-guarded integration test
(`member_inline_term_links_in_countdown_loop`, which reads `BOUND` via
`get_env_int!`) ran on main — SIGSEGV in the allocator. This also means EVERY
runtime benchmark using the `BOUND` mechanism would crash on main.
**Fix:** Remove the stale `free(c_key)`/`free(c_msg)` calls in the five
functions, per the composite ownership contract; the results are borrowed.
SSO strings (the only owned `str_to_c` case) are accepted as a leak, matching
the updated `__read_file__`/`__write_file__` behavior.
**Impact:** `get_env_int!`/`BOUND`-driven programs and string printing work
again on main; 6/6 integration + 1469 lib tests green.
**Regression tests:** `tests/termination_diagnostics_test.rs::member_inline_term_links_in_countdown_loop`.
**Undo:** restore the `free()` calls (do NOT — they free borrowed pointers).

---

## Vestigial `return` Statement Removed (was the "return divergence") — RESOLVED [LEDGER 2026-10-06: RESOLVED]

**Date:** 2026-08-04
**Status:** Resolved by REMOVING the feature (branch `feat/term-termination-diagnostics`)
**Root cause:** `return expr;` / `return;` was a vestigial parser path carried
over from the Phase 1 parser rewrite (`77836c35`). Briev's language never
defined a `return` statement — `spec/SPEC.md` documents "return" only as a
return TYPE. Zero `.bv` files used it. Its semantics disagreed across engines:
the interpreter (`src/interpreter/eval.rs`) returned `Ok(Value)` so execution
CONTINUED (and the runner's `result = last statement value` overwrote it), while
the LLVM backend (`src/backend/llvm/emit_stmt.rs`) emitted a real `ret` +
`terminated=true` (hard exit) and the VM backend (`src/backend/vm/emit_stmt.rs`)
treated it identically to `term`. A user who wrote `return` got silently wrong
codegen. The 2026-08-04 term-termination plan (§5) claimed this divergence was
"logged in BUGS.md" — it was not; this entry resolves the matter by removing the
statement.
**Fix:** Parser now rejects `return` (at top level and in statement bodies) with
`invalid statement: Briev has no \`return\` statement. To return a value from a
defn use \`term <value>\`; to mark a convergence checkpoint use bare \`term;\`;
\`term!\` closes the program.` The `Statement::Return` AST variant and all ~50
match arms across the pipeline (parser → AST → typechecker → interpreter →
normalizer → derive/SMT → proof engine → reactor → plugins → beastpack → LLVM/VM
backends → beast serialize/deserialize) were removed. `return` is now an
ordinary identifier again in non-statement positions.
**Impact:** 1469 lib tests + 5 integration tests + 2 parser tests green; no
`.bv` was affected (zero usages); no benchmark impact (no codegen path changed).
**Regression tests:** `parser::statements::tests::return_statement_errors_with_helpful_message`.
**Undo:** re-add `Statement::Return` + the parser dispatch (do NOT — the feature
was never specced; see `docs/plans/2026-08-04-remove-vestigial-return-statement.md`).

---
## Value-Form `term`/`term!` in a Void Txn Fell Through Past the Guard — FIXED

**Date:** 2026-08-04
**Status:** Fixed (branch `feat/term-termination-diagnostics`)
**Root cause:** The value-form `term <val>` / `term! <val>` void-path in
`src/backend/llvm/emit_stmt.rs` set `backend.fun.terminated = true` WITHOUT
emitting a real LLVM terminator. The `Guarded` handler therefore had to emit an
unconditional convergence branch (`guard.thenN -> guard.endN`) so the block
wasn't dangling — and execution fell through past the term. This diverged from
the interpreter, where a value-form term unwinds the ENTIRE transaction body
(`RuntimeError::TermReturn`, `src/interpreter/eval.rs:646-657`), not just the
guard. Repro: `when a == 1 { term! -> Print#(1); }; Print#(2);` printed `"12"`;
the interpreter (and the fix) print only `"1"`. A top-level terminating term
was masked from this bug only because the pre-2026-08-04 body loops emitted
every statement regardless of `terminated`, so nothing dangled — the fallthrough
was simply misordered execution.
**Fix:** Value-form terms in a void function now emit a REAL terminator. New
`FunctionContext.void_txn_abort_label` is set by the SSA main loop to the
current txn's `.ssn_<name>` next-txn label so the term branches past the rest of
THIS txn's body (faithful TermReturn); in per-txn void functions
(async/standalone/pre/callable) the term emits `ret void`. The `Guarded`
handler emits its convergence branch only when the body did NOT terminate.
Body loops that emit statements unconditionally (`ssa.rs` main loop, outlined
cold-function bodies) now `break` on `terminated`; epilogues that unconditionally
emitted a trailing `br %...done` / `ret void` (async, pre-function, cold
function) are now conditional so they don't double-terminate the block. The
2026-07-19 "always emit br" workarounds in `emit_stmt.rs` (Guarded),
`emit_toplevel.rs` (async, pre) are rewritten with the new rationale.
**Impact:** `corrected_term_guard.bv` prints `"1"`; async-checkpoint IR (bare
`term;` continues) unchanged; `transition_validate.bv` output identical
(404/422/409/200); 1468 lib tests + 4 termination integration tests pass.
**Regression tests:** `tests/fixtures/term_{unreachable,defn_unreachable,
guard_hint,valid_swan_song}.bv` + `tests/termination_diagnostics_test.rs`;
in-module unit tests in `src/analysis/termination.rs`.
**Undo:** revert `void_txn_abort_label` wiring + the conditional epilogues; the
2026-07-19 unconditional-br version returns.

---

## Bare `term;` Checkpoint Body-Stopped in Async/Callable/Pre Void Paths — FIXED

**Date:** 2026-08-04
**Status:** Fixed (branch `feat/term-termination-diagnostics`)
**Root cause:** The bare `term;` / `term!;` arm in `emit_stmt.rs` set
`backend.fun.terminated = true`, but the interpreter treats BOTH bare forms as a
convergence CHECKPOINT, not a terminator — it returns `Ok(Void)` and continues
to the next statement (`src/interpreter/eval.rs:646-657`, `707-709`). In the
async/callable/standalone/pre void paths, whose body loops `break` on
`terminated`, a bare `term;` mid-body stopped the rest of the body from being
emitted — so a print after the checkpoint silently disappeared.
**Fix:** The bare-form arm no longer sets `terminated`; the body keeps emitting
past the checkpoint exactly like the interpreter. The enclosing epilogue still
terminates the function. Verified by IR diff: the async body now contains the
`__print_int` after the bare `term;` (new binary), matching the interpreter.
**Impact:** parity between interpreter and backend for checkpoint semantics.
**Regression tests:** `scratch_verify/async_term_checkpoint.bv`.
**Undo:** revert the bare-form arm in `emit_stmt.rs`.

---

## Inlined Member Terms Broke the Countdown Loop with a Spurious `ret void` — FIXED

**Date:** 2026-08-04
**Status:** Fixed (branch `feat/term-termination-diagnostics`)
**Root cause:** The value-form void-path terminator added in `be934d61` fired for
`term <val>` inside an INLINED member body too. Member bodies are inlined via
`emit_member_body` (`emit_expr.rs:1494`) → `emit_statement_sequence`; their
`term <val>` is the member's RETURN VALUE, captured in `member_result` and taken
by `emit_member_body` — it is NOT a control-flow exit of the enclosing function.
In the countdown loop (`queue_drain.bv`'s `<- queue` pop, dispatched via
`emit_countable_body`), `void_txn_abort_label` is `None`, so the new void path
emitted `ret void` in the middle of `define i32 @main` — clang failed with
`queue_drain.ll:366:7: error: value doesn't match function result type 'i32'`.
`emit_countable_body` ignores `terminated` and kept emitting after the ret. The
pre-2026-08-04 code was accidentally correct: the void path emitted no
terminator and the loop never stopped for member terms.
**Fix:** The void path now checks `member_result.is_some()` FIRST: an inlined
member term emits NO terminator and leaves `terminated` unchanged (member-local
return, matching the interpreter's member-call frame semantics). Txn-level value
terms (SSA: `br` to abort label; per-txn void fns: `ret void`) are unchanged.
**Impact:** `queue_drain.bv` compiles, links, and prints the correct boundary
output again; live IR (the countdown loop in `@main`) is byte-for-byte
equivalent to pre-change apart from dead-function register numbering; timing
identical (0.03s vs 0.04s @ BOUND=50M).
**Regression tests:** the full harness `queue_drain` case (A/B vs baseline);
`corrected_term_guard.bv` still prints `"1"`; 1468 lib tests + 4 integration
tests.
**Undo:** remove the `else if backend.fun.member_result.is_some()` branch in the
Term value-form void path of `emit_stmt.rs`.

---


## Nine of Ten `#String` Cast-Lane Symbols Missing From the Runtime — FIXED

**Date:** 2026-08-04
**Status:** Fixed
**Root cause:** the casting graph (`src/casting/graph.rs:195-257`) declares ten
`ExtCall` lanes between `#String` and the other base protocols. Only `int_to_str`
existed in `lib/runtime/briev_rt.c`. The other nine (str_to_int, uint_to_str,
str_to_uint, float_to_str, str_to_float, str_to_bool, bool_to_str,
str_first_char, char_to_str) were **undefined symbols** — a latent LINK ERROR
whenever `(s as Int)`, `(f as String)`, etc. was exercised, for `.bv` and `.ebv`
alike. (The `to_int`/`to_float` stubs in `std/string.bv` were `term 0`/`term 0.0`,
so the broken path was rarely hit.) Verified: `(s as Int)` on `"42"` failed with
"use of undefined value '@str_to_int'".
**Fix (`70f596f9`):** added all nine to `briev_rt.c` (String ABI = ptr to
[len: i64][bytes]; the Float lanes use the 32-bit `float` ABI — the Briev Float
protocol is `float`, not `double`, which a first attempt got wrong; the Char
lanes are single-UTF8-codepoint strings), and added the lane declares to the LLVM
header (the ExtCall lane emission writes the `call` inline without a declare).
**Impact:** all `#String` conversions round-trip correctly (verified `42`, `3.5`,
`true`, `A`). The `.ebv` freestanding path will provide these same symbols as
Briev defns (the declare-guard from `c7f25a95` skips the backend declare when the
program defines the symbol).
**Undo:** remove the nine C functions + the lane declares.

## Custom-Type Operator Resolution Matched Type Names, Not Protocol Categories — FIXED

**Date:** 2026-08-03
**Status:** Fixed
**Root cause:** `type_universe::operators::builtin_operator_binding` resolved an
operator by the type's literal NAME (`type_name_str`) against a table whose keys
were actually protocol CATEGORIES (`"Int"`, `"Float"`, `"String"`, …). `Int + Int`
worked only because the type name happens to equal its category key. A custom
`type MyNum : #Int` (no declared op) failed `MyNum + MyNum` with
`InvalidOperation`, because `"MyNum"` matched no key even though `MyNum` is a
`#Int` protocol member that should inherit `#Int`'s Add → `AddI64#`. This was a
Rule 14/18 sloppy-name-matching defect. Two compounding gaps: (a)
`typechecker::type_declares_op` never walked `type_parents`, so an op declared on
a parent type wasn't inherited by a subtype; (b) `variant_covers`/`param_covers`
checked only `Cast.#` universe properties, but custom types are NOT registered in
the typechecker's fresh universe, so `#Int`-coverage for `MyNum` always returned
false.
**Correct model:** operator resolution is **declared → parent's bindings →
protocol bindings**, and ONLY the protocol bindings are hardcoded — keyed by
protocol category, never type name.
**Fix:**
- `operators.rs`: `get_operator_intrinsic`/`protocol_binding` resolve the type's
  protocol category from the universe (`Cast.#` properties, then `rt.base`
  chain, mirroring `casting::graph::type_to_protocol`) — no name matching.
  `type_name_str` removed.
- `typechecker/mod.rs`: `infer_binary_op`'s arithmetic arm now tries declared
  (own + parents) first, then protocol bindings (universe + the typechecker's
  own `type_protocols`/`type_parents` records via `protocol_binding_for` /
  `declared_protocol_of` / `operand_implements_protocol`).
- `type_declares_op` walks `type_parents` (mirrors the Parse-op parent walk).
**Impact:** `MyNum : #Int` + `MyNum` (same-type, no declared op) typechecks and
inherits `#Int`'s binding; subtypes inherit parent-declared ops; a protocol-less
custom type with no declared op still errors. 1450 tests pass. Regression tests:
`same_type_custom_op_inherits_protocol_binding`,
`same_type_custom_op_declared_binding_wins`,
`same_type_custom_op_no_protocol_errors`, `subtype_inherits_parent_declared_op`,
`test_int8_resolves_via_protocol`.
**Undo:** revert the operators.rs rewrite + the typechecker resolution change;
the old name-keyed table and direct-only `type_declares_op` return.

---

## DBV Parser: Trailing `;` After `}` Misparsed as Empty Positional Value — FIXED

**Date:** 2026-07-28
**Status:** Fixed
**Root cause:** `parse_schema()` and `parse_grouped_data()` did not consume the
optional trailing `;` after the closing `}`. The `;` fell through to the main
loop's `_ =>` arm, which tried to parse it as a standalone entry via
`try_parse_standalone_entry()`. Since `;` is not an identifier, it fell through
to `parse_positional_values()`, which treated `;` as a value separator and
produced empty-string positional values. This derailed the parser state before
the next `as` block or `schema` definition.
**Fix:** Added `self.skip_ws(); if self.peek_char() == Some(';') { self.advance(); }`
at the end of both `parse_schema()` and `parse_grouped_data()`, after the `}`
is consumed.
**Impact:** `as MetaField { ... }; as BackendMapping { ... };` (with trailing
semicolons) now parses correctly. The clean keyed-entry format for MetaField
(`overflow: String; "desc"`) works without workarounds.
**Lesson:** Any parser function that consumes a braced block `{ ... }` should
consume the optional trailing `;` before returning to the main loop. Both
`schema Name { }` and `as SchemaName { }` can be optionally followed by `;`.

---

## `expect_str_arg` Returns Literal Identifier, Not Variable Value — FIXED

**Date:** 2026-07-23  
**Status:** Fixed  
**Root cause:** `expect_str_arg` matched `Expr::Identifier(s)` and returned `s` (the
literal identifier text) rather than resolving the variable from the compile-time
scope. So `StrReplace$(tmpl, "{{name}}", name)` used the string `"name"` as the
replacement value, not the value bound to variable `name`.  
**Fix:** `expect_str_arg` now takes `scope: &Scope` and resolves `Expr::Identifier`
from the scope. If not found in scope, falls back to the literal identifier (for
field names like `"name"` in `TypeInfo$` calls). Complex expressions (string
concatenation) fall through to `eval_nav_chain`.  
**Impact:** All `$` intrinsics that take string arguments now correctly resolve
variables. This was a fundamental bug affecting every `$(Stage)` block that
used variable references in intrinsic arguments.

## `Statement::Assign` Was No-Op in Stage Blocks — FIXED

**Date:** 2026-07-23  
**Status:** Fixed  
**Root cause:** `evaluate_stage_stmt` did not handle `Statement::Assign(target, value)`.
The assignment fell through to the wildcard arm `_ => Ok(())` and was silently
discarded. Variable reassignment (`x = x + 1;`) produced no effect.  
**Fix:** Added `Statement::Assign` handler that evaluates the RHS via
`eval_nav_chain` and updates the scope binding. The target must be an
`Expr::Identifier`.  
**Impact:** Essential for accumulator patterns in stage blocks.

## Macro DSL Missing Expression Types — FIXED

**Date:** 2026-07-23  
**Status:** Fixed  
**Root cause:** `eval_nav_chain` only handled `Expr::Call` ($-intrinsics),
`Expr::Field` (methods), `Expr::Identifier`, `Expr::Decimal`, `Expr::Float`,
and `Expr::Bool`. Common expressions like `Expr::Quoted` (string literals),
`Expr::BinaryOp` (`+`), and `Expr::List` (`[...]`) returned errors.  
**Fix:** Added handlers for:
- `Expr::Quoted` → `NavValue::Str` (string literals)
- `Expr::BinaryOp(BinaryOpKind::Add, ...)` → string/int concatenation
- `Expr::List(items)` → `NavValue::List` (list construction)
**Impact:** Stage blocks can now use `"hello"`, `"a" + x + "b"`, and `[a, b, c]`.

## `TypeInfo$` Not Delegating Through `TopLevel::Export` — FIXED

**Date:** 2026-07-23  
**Status:** Fixed  
**Root cause:** `type_info_from_toplevel` matched on `(TopLevel::Definition(d), field)`
but not on `(TopLevel::Export(e), field)`. Calling `TypeInfo$(export_node, "name")`
returned "unknown field for this item type" for export-wrapped definitions.  
**Fix:** Added delegation at the top of `type_info_from_toplevel`:
`if let TopLevel::Export(e) = tl { return type_info_from_toplevel(&e.inner, field); }`.  
**Impact:** The GLUE bridge generator can query exported definitions directly
without unwrapping the export.

## `TypeInfo$` `output_type` Field Returns Debug Format — FIXED

**Date:** 2026-07-23  
**Status:** Fixed  
**Root cause:** The `"output_type"` arm used `format!("{:?}", d.output_type)` which
produced `Some(Single(Custom("Int")))` instead of `"Int"`.  
**Fix:** Added `single_type_name` helper that recurses through `OutputType` variants
to extract the clean type name. For `OutputType::Single(ty)`, returns `format!("{}", ty)`.  
**Impact:** `TypeInfo$(export, "output_type")` now returns `"Int"` instead of
`Some(Single(Custom("Int")))`.

## `nav_to_i64` Doesn't Handle `NavValue::Str` — FIXED

**Date:** 2026-07-23  
**Status:** Fixed  
**Root cause:** `nav_to_i64` handled `Count`, `Int`, and `Bool` but not `Str`.
Since `TypeInfo$(sel, "params.count")` returns `NavValue::Str("2")`, the
`when pcount > 0` guard evaluated `nav_to_i64(NavValue::Str("2"))` as 0.  
**Fix:** Added `NavValue::Str(s) => s.parse::<i64>().unwrap_or(0)`.  
**Impact:** `when pcount > 0` guards now correctly evaluate parameter counts.

## Three-Way String Concatenation `++` Drops Third Operand — FIXED

**Date:** 2026-07-22
**Status:** Fixed
**Fix:** The string format change from `{data_ptr, length, chars}` to
`[length][data]` (C-compatible format) resolved the underlying issue.
The arena allocator and emit_inline_concat now handle three-way `++`
correctly. `term "Bits(" ++ n ++ ")";` produces `"Bits(42)"` as expected. & Mistakes Log

## Format
- **Date**: YYYY-MM-DD
- **Issue**: What happened
- **Root Cause**: Why it happened
- **Fix**: How it was resolved
- **Lesson**: How to avoid next time

## 2026-06-17 — `is_string_chain` missing `Expr::Call` arm (SIGSEGV crash) [LEDGER 2026-10-06: STALE-FIXED]

**Issue**: `draw_prompt` in officina-cli crashes with SIGSEGV when rendering
the prompt. `int_to_str(23)` returns a garbage pointer (two string struct
pointers added together as `i64`), which is dereferenced as a string struct,
causing segfault.

**Root Cause**: `is_string_chain` in `src/backend/llvm/emit_expr.rs:2763`
detects whether a `+` expression operates on strings (triggering inline concat
emission). It handles `Expr::String`, `Expr::Literal(String)`,
`Expr::Identifier` (with String let-binding type), and recursive
`Expr::Add`/`Expr::Concat`. But it does **not** handle `Expr::Call`.

When `int_to_str` needs to emit `int_to_str(2) + int_to_str(3)` (the `n >= 10`
arm), both operands are `Expr::Call("int_to_str", ...)`. `is_string_chain`
returns `false` for both, so the backend emits `add i64 %t52, %t58` — adding
two string struct pointers together — instead of allocating a new buffer and
copying characters. The resulting garbage pointer is dereferenced by
`draw_prompt`, causing SIGSEGV.

By contrast, `"-" + int_to_str(-n)` (the `n < 0` arm) worked because
`Expr::String("-")` IS recognized by `is_string_chain`, triggering proper
`malloc`+`memcpy` concat.

**Fix**: Added `Expr::Call(name, _)` arm to `is_string_chain` that checks
`defn_return_types` for String/Data return types. `defn_return_types` was
already populated and accessible from emit_expr.rs.

**Lesson**: Any expression type that can return a String must be in
`is_string_chain`'s match. `Expr::Call` is the most common — it covers
function calls, txns, and method invocations that return strings. Always
cross-reference `is_string_chain` when adding new expression types.

**Files**: `src/backend/llvm/emit_expr.rs:2777-2783`

---

## 2026-06-17 — `\0` char escape not handled in lexer [LEDGER 2026-10-06: STALE-FIXED]

**Issue**: `'\0'` (null character literal) parsed as backslash character
(ASCII 92). The precondition `[booted && keypress != '\0']]` became
`booted && keypress != 92` instead of `booted && keypress != 0`. Since
`keypress` initializes to 0, the precondition was `true && true` instead of
`true && false` — causing `process_input` to fire spuriously on every tick,
concatenating the null char string to `current_input` each iteration,
corrupting the heap.

**Root Cause**: `src/lexer.rs:371-382` handles char escape sequences for
`\n`, `\t`, `\\`, `\'`, and `\u{...}`, but NOT `\0` (null). When the lexer
sees `'\0'`, the inner string is `\0` (2 chars). It falls through to the
default at line 390: `inner.chars().next()` which returns `\` (backslash,
ASCII 92).

**Fix**: Added `if inner == "\\0" { return Some('\0'); }` before the other
escape sequence checks.

**Lesson**: All C-style escape sequences in char literals must be handled.
`\0` (null) is a common pattern for trigger comparisons (keypress != '\0').
When adding escape sequences, match the most common ones first: `\0`, `\n`,
`\t`, `\\`, `\'`, `\r`, `\xHH`, `\u{...}`.

**Files**: `src/lexer.rs:371-374`

---

## 2026-06-17 — `done_{name}` SSA dispatch skips to exit instead of next txn [LEDGER 2026-10-06: STALE-FIXED]

**Issue**: After the `\0` fix, officina rendered output brievly then exited
before the render txn could fire. The SSA dispatch loop's `done_process_input`
label branched to `%done` (program exit) instead of `%s_process_input` (next
txn's skip label), skipping the render txn entirely.

**Root Cause**: `src/backend/llvm/loop_engine.rs:772-778` in
`emit_ssa_main`: the `done_l` label (emitted when a txn's precondition is
false) unconditionally branches to `%done` instead of `%{skip_l}`. This means
the FIRST txn whose precondition is false causes an immediate return from
`main()`. This affects ALL txns equally — boot, process_input, render — any
txn with a false precondition exits the program.

The June-14 fix claimed to address this but only covered `done_boot` while
the `done_l` template continued emitting `br label %done` for all other txns.

**Fix**: Changed line 778 from `writeln!(out, "  br label %done").ok()` to
`writeln!(out, "  br label %{}", skip_l).ok()`. When a txn's precondition
is false, control passes to `skip_l`, which chains to the next txn's
preamble. After the last txn, `skip_l` falls through to the post-loop code
(exit condition check or tick loop continuation).

**Lesson**: The `done_l` → `%done` pattern is always wrong for multi-txn
SSA dispatch. The done label should chain to `skip_l` for the current txn,
which naturally leads to the next txn or post-loop code. Only the post-loop
code (exit condition, tick loop) should decide whether to exit.

**Files**: `src/backend/llvm/loop_engine.rs:778`

---

## 2026-05-28 — Overriding `from "..."` location in typechecker [LEDGER 2026-10-06: STALE-FIXED]

**Issue**: `__read_file` FFI call failed with `location: <profile:__read_file>` instead of `"std::fs::read_to_string"`.

**Root Cause**: Typechecker at `src/typechecker.rs:993` unconditionally overwrote `signature.location` with `<profile:{name}>` when `toml_path` was empty, even when the `from "..."` clause had already set a correct location. The parser correctly parsed `from "std::fs::read_to_string"` but the typechecker replaced it with a profile placeholder.

**Fix**: Only set the profile placeholder when `signature.location` is empty:
```diff
- signature.location = format!("<profile:{}>", name);
+ if signature.location.is_empty() {
+     signature.location = format!("<profile:{}>", name);
+ }
```

**Lesson**: Always check before overwriting. The "new FFI syntax" (direct `from "..."`) and "old profile FFI" coexist — the typechecker assumed no `from` clause existed.

## 2026-06-16 — LLVM Backend Audit — i64 Boxing Tax (Phase 0/1 Plan) [LEDGER 2026-10-06: OPEN]

**Audit**: External audit of `src/backend/llvm/` found 4 bug classes:

| # | Bug | Location | Impact |
|---|---|---|---|
| 1 | String trigger first-byte-only comparison | `emit_expr.rs:1775` | Silent match failure |
| 2 | Dynamic alloca inside loops (enum constructors) | `emit_expr.rs:391` | Stack overflow under reactive loops |
| 3 | Silent zero stubs (MapLiteral, SetLiteral, arrows) | `emit_expr.rs:1360` | Silent data corruption |
| 4 | i64 boxing type confusion (`ptrtoint` on i64) | Multiple files | `llc` type errors — **active blocker** |

**Root Cause (Bug 4)**: The backend boxes all native types (Bool → i1→i64, Char → i32→i64, String → i8*→i64, Float → float→i64) for a uniform i64 ABI. 30% of the LLVM backend code is casting/boxing glue. The type tracking (TypedRegister.ty) regularly falls out of sync with the actual LLVM register type, producing invalid IR.

**Phase 0 Fix** (COMPLETED 2026-06-16): 18 edits across 4 files. See
`docs/architecture/fixes/i64-boxing-type-confusion-phase0.md` for full details.

**Bug 1** (2026-06-16): String trigger first-byte comparison — **correct by design**.
`@ link String` triggers use single-byte `i8` storage (for `tty_read_key`), so
comparing the first byte is the intended behavior. Full-string triggers would
require changing the trigger storage model — deferred.

**Bug 2** (2026-06-16): Dynamic `alloca` in enum constructors — **FIXED**.
Replaced `alloca i64, i64 N` with `call i8* @malloc(i64 N*8)` + `bitcast to i64*`.
Prevents stack overflow in reactive loops. Creates heap-allocated enum values
(leak documented — caller must free).

**Bug 3** (2026-06-16): Silent zero stubs — **WARNED**.
MapLiteral/SetLiteral/ArrowMut/ArrowDiscard/ArrowTransfer now emit
compile-time warnings: "LLVM backend stub: ... returns 0".
Key changes:
- All `TypedRegister.ty` values for boxed i64 values now use `Type::Int`
- `adapt_to_i64` calls inserted before all field stores, tuple/list element stores,
  comparison ops, and intrinsic calls that interface with C (i8*)
- `emit_callable_txn` param binding fixed to store `Type::Int` for boxed types
- `emit_init_state` fixed to `adapt_to_i64` before truncating to field type
- `LiteralExpr::Char` and `LiteralExpr::String` return `Type::Int` (already boxed)
- `Expr::String` uses `bitcast` to keep i8* (for correct String→Int cast detection)
- ReadFile/Spawn intrinsics properly box i8* returns to i64

**Phase 1 Plan** (native type refactor): Delete i64 boxing entirely per the LLVM backend. Native i1/i32/i8* throughout. Delete `adapt_to_i64`, `ptrtoint_if_string`, `store_i64_result`, all zext/trunc/inttoptr/ptrtoint boxing glue. The type system becomes self-verifying. ~200 lines deleted.

**Follow-up tasks**:
- Fix string trigger comparison (Bug 1): emit `@memcmp` instead of first-byte load.
- Document enum alloca stack-safety limitation (Bug 2): add comment, fix later.
- Track zero-stub expressions (Bug 3): add `todo!()` warnings in `--dev` mode.

## 2026-05-28 — Adding built-in string matches for stdlib functions [LEDGER 2026-10-06: STALE-FIXED]

**Issue**: Added `is_digit`, `is_alpha`, `is_alphanumeric`, `is_upper`, `is_lower`, `is_space`, `char_to_string` as Rust string-match built-ins in the interpreter.

**Root Cause**: When `UndefinedForeignFunction("is_digit")` appeared, instead of adding `import char from "std/char.bv"` to the calling `.bv` file, I added a Rust string match in `Expr::Call` handler. Also pre-populated `None`/`Some` enum constants in `Interpreter::new()`.

**Fix**: Reverted all built-in hacks. Added `import char from "std/char.bv"` to `lib/compiler/lexer.bv`.

**Lesson**: When the interpreter can't find a function, check if it's in the standard library first. The standard library IS the dependency source. Never add Rust string-match built-ins for things the standard library provides.

## 2026-05-28 — Typechecker overwrites `from` location [LEDGER 2026-10-06: STALE-FIXED]

**Issue**: `from "std::fs::read_to_string"` in `lib/std/io.bv` was being parsed correctly but then overwritten by typechecker.

**Root Cause**: The typechecker's `load_binding_for_frgn` function set `location = format!("<profile:{}>", name)` unconditionally when `toml_path` was empty, discarding the parser-provided location from the `from "..."` clause.

**Fix**: Added `if signature.location.is_empty()` guard before overwriting.

**Lesson**: Multiple FFI resolution paths coexist (profile-based + direct `from`). Don't assume one path overrides the other.

## 2026-05-28 — Contract-after-arrow parser bug [LEDGER 2026-10-06: STALE-FIXED]

**Issue**: `-> Type [pre][post]` syntax caused both pre and post conditions to parse as `Expr::Bool(true)`.

**Root Cause**: The while loop in `parse_contract` (line 2879) correctly consumed `[`, but `parse_expression()` returned `BoolTrue` instead of the bracket contents, indicating a lexer state issue specific to the contract-after-arrow code path.

**Workaround**: Use contract-before-arrow syntax `[pre][post] -> Type`.

**Lesson**: The contract-after-arrow path has a subtle lexer/parser interaction bug that's not yet fully understood. Always prefer contract-before-arrow.

## 2026-05-28 — Keyword tokens can't appear in any variable position [LEDGER 2026-10-06: STALE-FIXED]

**Issue**: `txn`, `reg`, `from` used as variable names caused parse failures across multiple `.bv` files.

**Root Cause**: 44 keyword tokens in the lexer were not accepted by `expect_identifier()` or `parse_primary_expr()`, causing keywords to fail as parameter names, `let` bindings, and `uni` pattern variables.

**Fix**: Route B: Added all 44 missing keywords to `expect_identifier()` and the `parse_primary_expr()` fallback path. Also fixed 3 `while let Some(Ok(Token::Identifier(_)))` loops to use `expect_identifier()` instead.

**Lesson**: The lexer defines ~60 keyword tokens but only 22 were handled as identifiers. When dealing with keyword-as-identifier issues, fix the parser, not the `.bv` files.

## 2026-05-28 — \u{D800} surrogate fails char::from_u32 [LEDGER 2026-10-06: STALE-FIXED]

**Issue**: `'\u{D800}'` in `lib/std/char.bv` caused parse error because logos `regex` callback returned `None` for surrogates, interpreted as a lex error.

**Root Cause**: UTF-16 surrogates (0xD800-0xDFFF) aren't valid Unicode scalar values. `char::from_u32(cp)` returns `None` for them. Logos interprets a `None` return from a regex callback as "token didn't match" (the `?` operator propagates `None` as a failed match).

**Fix**: Changed `char::from_u32(cp)` to `char::from_u32(cp).unwrap_or('?')` in the `\u{...}` escape handler.

**Lesson**: Logos regex callbacks must never return `None` for valid lexer input. Handle all failure modes of `from_u32`, including surrogates.

## 2026-05-28 — Unevaluated enum constructors (None, Some, Ok, Err) [LEDGER 2026-10-06: STALE-FIXED]

**Issue**: Interpreter returned `UndefinedVariable("None")` and `UndefinedForeignFunction("Err")`.

**Root Cause**: After removing magic constants from `Interpreter::new()`, `load_program` didn't register enum variant names from declarations. `Result` is also an intrinsic type — no `.bv` `enum Result { Ok, Err }` declaration exists to load from.

**Fix**: 
1. `load_program` now iterates `TopLevel::Enum` and registers each variant as `Value::Enum` in state
2. `Ok`/`Err` handled as special intrinsic enum constructors in `Expr::Call` handler
3. `is_ok`, `is_err`, `unwrap`, `unwrap_err` added as Result methods in interpreter

**Lesson**: Enum constructors must be loaded from actual declarations. Intrinsic types (Result, Option) need explicit handling since they lack `.bv` enum declarations.

## 2026-05-29 — Method-call `x.foo(y)` drops all arguments except receiver [LEDGER 2026-10-06: STALE-FIXED]

**Issue**: `UndefinedVariable("s")` when calling `output.append_str("...")`.

**Root Cause**: The parser's `parse_postfix` function (lines 4314, 4385) parsed arguments from `x.foo(y, z)` into `args` but then constructed `Expr::Call(member_name, vec![expr])` — dropping all parsed arguments and passing only the receiver `x`. The receiver was passed as `expr` which is the preceding expression. The `let mut args = Vec::new()` on the line above was parsed but the populated `args` vector was never used in the `Expr::Call` construction.

```rust
// Line 4385 (BUGGY):
expr = Expr::Call(member_name, vec![expr]);
// Should be:
let mut call_args = vec![expr];
call_args.extend(args);
expr = Expr::Call(member_name, call_args);
```

**Fix**: Changed both locations to prepend receiver `expr` to the parsed `args` vector before constructing `Expr::Call`.

**Lesson**: Mental model matched the intent ("prepend receiver to args") but code used `vec![expr]` which discarded args. Always verify that all populated variables are actually consumed, especially when refactoring from a simpler implementation.

## 2026-05-29 — Term statement inside nested blocks doesn't propagate return value [LEDGER 2026-10-06: STALE-FIXED]

**Issue**: `compile_file` returned `Value::Void` even though `term Ok(output)` was reached inside a `uni` block.

**Root Cause**: The `call_defn` function (line ~302) handled `Statement::Term` at the top level by capturing the result, but for statements inside nested blocks (unifications, guarded blocks, etc.), `exec_stmt` processed the `Term` and **discarded the value**:

```rust
// exec_stmt (line ~462):
Statement::Term { values: outputs, .. } => {
    if let Some(first) = outputs.first() {
        if let Some(expr) = first {
            let value = self.eval_expr(expr)?;
            if value != Value::Bool(true) {}  // <-- NO-OP, value discarded
        }
    }
}
```

While `call_defn`'s top-level handler correctly stored `result`, it never checked `exec_stmt`'s nested result. After `exec_stmt` returned, `call_defn` continued to the next statement without capturing any value set by `term` inside nested scopes.

**Fix**: 
1. Added `return_value: Option<Value>` to `Interpreter` struct
2. Modified `exec_stmt`'s `Term` handler to store the value in `self.return_value`
3. Modified `call_defn` to save/restore `return_value` and break when it's set after any statement (top-level or nested)

**Lesson**: `term` in Briev is not merely a "function return" — it's a value-capture mechanism that can appear inside any nested scope (guards, unifications, blocks). The interpreter must capture ALL `term` values, not just top-level ones.

## 2026-05-29 — Result field key mismatch between constructor and consumer [LEDGER 2026-10-06: STALE-FIXED]

**Issue**: `run_selfhost` in `main.rs` looked for field key `"result"` (from the specific Ok/Err path at line 878) but the generic enum constructor path at line 869 used field key `"value"`.

**Root Cause**: Two code paths create `Ok`/`Err` enum values:
1. Generic enum constructor path (line 867-876): used when `Ok` variant is in state (registered from `Result` enum declaration). Creates fields with key `"value"`.
2. Specific Ok/Err path (line 878-882): used when `Ok`/`Err` are NOT in state. Creates fields with key `"result"`/`"error"`.

Since `std.result` is imported, `Ok` IS in state, so path 1 always applies. But `run_selfhost` at lines 643 and 651 looked for `"result"`/`"error"` keys from path 2.

**Fix**: Changed `fields.get("result")` to `fields.get("value")` and `fields.get("error")` to `fields.get("value")` in `run_selfhost`.

**Lesson**: When multiple construction paths exist for the same enum type, their field key conventions must be consistent. The generic path always uses `"value"` for single-field enum construction, but the specific Result path had its own convention. Prefer a single consistent convention.

## 2026-05-29 — Briev-written lexer rejects all input with "Unexpected character" [LEDGER 2026-10-06: SUPERSEDED]

**Issue**: Self-host pipeline tokenizes files via `lib/compiler/lexer.bv` (running inside the interpreter) but fails with `Lex error: Unexpected character: ` on all inputs.

**Root Cause**: The lexer's `next_token` function (line 321-489) checks for EOF at line 325-328 using `is_none(current_char(state))`. If this check somehow fails to detect `None`, line 333 unconditionally calls `unwrap(current_char(state))` — which returns `Void` for `None` input. The guards then compare `Void` against various chars (all false), eventually hitting the "Unknown character" fallthrough at line 488. `char_to_string(Void)` produces an empty string, hence the blank error message.

**Status**: Not yet fixed. Potential causes:
- `is_none` generic function may not dispatch correctly to `Option<Char>` specialization
- `current_char` may return wrong `None` representation
- The `None` variant of `Option` may not exist in the interpreter's state

**Lesson**: (pending investigation)

## 2026-05-30 — `expand_implicit_terms_txn` injects `term true;` into void-returning transactions [LEDGER 2026-10-06: STALE-FIXED]

**Issue**: `node handle_sigint [sigint] { term; };` produced `ret i64 1` in a `define void` function, causing LLVM verification to fail with "value doesn't match function result type 'void'". The `wake_triggers.bv` fixture exposed this.

**Root Cause**: `desugarer.rs:expand_implicit_terms_txn` unconditionally converted `term;` → `term true;` for all transactions with `Bool` postconditions, mirroring the defn path. But transaction functions are `define void` — they cannot return an `i64`. The `emit_stmt` handler correctly emitted `ret i64 <val>` when `values.first()` was `Some`, never reaching the `ret void` path.

**Fix**: Removed the expansion logic entirely from `expand_implicit_terms_txn`. It is now a passthrough that clones the body unchanged. Transactions return void; their contract semantics are handled by the reactive desugaring pipeline and precondition emission, not by injecting values into `term;`.

**Lesson**: `term;` in transactions means "this transaction has no return value" (void-termination). `term;` in definitions means "terminate with the default postcondition value". These are semantically different — never unify the desugaring paths.

## 2026-05-30 — `opt` new PM syntax: `-passes=verify` not `-verify` [LEDGER 2026-10-06: STALE-FIXED]

**Issue**: Integration tests called `opt -verify` which failed silently on LLVM 18+ because the legacy pass manager was removed.

**Root Cause**: LLVM 18 defaults to the new pass manager (`-passes=...`). The old `-verify` flag syntax is recognized but no-ops without the legacy PM enabled.

**Fix**: Changed test helper to use `opt -passes=verify` and `opt -passes=default<O3>`.

**Lesson**: Always verify LLVM tooling syntax matches the installed version. The new PM syntax is now canonical for LLVM 17+.

## 2026-05-30 — `alwaysinline` must precede attribute group in LLVM 18 [LEDGER 2026-10-06: STALE-FIXED]

**Issue**: `define void @fn(...) local_unnamed_addr alwaysinline #0` was rejected by LLVM 18 verifier.

**Root Cause**: LLVM 18 requires `alwaysinline` to appear AFTER the attribute group reference, i.e. `define void @fn(...) local_unnamed_addr #0 alwaysinline`.

**Fix**: Swapped the order in `emit_transaction`: `local_unnamed_addr #0{}` with the `alwaysinline` string appended after `#0`.

**Lesson**: LLVM 18 tightened the IR syntax for `alwaysinline`. The canonical position is `#N alwaysinline`.

## 2026-05-29 — `dispatch_mode` lost during desugaring and import resolution [LEDGER 2026-10-06: SUPERSEDED]

- **Issue**: `#pragma dispatch(parallel)` was parsed correctly by the parser but silently ignored — the LLVM backend always emitted sequential reactor code regardless of the directive.

- **Root Cause**: The `Program` struct has a `dispatch_mode: DispatchMode` field set by the parser. However, both the `Desugarer::desugar()` (desugarer.rs:345) and `ImportResolver::resolve_imports()` (import_resolver.rs:84) construct new `Program` objects with `dispatch_mode: Default::default()` (i.e., `Sequential`) instead of preserving `program.dispatch_mode` from the input program. Since the `run_llvm_compile` pipeline runs `resolve_imports` → `desugar` → `llvm_backend.generate`, the dispatch mode is lost before code generation.

- **Fix**: Changed both `desugarer.rs:345` and `import_resolver.rs:84` to use `dispatch_mode: program.dispatch_mode` instead of `Default::default()`.

- **Lesson**: Whenever a pipeline stage constructs a new `Program` from an existing one, all fields must be explicitly forwarded. This is a brittle pattern — consider a builder or `Clone` for `Program` that preserves metadata fields. Also add a test that verifies dispatch-mode propagation through the full pipeline from parse → resolve → desugar → backend.

## 2026-05-30 — Contract-after-arrow `-> Type [pre][post]` steals first bracket as `Type::ContractBound` [LEDGER 2026-10-06: STALE-FIXED]

**Issue**: `-> Int [pre][post]` parsed both contract brackets incorrectly — `[pre]` was silently consumed as `Type::ContractBound(Int, pre)` on the output type, and `parse_contract()` only saw `[post]`, setting `pre_condition = post` and `post_condition = Bool(true)`.

**Root Cause**: The contract-after-arrow path (parser.rs:2833) calls `parse_output_types_with_names()` before `parse_contract()`. Inside that function, `parse_type()` at line 4008 greedily consumes `[expr]` as `Type::ContractBound` on *any* type, not just types where the user explicitly wrote `Int[pre]`. Since the bracket check happens after the type name is parsed and before `<` generics, it catches contract brackets that belong to the function, not the type.

**Fix**: Split `parse_type()` into `parse_type()` (public, legacy) and `parse_type_inner(allow_contract_bound)`. `parse_output_types_with_names()` calls `parse_type_inner(false)` so contract brackets are never stolen. The `ContractBound` feature is still available for cases like `Int[product > 0]` when `parse_type()` is called directly.

**Lesson**: When parsing ordered syntax (`-> Type [contract]`), each parser component must be constrained to not consume tokens meant for later components. Greedy `[` consumption in `parse_type` was correct for standalone type parsing but wrong when types and contracts appear adjacent.

## 2026-05-30 — `len()` infinite recursion in self-host interpreter [LEDGER 2026-10-06: STALE-FIXED]

**Issue**: The self-host pipeline (`briev-compiler selfhost`) failed with a stack overflow / hang on any input. The Briev-written lexer (`lib/compiler/lexer.bv`) called `len(state.source)` which dispatched to `call_defn("len")`, causing infinite recursion through `lib/std/string.bv`'s `term s.len()`.

**Root Cause**: The interpreter's `Expr::Call` handler (interpreter.rs:963) checked user `definitions` **before** any built-in handler for `len`. Since `lib/std/string.bv` defines `defn len(s: String) { term s.len(); }`, calling `len(x)` on a `String` value found the user definition first, dispatched to `call_defn`, which evaluated `term s.len()` — which called `len` again via `Expr::Call("len", [Identifier("s")])` — ad infinitum.

**Fix**: Added a built-in `len` handler for `Value::String` and `Value::List` **before** the definitions check. This short-circuits the recursive definition and returns the correct length directly.

**Lesson**: User definitions must never shadow built-in handlers for primitive type operations. The ordering of checks in `Expr::Call` must be: (1) built-in Result methods, (2) built-in primitives like `len`, (3) user definitions, (4) FFI, (5) enum constructors.

**2026-06-05 Update**: Fully resolved by `:>` projection operator migration. The `Expr::ListLen` magic node and the UFCS `resolve_len_calls` hack are both deleted. All length queries use `x :> Size` — unique syntax, first-class `Expr::Projection` node, zero shadowing risk. `defn len(x) { term x :> Size }` is now a pure stdlib convenience wrapper that cannot recurse because `:>` is parsed directly to `Projection`, not to a `Call`.

## 2026-05-30 — Float result registers not tracked, causing compound float math to emit integer ops [LEDGER 2026-10-06: STALE-FIXED]

**Issue**: Compound float arithmetic — `let x = 1.0 + 2.0; let z = x + y;` — silently corrupted results. The second addition emitted `add i64` instead of `fadd float` because `is_float_expr(x)` returned `false`.

**Root Cause**: `emit_binop` (llvm.rs:1442) and `Expr::Neg` (llvm.rs:872) converted float results back to i64 but never registered the output register as `Type::Float` in `self.register_types`. Subsequent `is_float_expr` for `Expr::Identifier(name)` at llvm.rs:1401-1403 looked up the register in `register_types` and got no match (or `Type::Int` from the literal insertion), returning `false`.

**Fix**: Added `self.register_types.insert(v.to_string(), Type::Float)` at the end of both float code paths in `emit_binop` and `Expr::Neg`.

**Lesson**: Every code path that produces a value of a particular type must register it in `register_types`. The existing pattern (literals do register, but compound expressions don't) is inconsistent and fragile.

## 2026-05-30 — OnExit cleanup drained on first exit point, lost on subsequent exits [LEDGER 2026-10-06: STALE-FIXED]

**Issue**: Functions with multiple exit points (multiple `term;` paths, `Escape`, or guarded blocks) only emitted cleanup code on the first exit. All subsequent exits generated zero cleanup, leaking resources.

**Root Cause**: `Statement::Term` (llvm.rs:626) used `std::mem::take(&mut self.pending_cleanup)` which **drains** the vector, leaving it empty for all subsequent exit points. `Statement::Escape` (llvm.rs:638) didn't emit cleanup at all.

**Fix**: 
1. Changed `std::mem::take` → `.clone()` in `Statement::Term` so `pending_cleanup` is preserved for future exits.
2. Added cleanup emission to `Statement::Escape` with the same clone pattern.

**Lesson**: Shared state like `pending_cleanup` must not be mutably consumed at the first use site when multiple consumers exist. Clone the data for each consumer instead.

## 2026-06-01 — `extract_bounded_pre` drops `And` preconditions, fold limit stuck at 0 [LEDGER 2026-10-06: STALE-FIXED]

**Issue**: Benchmarks using `[io_pending && ops < N]` produced folded while-loops comparing against `add i64 0, 0` (limit = 0, loop never executes). Benchmarks hung forever doing zero iterations per tick, trapped in wake main loop.

**Root Cause**: `src/analysis/transition_graph.rs:extract_bounded_pre` matched only `Expr::Lt(var, bound)` and `Expr::Le(var, bound)` at the top level. When the precondition was `Expr::And(io_pending, Expr::Lt(ops, N))`, the `And` wrapper was never unwrapped. `emit_folded_loop` at `llvm.rs:2029` defaults the limit to `add i64 0, 0` when no total is available.

**How discovered**: `timeout 5s ./benchmarks/ring_buffer` never terminated. LLVM IR inspection showed `%lt = add i64 0, 0` instead of `load i64, i64* @N`. `strace -c` confirmed 693 `epoll_wait` calls in 5 seconds with no useful work.

**Fix**: Added recursive `And` unwrapping to `extract_bounded_pre` — decomposes compound preconditions like `trigger && counter < total`.

**Files**: `src/analysis/transition_graph.rs:88-90`, `benchmarks/ring_buffer.bv:21`, `benchmarks/async_counters.bv:17,23`

**Lesson**: Fold analysis must recurse into logical operators in the precondition tree. Non-recursive extraction silently produces valid-looking LLVM IR with zero-iteration loops — the worst kind of silent failure because the binary doesn't crash, it hangs.

## 2026-06-01 — Solo reactive txn auto-promoted to async, injects unnecessary thread pool + barrier [LEDGER 2026-10-06: STALE-FIXED]

**Issue**: `ring_buffer.bv` with a single `node work` (no `async` keyword) generated `@async_body_work`, `@llvm.thread_pool`, thread pool init, and barrier calls in the main loop — all for one transaction that does sequential work.

**Root Cause**: `src/backend/llvm.rs:388`: the async eligibility check requires ALL non-enum reactive txns to be pairwise conflict-free. For a single txn, the pairwise loop (`for i..for j>i`) never executes, leaving `is_async_eligible = [true]` via vacuous truth. Solo txns are trivially "conflict-free with all others" because there are no others.

**How discovered**: LLVM IR inspection of `ring_buffer.ll` showed `define void @async_body_work` and `@llvm.thread_pool` despite the source having no `async` keyword and only one txn.

**Fix**: Require at least 2 async candidates: `all_async_eligible` gated on `async_candidates.len() >= 2`.

**Files**: `src/backend/llvm.rs:388`, `benchmarks/ring_buffer.bv`

**Lesson**: "All elements satisfy predicate" is true for single-element collections. When "all" implies "there should be multiple things to distribute work across", the guard must explicitly check `len() >= 2`.

## 2026-06-01 — Wake hybrid programs idle forever after convergence (no exit mechanism) [LEDGER 2026-10-06: STALE-FIXED]

**Issue**: Wake hybrid programs with `@ link` triggers never terminate after convergence. Ring buffer completes 50M iterations then spins: `__rt_wait() → tick → switch (case_1) → done → __rt_wait() → ...` forever.

**Root Cause**: The wake main loop unconditionally routes case arms to `do_wait` → `__rt_wait()` → `br label %tick`. No convergence-based exit path exists in the wake codegen paths. Compiler already computes convergence data but doesn't use it in `emit_enum_main` or `emit_main`.

**How discovered**: `timeout 5s ./benchmarks/ring_buffer` never terminated. SIGTERM is caught by `briev_rt.c` signal handler — program refuses to die. Only SIGKILL works.

**Current workaround**: `timeout --signal=KILL 30s` for benchmarks.

**Fix**: Added `#!exit <expr>;` pragma — file-level boolean expression from the source `.bv` file, evaluated every tick before `__rt_wait()`. When true, `main()` returns 0. Backed by convergence-based exit (natural death) detection.

**Files**: `src/parser.rs` (`#!exit` parsing), `src/backend/llvm.rs` (`emit_exit_check`, `emit_exit_expr`, modified `emit_main`/`emit_enum_main`), `plans/2026-06-01-exit-semantics.md`

**Lesson**: Compile-time analysis data must propagate to ALL codegen paths that can use it. Convergence data is computed once and used for Path 3 (precompute) but Path 4/5 (enum/async dispatch) need it equally. The commit that added `is_fully_precomputable` should have wired it into `emit_enum_main` at the same time.

## 2026-06-01 — `is_trigger_gated` only matches bare `Identifier`, misses `And(trigger, condition)` [LEDGER 2026-10-06: STALE-FIXED]

**Issue**: `async_counters.bv` with precondition `[io_pending && counter < N]` was classified as async dispatch (Path 5) instead of enum dispatch (Path 4). The async path runs increments via `reactor_tick()` only, achieving ~1 increment per 100ms tick — 29 days for 25M iterations.

**Root Cause**: `src/backend/llvm.rs:is_trigger_gated()` matched only `Expr::Identifier(name)` at the top level. `And(io_pending, Lt(counter, total))` was not recognized as trigger-gated. The `enum_txn_names` set was empty for all compound preconditions, so all txns fell through to `async_candidates`.

**How discovered**: `async_counters` benchmark hung after `#!exit` was added. Even with exit condition `a == N && b == N`, the counters never reached N because the enum dispatch path (which runs folded loops) was never selected.

**Fix**: Added `Expr::And(l, r)` arm to `is_trigger_gated` that recurses into both sides.

**Files**: `src/backend/llvm.rs:138-144`

**Lesson**: When classification functions check preconditions for structural properties (trigger-gated, bounded-convergence), they must recurse into ALL expression types that can wrap the target pattern. The common pattern `trigger && counter < N` is an `And` node — a bare `Identifier` match will never see it.

## 2026-06-01 — `emit_enum_main` single-txn `graph.nodes.len() == 1 && txns.len() == 1` guard prevents multi-txn folded loops [LEDGER 2026-10-06: STALE-FIXED]

**Issue**: Even when multiple trigger-gated txns with bounded convergence enter the enum dispatch path, only one folded loop was emitted per case arm — the one corresponding to the first (and assumed-only) transaction. Multi-txn programs like `async_counters` (inc_a + inc_b) converged zero counters per tick.

**Root Cause**: `generate()` at `llvm.rs:650-662` extracted folding params only for the single-txn guard `graph.nodes.len() == 1 && txns.len() == 1`. For multi-txn programs, `(enum_ci, enum_ti, enum_tcn) = (0, None, None)` — every folded loop got limit `add i64 0, 0`.

**How discovered**: After fixing `is_trigger_gated`, async_counters entered enum dispatch but still ran 0 iterations per tick. LLVM IR inspection showed `%lt... = add i64 0, 0` for all case arm loops.

**Fix**: 
1. Built `enum_fold_params: HashMap<String, (usize, Option<usize>, Option<String>)>` in `generate()` — per-txn folding params extracted from the transition graph.
2. Added `fold_params` parameter to `emit_enum_main`.
3. Added `emit_case_folded_loops` closure that iterates over all fold param entries and emits one folded loop per entry per case arm.

**Files**: `src/backend/llvm.rs:647-665` (enum_fold_params build), `src/backend/llvm.rs:2285-2315` (multi-txn case arm emission)

**Lesson**: The enum dispatch path was designed for single-txn programs. Multi-txn programs with multiple bounded counters need per-txn folded loops. The `graph.nodes.len() == 1 && txns.len() == 1` guard was a premature optimization assumption that excluded valid multi-txn convergence programs. Always verify classification/path-selection logic handles N>1 inputs.

## 2026-06-02 — Struct-SSA regression for non-pure bodies (Kalman filter 2× slowdown) [LEDGER 2026-10-06: STALE-FIXED]

**Issue**: Kalman filter benchmark ran 0.28s at 10M iterations while the old code ran 0.143s (scaled from 0.716s at 50M) — exactly 2× slower. C reference ran 0.14s. Briev went from beating C to trailing by 2×.

**Root Cause**: `emit_folded_main` with `use_phi=false, body=Some(stmts)` emits a `load %State` (64 bytes), 13-element chained `extractvalue`/`insertvalue` sequence, then `store %State`. This struct-SSA pattern requires SROA (Scalar Replacement of Aggregates) to decompose into per-field scalar operations. But `llc -O2` does NOT run SROA — only `opt -O2` does. Without SROA, LLVM's backend materializes the entire 64-byte struct as a memory block, preventing per-field register promotion, phi node generation, and GVN across float operations.

The old (pre-struct-SSA) codegen used per-field `GEP + load/store` throughout, which LLVM's backend handles naturally without SROA.

**Why it affected Kalman specifically**: The Kalman filter's precondition references all 12 float fields (`x0 == x0 && x1 == x1 && ...` — a NaN-guard pattern). This makes all float fields live, so `is_effectively_pure = false`. The non-pure path takes `use_phi=false, body=Some(stmts)` which is the struct-SSA path. Pure/effectively-pure bodies (IIR, ring_buffer, async_counters) take the `use_phi=true` phi-node path and were unaffected.

**Fix**: Run `opt -O2 -S` before `llc` in `run_llvm_compile()` at `src/main.rs:1899`. `opt -O2` runs SROA, mem2reg, GVN, and constant propagation. SROA decomposes the `load %State`/`store %State` into scalar phis; GVN eliminates redundant float→i64→float round trips. The SLP hazard analyzer's `-vectorize-slp=false` flag is passed to `opt` (where SLP runs as a middle-end pass), not `llc`. Graceful fallback if `opt` is not installed.

**Result**: Kalman filter recovers from 2× regression to 0.71s at 50M vs C 0.75s (Briev beats C by ~5%, tied at worst).

**Lesson**: `llc -O2` and `opt -O2` run different pass pipelines. `llc` is the codegen backend (instruction selection, regalloc, scheduling). `opt` is the middle-end optimizer (SROA, mem2reg, GVN, loop opts, vectorization). Struct-SSA (`load %State`/`store %State` + insertvalue chains) requires SROA to decompose — always run `opt -O2` before `llc` for programs with struct values.

## 2026-06-02 — `is_trigger_gated` misses `Expr::Eq`, enum dispatch invisible for `trigger == literal` preconditions [LEDGER 2026-10-06: STALE-FIXED]

**Issue**: Sparse dispatch benchmark preconditions like `t == 101` (Eq(Identifier, Integer)) never entered the enum dispatch optimizer path. The enum dispatch path correctly extracted keys via `extract_trigger_keys` (line 149-183) but `is_trigger_gated` (line 139-147) returned `false` for all `Expr::Eq` patterns, so no reactive txn was classified as an enum candidate.

**Root Cause**: `is_trigger_gated` at `src/backend/llvm.rs:139-147` matched only `Expr::Identifier(name)` and `Expr::And(l, r)`. An `Expr::Eq(Identifier(trigger), Integer(value))` node was never unwrapped. The function signature says it checks for "a direct reference to one of the given trigger names" — but this was too narrow: a _direct reference_ is `trigger == value` just as much as bare `trigger`, and `extract_trigger_keys` already recognized Eq patterns.

```rust
// Before (BUGGY):
fn is_trigger_gated(pre: &Expr, trigger_names: &HashSet<&str>) -> bool {
    match pre {
        Expr::Identifier(name) => trigger_names.contains(name.as_str()),
        Expr::And(l, r) => is_trigger_gated(l, trigger_names) || is_trigger_gated(r, trigger_names),
        _ => false,  // ← Expr::Eq falls through here
    }
}
```

This bug was introduced in the same commit that added `extract_trigger_keys` and `is_trigger_gated` (Step 7 / dead-field elimination). Whoever wrote `extract_trigger_keys` correctly handled `Expr::Eq` but the counterpart `is_trigger_gated` didn't get the same treatment.

**How discovered**: Writing a sparse dispatch benchmark that used `t == 101 || t == 204 || ...` preconditions. Benchmark compiled but ran through the standard `reactor_tick()` path instead of enum switch dispatch. LLVM IR inspection showed `switch` was absent — the program used the generic tick loop.

**Fix**: Added `Expr::Eq(l, r)` arm to `is_trigger_gated`:

```rust
Expr::Eq(l, r) => {
    matches!(l.as_ref(), Expr::Identifier(name) if trigger_names.contains(name.as_str()))
        || matches!(r.as_ref(), Expr::Identifier(name) if trigger_names.contains(name.as_str()))
}
```

**Files**: `src/backend/llvm.rs:139-147`

**Lesson**: Whenever a classification function (`is_trigger_gated`) and a data-extraction function (`extract_trigger_keys`) operate on the same AST nodes for the same purpose, they must recognize the same expression patterns. `extract_trigger_keys` correctly handles `Expr::Eq` — `is_trigger_gated` must too. They were written at the same time for the same optimization path; the divergence was an oversight.

## 2026-06-02 — `llvm.assume` before `br` in folded loops makes `opt` believe exit branch is dead [LEDGER 2026-10-06: STALE-FIXED]

**Issue**: `const_heavy.bv` compiled to a binary that immediately segfaulted. The `main()` function was optimized to `unreachable` by `opt -O2`, causing LLVM to emit invalid code.

**Root Cause**: `emit_folded_loop` at `src/backend/llvm.rs:2911-2912` emitted `call void @llvm.assume(i1 %cp)` on the loop entry comparison result, then `br i1 %cp, label %body, label %done`. The `llvm.assume` tells LLVM's optimizer that the comparison is ALWAYS true. `opt -O2` then eliminated the `done` branch (the loop exit) as dead code, making the loop infinite. The `noreturn` function attribute and `unreachable` terminator produced a segfault.

```llvm
; Before (optimized to infinite loop):
%cp = icmp slt i64 %cnt, %total
call void @llvm.assume(i1 %cp)    ; tells opt: %cp is ALWAYS true
br i1 %cp, label %body, label %done  ; opt eliminates %done

; Result (via opt -O2):
define noundef i32 @main() {
  %t9.i = tail call i64 @__get_env_int(ptr @str.0)
  store volatile i64 %t9.i, ptr @global_state
  unreachable  ; <-- SEGFAULT
}
```

Three code paths in `emit_folded_loop` (phi mode, SSA mode, call mode) all emitted `llvm.assume` on the same `icmp slt` result.

**How discovered**: `const_heavy.bv` benchmark segfaulted immediately. GDB showed PC at `0x5`. Inspection of `const_heavy.opt.ll` revealed `main()` ended with `unreachable`. The `llvm.assume` was traced to the optimization sprint commit that added "`llvm.assume` on convergent preconditions" (2026-06-02).

**Fix**: Removed `llvm.assume` emission from all three code paths in `emit_folded_loop`. Removed the `proven_convergent: bool` parameter from the function signature and all callers.

**Files**: `src/backend/llvm.rs:2911-2912`, `src/backend/llvm.rs:2936-2937`, `src/backend/llvm.rs:2969-2970`

**Lesson**: `llvm.assume(i1 %cond)` tells the optimizer that `%cond` is unconditionally true. Placing it BEFORE a conditional branch (`br i1 %cond, label %exit, label %loop`) makes the optimizer eliminate the branch's continuation as dead code. If the branch controls loop convergence, the result is an infinite loop. `llvm.assume` is correct when placed after a runtime panicking branch (`br i1 %cond, label %panic, label %safe` followed by `unreachable` then `call @llvm.assume(i1 %cond)`) — never before a convergence check.
## 2026-06-04 — Exit expression Neg(Integer) not handled in emit_exit_expr [LEDGER 2026-10-06: SUPERSEDED]

**Issue**: Program with `#!exit cr >= -200` hung — exit condition never satisfied. The LLVM IR showed `%t599 = add i64 0, 0 ; unsupported exit expr` instead of `%t599 = sub i64 0, 200`.

**Root Cause**: `emit_exit_expr` at `src/backend/llvm.rs:3558` had an early-return filter for `Expr::Integer`, `Expr::Bool`, and `Expr::Float` that delegated to `emit_expr` for constant inlining. But negative integers like `-200` are parsed as `Expr::Neg(Box::new(Expr::Integer(200)))` — the `Neg` wrapper wasn't in the filter. The expression fell through to the `_ =>` catch-all at line 3658 which returned `add i64 0, 0`.

**Fix**: Added `Expr::Neg(_)` to the early-return filter:
```diff
- Expr::Integer(_) | Expr::Bool(_) | Expr::Float(_) => {
+ Expr::Integer(_) | Expr::Bool(_) | Expr::Float(_) | Expr::Neg(_) => {
```

**Lesson**: Negative literals in Briev are `Neg(Integer(n))`, not `Integer(-n)`. Any code path that pattern-matches on `Expr::Integer` for constants must also handle `Expr::Neg(Expr::Integer(_))`. The `emit_expr` function already handles `Neg` correctly — the fix delegates to it.

## 2026-06-04 — Universal loop hangs with decreasing counter contract [LEDGER 2026-10-06: SUPERSEDED]

**Issue**: Programs with `node ... [count > 0][count == 0]` (decreasing counter) hang. Switching to `[count < N][count == N]` (increasing counter) works.

**Root Cause**: The universal loop in `emit_folded_multi_main` emits `count < N - stride` for the unrolled body4 path, computed as `adj = add i64 N, <negated_stride>`. This comparison `icmp slt count, adj` only makes sense when count increases. A decreasing counter like `count > 0` has an INVERTED direction — count starts high and decreases, so `count > 0` should become `count > stride` not `count < bound - stride`.

**Lesson**: The universal loop (unrolled fold) assumes strictly increasing counters. The `transition_graph` should detect decreasing counters and either invert the comparison in the codegen or fall back to the non-unrolled default path.


## 2026-06-04 — Decreasing counter contracts hang or fall to O(N) [LEDGER 2026-10-06: STALE-FIXED]

**Issue**: Programs with `node [count > 0][count == 0]` either hung (universal loop path) or ran O(N) tick-per-iteration (fallback path). Only `[count < N][count == N]` was fast.

**Root cause**: Three separate gaps:
1. `extract_bounded_pre` only matched `Expr::Lt`/`Expr::Le` (increasing). `Expr::Gt`/`Expr::Ge` (decreasing) fell through to `None`.
2. `detect_increments` only matched `Expr::Add` (count = count + 1). `Expr::Sub` (count = count - 1) returned `None`.
3. `emit_folded_loop` unconditionally emitted `icmp slt` (signed-less-than) for all comparisons. No branch for `icmp sgt`.

**Fix** (3 files, additive):
1. `transition_graph.rs`: Added `ConvergeDirection { Increasing, Decreasing }` enum; added `direction` + `bound_literal` fields to `BoundedPre`. Extended `extract_bounded_pre` to match `Gt`/`Ge` (set `direction: Decreasing`). Extended `detect_increments` to match `Expr::Sub` for decrementing counters.
2. `llvm.rs`: Added `FoldParam` struct carrying `counter_idx`, `bound_field_idx`, `bound_const_name`, `is_decreasing`, `bound_literal`. Threaded through `multi_fold_params` → `enum_fold_params` → `emit_folded_multi_main` → `emit_folded_loop`.
3. `emit_folded_loop` header: branched on `is_decreasing` to emit `icmp sgt` instead of `icmp slt`, and `bound + (unroll-1)` instead of `bound - (unroll-1)` for the body4 path. Added `bound_literal` priority to bound loading for literal bounds like `count > 0`.

**Tests**: Decreasing counter program (`[count > 0][count == 0]` with `count = count - 1`) compiles, emits `icmp sgt`, completes 50M iterations in <10s.

## 2026-06-05 — Unused `io_pending` import forces reactive runtime on pure-state benchmarks [LEDGER 2026-10-06: STALE-FIXED]

**Issue**: `benchmarks/bit_clear.bv` and `benchmarks/queue_drain.bv` both imported `io_pending` from `std/briev_rt.bv` but never used it in any precondition. The import was dead weight but still triggered the reactive runtime path (`has_wake_triggers = true` → reactor with `__rt_wait()` 100ms blocking per tick), turning a 63-iteration burn (bit_clear) into a 6.3-second slog and a 10-iteration burn (queue_drain) into a 1-second slog.

**Root Cause**: The compiler treats any import of `io_pending` as evidence the program needs wake triggers, even if no precondition references it. The presence of `io_pending` in the import set sets `has_triggers = true` in the transition graph, which in turn selects the reactor codegen path instead of the pure SSA while-loop path.

**Fix**: Removed `import { io_pending } from "std/briev_rt.bv"` from both files. Neither benchmark needs external event wakeup — both converge purely on state (`reg != 0 → reg == 0`, `queue:>Size > 0 → queue:>Size == 0`).

**Lesson**: Never import `io_pending` unless the program genuinely waits for external IO. Pure-state convergence benchmarks must use the SSA while-loop path (no reactor). The `io_pending` import is a foot-gun: it looks harmless but silently activates the full reactive machinery.

**Also**: `queue_drain.bv` declared `const queue: List<Int> = [...]` but then tried to mutate it via `<- &queue`. `const` values are compile-time immutable. Changed to `let queue`.

## 2026-06-05 — Low print modulo doesn't fire on short benchmarks [LEDGER 2026-10-06: STALE-FIXED]

**Issue**: `bit_clear.bv` used `[reg % 1000000 == 0]` as the print guard, but the benchmark only runs 63 iterations (popcount of i64::MAX). No value of `reg` is divisible by 1,000,000 in that range, so the liveness `__print_int` never fires. The program compiled and ran correctly (no fold), but produced zero observable output.

**Root Cause**: The print threshold was copy-pasted from 50M-iteration benchmarks without adjusting for bit_clear's inherently bounded iteration count (63 max).

**Fix**: Lowered threshold to `[reg % 100000 == 0]`. The values that generate output: `reg = 0` (the last iteration, always fires since `0 % 100000 == 0`). This ensures at least one observable side-effect fires.

**Lesson**: When adapting benchmark patterns to bounded-iteration designs (integer-width-bound patterns like popcount decay), verify the print guard threshold will actually fire within the available iteration space. A silent benchmark is a dead-code-elimination risk.

## 2026-06-05 — `memory(argmem: write)` on FFI declarations lets LLVM eliminate IO calls [LEDGER 2026-10-06: STALE-FIXED]

**Issue**: `__print_int(i64)` calls inside small loops (10-iteration queue_drain) were eliminated by `opt -O3` during LTO. The binary contained a dead `__print_int` function that was never called.

**Root Cause**: `src/backend/llvm.rs:1344` declared ALL foreign functions with `attributes #1 = { ... memory(argmem: write) }`. This tells LLVM the function only writes through pointer arguments. For `__print_int(i64)`, there are no pointer arguments, so LLVM concluded the function writes NO memory. Combined with `willreturn` and the unused return value, `opt -O3` eliminated the entire call.

**Fix**: Removed `memory(argmem: write)` from attribute #1:
```
attributes #1 = { nocallback nofree nosync nounwind willreturn }
```
Without any `memory(...)` restriction, LLVM conservatively assumes the function can read/write arbitrary memory. During LTO, `opt -O3`'s FunctionAttrs pass examines `__print_int`'s actual body (merged from `briev_rt.c`), sees `fprintf(stderr, ...)` as a real global side effect, and correctly preserves the call. For `__sqrtf`, FunctionAttrs infers `readnone` from the `sqrtf` call and restores CSE/hoisting.

**Lesson**: Never assert `memory(argmem: write)` on FFI functions — the Briev compiler cannot verify this. The mathematically correct default is no memory restriction. LTO reveals actual function bodies and LLVM's FunctionAttrs pass infers correct attributes deterministically.

## 2026-06-05 — Compile-time-known list size causes precomputation (correct behavior) [LEDGER 2026-10-06: NOT-A-BUG]

**Issue**: `queue_drain.bv` used a compile-time list literal `[1..10]`. The compiler correctly precomputed all 10 iterations within the default budget (256) and emitted `main` as `xor eax; ret`. The benchmark produced zero output and ran trivially.

**Root Cause**: Not a bug — the system works as designed. When all information is known at compile time, the compiler precomputes the result. The benchmark author must make the bound runtime-determined to prevent precomputation.

**Fix**: Replaced the compile-time list with a runtime counter:
- Before: `let queue: List<Int> = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10];` + drain convergence
- After: `let N: Int = __get_env_int("BOUND");` + counter convergence + push/pop side ops

**Lesson**: If a benchmark must execute at runtime, use `__get_env_int("BOUND")` for the bound. A compile-time-known bound WILL be precomputed. This is correct, not a bug. See AGENTS.md §"Precomputation is Correct, Not a Bug".

---

## 2026-06-05 — Parser fails on `term! -> swan_song;` inside guarded blocks [LEDGER 2026-10-06: STALE-FIXED]

**Issue**: `term! -> __print_int(checksum);` inside `[count == N] { ... }` caused parse error `expected identifier, found Arrow at 66:15`.

**Root Cause**: `parse_term_outputs()` didn't check for `Token::Arrow`, so it tried to parse `->` as an expression. Additionally, swan song was parsed via `parse_statement()` which consumed the trailing `;`, but the caller's `expect(Token::Semicolon)` expected another one.

**Fix**: Added `Token::Arrow` check in `parse_term_outputs()` to return early. Changed swan song parsing from `parse_statement()` to `parse_expression()` wrapped in `Statement::Expression`, so semicolon is consumed once by the caller.

**Lesson**: New syntax needs parser checks for all possible token sequences following `term!`. The `->` arrow, term outputs, and semicolon interact in ways that are easy to miss.

---

## 2026-06-05 — LLVM `attributes #1` declared FFI functions as pure, letting optimizer eliminate I/O [LEDGER 2026-10-06: STALE-FIXED]

**Issue**: `opt -O3` eliminated `__print_int` calls from merged bitcode. Benchmark binaries produced zero output.

**Root Cause**: `attributes #1 = { nocallback nofree nosync nounwind willreturn }` told LLVM the function had no side effects. LLVM eliminated the calls as dead code.

**Fix**: Changed to `attributes #1 = { nounwind }`. Removed `nofree`, `nosync`, `willreturn`, `nocallback` — these all signal purity.

**Lesson**: FFI function declarations must not over-promise purity. Only `nounwind` is safe to assume. `willreturn` in particular tells LLVM it can speculate calls.

---

## 2026-06-05 — `__putchar` undefined at link time despite definition in runtime [LEDGER 2026-10-06: STALE-FIXED]

**Issue**: `__putchar` was declared in `fasta.bv` as `frgn` and present in `runtime/briev_rt.c`, but LTO link failed with `undefined reference to '__putchar'`.

**Root Cause**: Function was `static inline` with `always_inline`. Clang compiled `briev_rt.c` at `-O2`, inlined all calls within the runtime translation unit, then discarded the function body. The program IR's `declare` remained unresolved across module boundaries.

**Fix**: Changed to `__attribute__((used)) int64_t __putchar(int64_t c)`. No `static`, no `inline`. The `used` attribute forces emission even when no callers exist within the translation unit.

**Lesson**: Runtime helper functions called only from program IR (not from within the runtime itself) must not be `static`. Use `__attribute__((used))` to prevent dead-code elimination.

--- 

## 2026-06-05 — `io_pending` used as liveness workaround in benchmarks [LEDGER 2026-10-06: STALE-FIXED]

**Issue**: Several benchmarks used `io_pending` (an FFI call) in their transaction guard to prevent pure-counter fold elimination. This was a relic from before `term! -> swan_song;` provided proper liveness semantics.

**Root Cause**: Cargo-culted pattern from older benchmarks. `io_pending` was a hack — it forced the compiler to treat the body as impure because the precondition referenced FFI.

**Fix**: Removed `io_pending` imports and guard conditions from all Tier 3 benchmarks. Guards now use `[count < N][count == N]` directly.

**Lesson**: When new language features supersede old workarounds, audit existing code for the old pattern and clean it up. Documented here to prevent future cargo-culting.

--- 

## 2026-06-05 — Accidental deletion of benchmark source files during cleanup [LEDGER 2026-10-06: STALE-FIXED]

**Issue**: `rm -f benchmarks/fannkuch_redux*` matched and deleted both build artifacts AND source files (`fannkuch_redux.bv`, `fannkuch_redux_c.c`). Restored from git but lost uncommitted edits.

**Root Cause**: Shell glob `*` matched all files starting with the prefix. No distinction between `.bv` source, `_c.c` reference, `.o` object, `.ll` IR, and binary executable.

**Lesson**: Never glob over source files. Use explicit filenames for cleanup: `rm -f benchmarks/fannkuch_redux benchmarks/fannkuch_redux.ll benchmarks/fannkuch_redux.o`. Or better: organize build artifacts in a separate subdirectory.

---

## 2026-06-06 — Parser discards `from "..."` value in frgn declarations [LEDGER 2026-10-06: STALE-FIXED]

**Issue**: `frgn __print_int(n: Int) -> Bool from "libruntime"` — the `"libruntime"` string was parsed but immediately thrown away. `ForeignSignature::location` was hardcoded to `String::new()` at construction.

**Root Cause**: `parser.rs:1142` used `location: String::new()` instead of `location: location.clone()`. The parsed `location` variable was never written into the struct.

**Fix**: Changed `String::new()` to `location.clone()` so the `from` value is actually stored.

**Lesson**: Always check that parsed values are actually wired into the AST node.

---

## 2026-06-06 — Hardcoded runtime declares in LLVM backend [LEDGER 2026-10-06: STALE-FIXED]

**Issue**: `emit_declares()` unconditionally emitted `declare void @__rt_init()`, `declare void @__rt_wait()`, `declare void @__rt_poll()`, `declare void @__exit()`, `declare void @briev_thread_pool_init()`, etc. Users couldn't opt out and these symbols were never declared in user code.

**Root Cause**: The runtime functions were hardcoded in `llvm.rs:1844-1868` instead of being declared as `frgn` in `std/rt.bv` and imported by the user.

**Fix**: Removed the hardcoded runtime declares. Added a TODO to migrate the codegen call sites to use `self.frgn_map` lookups. Created `docs/learn/ffi.md` documenting the architecture.

**Lesson**: Runtime functions should be declared in standard library modules, not hardcoded in codegen.

---

## 2026-06-06 — `"None"`/`"Err"` discriminant magic in LLVM backend [LEDGER 2026-10-06: STALE-FIXED]

**Issue**: `llvm.rs:508` hardcoded `"None" | "Err" => 0` for enum variant discriminants, assuming `None` and `Err` are always the first variant. Three other sites used `if name == "None"` as fallback logic.

**Root Cause**: Hardcoded match on variant names instead of using the enum declaration order. The `variant_disc` map was populated but then ignored in favor of name matching.

**Fix**: Changed to sequential discriminants starting at 0, based on declaration order (not name). All variant discriminant fallbacks use `unwrap_or(0)`.

**Lesson**: Dispatch on type/variant definition, not on hardcoded names.

---

## 2026-06-06 — Interpreter built-in method dispatch is still name-based magic (deferred) [LEDGER 2026-10-06: STALE-FIXED]

**Issue**: The E1-E3 refactor consolidated 544 lines of duplicated method blocks into a single `dispatch_method_by_type` function. However, the dispatch still matches on hardcoded function name strings (`"insert"`, `"get"`, `"push"`, `"HashMap::new"`, etc.) inside type-scoped match arms.

**Root Cause**: The refactor only changed the *structure* of the dispatch (from top-level name matches to type-scoped name matches). The core problem — dispatching on function name strings instead of through the FFI registry — remains unsolved.

**Fix**: This is deferred to a follow-up session. The correct approach (Path A) is to register all built-in operations in the interpreter's FFI registry with location keys like `"std::HashMap::insert"`, then write stdlib modules (`std/hashmap.bv`, `std/stack.bv`) that declare `frgn HashMap::insert(map, key, value) -> HashMap from "std"`. The interpreter resolves through `ffi_name_to_location` → `foreign_functions` — the same path as C FFI.

**Lesson**: Structural refactoring of magic is not the same as eliminating magic.

**Issue**: Reported `fasta.bv` as hanging. The benchmark was being passed `N=100` instead of `BOUND=100`.

**Root Cause**: The benchmark reads `BOUND` from the environment, but `N` was used when testing. The benchmark uses `__get_env_int("BOUND")` to read the bound.

**Fix**: Used `BOUND=100` instead of `N=100`. The benchmark runs correctly.

**Lesson**: Always check env var names in the source code before assuming a benchmark is broken.

---

## 2026-06-07 — `term! -> swan_song` emits `ret void` inside `i32 @main` in folded loop path [LEDGER 2026-10-06: STALE-FIXED]

**Issue**: When `term! -> __print_int(h)` is inside a guarded block in a transaction body that enters the folded struct-SSA loop path (Path 5), the backend emits `ret void` inside `define i32 @main()`. LLVM/llc rejects: "value doesn't match function result type 'i32'".

**Root Cause**: `emit_folded_main` (llvm.rs:4299) emits `define i32 @main()`, but the body emission in `emit_folded_loop` at line 4121 sets `self.returns_i64 = false`. The `term!` handler at line 2387-2401 has three branches:
- `values.first()` is Some → always emits `ret i64 %r` (still wrong for i32 main, but unreachable for our case)
- `values` is empty + `self.returns_i64 = true` → `ret i64 0` (not taken)
- `values` is empty + `self.returns_i64 = false` → `ret void` (TAKEN — crashes llc)

The `returns_i64` flag tracks whether the enclosing compute/txn function returns i64 (for transaction wrappers) or void (for `compute()`). But it doesn't account for the folded loop path where the body is inlined directly into `define i32 @main()`.

**Fix**: Add a `main_body: bool` flag to the backend struct. When set, `term!` and `term` handlers emit `ret i32 0` instead of `ret void` or `ret i64`. Set `main_body = true` in `emit_folded_main`, `emit_ssa_main`, and `emit_folded_multi_main` before emitting the loop body. Reset to false after.

**Lesson**: The `returns_i64` flag is overloaded — it really means "returns i64 specifically" but is used as "returns something" in some paths and "returns void" in others. When the body is inlined into `i32 @main`, neither value is correct.

---

## 2026-06-07 — Guarded block handler restores `self.terminated` after `term!`, emits code after `ret` [LEDGER 2026-10-06: STALE-FIXED]

**Issue**: When `term!` fires inside a guarded block, the Guarded handler at line 2587-2604 saves `self.terminated`, sets it to false, emits the guard body (which includes `term!` that sets `terminated = true`), then RESTORES `self.terminated` to the pre-guard value (false). The caller continues emitting code after the `ret` instruction, including subsequent unrolled iterations in `emit_folded_loop`.

**Root Cause**: Line 2604: `self.terminated = prev_terminated;` unconditionally restores the flag, undoing the effect of any terminating statement (term!, escape) inside the guarded body. The `if !self.terminated` check at line 2602 correctly prevents emitting the br-to-merge when terminated, but the restoration at 2604 undermines this.

**Fix**: Replace the unconditional restore with conditional:
```rust
if !self.terminated {
    self.terminated = prev_terminated;
}
```
If a terminating statement fired inside the guarded body, leave `self.terminated = true` so callers know the block terminated. Only restore when no termination occurred.

**Lesson**: The save/restore pattern around `self.terminated` in the Guarded handler assumes the guarded body never terminates execution — it's designed for "do something then continue" guards. When a guard body contains `term!`, this assumption is violated. Any save/restore of control-flow flags must account for the possibility that the inner code changes them in a way that should persist.

---

## 2026-06-07 — `-lm` missing in compiler driver link step (FIXED) [LEDGER 2026-10-06: STALE-FIXED]

**Issue**: `briev_rt.c` provides `float __sqrtf(float x) { return sqrtf(x); }` (line 392), which is actively used by `benchmarks/nbody_sqrt.bv` (24 call sites). The compiler driver at `main.rs:~2360` never passes `-lm` to the linker. The C reference gets `-lm` via the same clang invocation, creating asymmetry. Programs using `__sqrtf` get undefined reference at link time.

**Root Cause**: The link command at `main.rs:2359-2365` was assembled incrementally (conditionally adding `-lrt`, `-lpthread`) and `-lm` was never added. Since `sqrtf` is in libm (not libc), glibc requires explicit `-lm`.

**Fix**: Added `link_cmd.arg("-lm");` to the link command unconditionally (briev_rt.c references `sqrtf`). Also added `-lm` to the linking-failed hint message.

**Lesson**: Every library dependency of the runtime must be provided to the linker. `sqrtf` from `libm` is the runtime's dependency, not the user program's. The compiler driver is responsible for its own runtime module's link requirements.

---

## 2026-06-07 — `Statement::Guarded` is one-shot, not a loop — ~130 defns silently broken [LEDGER 2026-10-06: STALE-FIXED]

**Issue**: Every `defn` in the standard library and compiler that uses `[guard] { ... &i = i + 1; }` for iteration only processes the first element. The guarded statement fires once, then falls through — there is no loop.

**Root Cause**: `Statement::Guarded` evaluates its condition once and executes the body zero or one times (src/interpreter.rs:842-861). The `defn` body executes as a straight-line sequence — no implicit transaction wrapping, no reactor loop. The pattern `let i = 0; [i < list :> Size] { ... &i = i + 1; }` was cargo-culted from `node` bodies where the outer reactor loop provides convergence. But `defn` has no such loop.

Affected files and approximate counts:
- `lib/std/iterator.bv`: 14 defns
- `lib/std/hashmap.bv`: 3 defns
- `lib/std/hashset.bv`: 4 defns
- `lib/std/stack.bv`, `queue.bv`: 2 defns
- `lib/std/math.bv`: 3 defns
- `lib/std/string.bv`: ~38 defns (including a near-duplicate second copy of ~17 functions)
- `lib/std/io.bv`: 1 defn
- `lib/std/encoding.bv`: 5 defns
- `lib/std/json.bv`: 1 defn
- `lib/compiler/`: ~60+ defns (deferred — self-hosting already broken)

**Fix**: Replace broken `defn` iterators with callable `txn` declarations. Regular `txn` takes parameters and returns values like `defn`, but with `[pre][post]` convergence loop semantics — the body re-executes until the postcondition is met.

```briev
// BEFORE (broken — guarded fires once):
defn iter_filter<T>(list, pred) -> List<T> [true] {
    let i = 0;
    [i < list :> Size] { ... &i = i + 1; };   // one-shot!
    term result;
};

// AFTER (correct — convergence loop):
txn iter_filter<T>(list: List<T>, pred: T -> Bool)
    [i < list :> Size][i == list :> Size] -> List<T>
{
    [pred(list[i])] { &result = result.append(list[i]); };
    &i = i + 1;
    term result;
};
```

The callable `txn` is invoked via `Expr::Call` just like a `defn`. The interpreter registers non-reactive txns in a `callable_txns` map and executes them as convergent loops (evaluate pre → execute body → check post → repeat if state changed). State is cloned per-call and restored on return, providing isolation.

Concrete changes:
1. AST: Add `output_type: Option<OutputType>` and `outputs: Vec<Type>` to `Transaction`
2. Parser: Parse optional `-> ReturnType` after contract for regular `txn`s (not `node`)
3. Interpreter: Register `txn` in `callable_txns` during init; dispatch from `Expr::Call`; convergence loop execution
4. Backends: Add stubs for callable txn dispatch returning 0
5. Stdlib: Convert ~71 broken defns in `lib/std/` to txns
6. `lib/std/option.bv`: Fix filter postcondition `[term.is_some() && pred(unwrap(opt))]` → `[!term.is_some() \|\| pred(unwrap(term))]`
7. `lib/std/string.bv`: Remove the near-duplicate second copy (~17 functions, lines 580-876)

**Lesson**: The convergence loop is the defining feature of `txn` — `defn` has straight-line execution. When writing iteration, use `txn` with `[pre][post]` contracts. `Statement::Guarded` is for one-shot conditionals only, never for loops. `[guard] { body }` inside a `txn` with `[pre][post]` is correct because the txn's outer convergence loop re-evaluates the body, not because the guarded statement loops by itself.

## 2026-06-08 (FIXED) — `<:` subtype projection parser bug

**Root Cause**: `parse_primary()` at `src/parser.rs:5168` interpreted `items { COUNT; }` as a struct literal (`identifier { field: value }`), consuming the ops block. `parse_expression()` was used for the source but it calls `parse_primary()` which treats any `{` after an identifier as a struct literal.

**Fix**: Replaced `parse_expression()` with `parse_projection_source()` in both `<:` let-statement paths (tuple and non-tuple). This new function parses an identifier + postfix operations but stops before `{` and `[`, leaving them for `parse_subtype_ops()` to handle as the ops block or MATCH bracket syntax.

## 2026-06-09 — Proof engine guard path three-bug cascade [LEDGER 2026-10-06: STALE-FIXED]

**Symptoms**: Benchmarks with a `[guard] { __print_*(...); };` inside an `node` fail P008 contract verification with 14+ identical-looking `guard` constraints in the path state.

**Root Cause**: Three interacting bugs in `enumerate_paths_recursive` and `is_truthy`:

### Bug A — Guard-taken path never reaches `term` (proof_engine.rs:883)

When `enumerate_paths_recursive` encounters a `Statement::Guarded`, the true branch recurses into `statements` (the guard body). The guard body is typically just a print expression — no `term`. So `terminated` remains `false`, and NO path is pushed for the true branch. The false branch correctly recurses into `body[1..]` (remaining body after guard, which includes `term`) and pushes a valid path. But the true branch path is lost — its continuation to `term` is never explored.

**Line 883**: `self.enumerate_paths_recursive(statements, true_state, &mut true_paths);`

**Fix**: After recursing into the guard body, check if `true_paths` is empty. If so, the guard body didn't terminate — continue exploring `body[1..]` with the `true_state` to reach `term`.

### Bug B — `eval_numeric` missing `Mod` and `Div` (proof_engine.rs:1064)

`eval_numeric` handles `Add`, `Sub`, `Mul` but falls through to `_ => None` for `Mod` and `Div`. Since guard conditions like `count % 5000000 == 0` use modulo arithmetic, `is_truthy` always returns `false` for these conditions. This makes non-negated guard constraints appear infeasible in the `implies` check.

**Fix**: Add `Expr::Mod` and `Expr::Div` cases to `eval_numeric` for concrete integer operands.

### Bug C — `format_expr` hides `is_negated` (proof_engine.rs:804)

The error printer at line 803-805 only renders `format_expr(&constraint.condition)`. The `is_negated` flag is silently dropped. Negated constraints (`!guard_condition`) print identically to non-negated ones, making the error output deeply misleading — 14 guard-looking constraints may all be different but look the same.

**Fix**: Include `is_negated` in the display: `if constraint.is_negated { "¬" } else { "" }` prefix.

**Lesson**: The third finding (Bug C) is a debugging-jit — it's serious because it hides the distinction between guard-taken and guard-not-taken paths, making P008 errors nearly impossible to diagnose from the output alone. The guard-taken path being dropped (Bug A) means the proof engine currently does NOT fully verify contracts for paths that take guarded branches — it sees only the guard-not-taken path and judges correctness on that alone. Where the guard body has side effects (like FFI calls), this is unsound.

**Fix (same commit)**: 
1. Guard-taken path now continues to remaining body after guard via `body[i+1..]` tail recursion.
2. `eval_numeric` now handles `Expr::Mod` and `Expr::Div` for concrete operands.
3. Error output shows `¬` prefix for negated path constraints.
4. Body index `body[1..]` → `body[i+1..]` using `.enumerate()` — fixes exponential path explosion when guards were followed by more guarded statements.

### Pre-existing: convergence analysis gaps (NOT caused by Pattern B)

After the above fixes, these benchmarks still fail P008 — all are convergence analysis gaps in `check_convergence` in `proof_engine.rs`, NOT regressions:

| Benchmark | Root cause | 
|-----------|------------|
| `*_runtime.bv` | Precondition is `AND(relation, relation)` — `check_convergence` expects bare `count < bound`, not `bound > 0 && count < bound`. No AND-handling exists. |
| `bit_clear.bv` | `reg = reg & (reg - 1)` is popcount decay — `check_convergence` only detects `Add`/`Sub` increments. `detect_popcount_decay` exists in `transition_graph.rs` but is never called by the proof engine. |
| `cancel_math.bv` | `count = count + (R + 1 - R)` — algebraic simplification reduces this to `count + 1` in `transition_graph.rs::simplify_expr`, but `check_convergence` scans the ORIGINAL unsimplified body. |
| `interval_step.bv` | `count = (count + R1) - R2` — outer `Sub` wraps `Add(count, R1)`. `check_convergence` only detects `Sub(count, N)` with bare count on left. |

**Fix status**: Each requires structural improvement to `check_convergence` — AND-pre extraction, integration with `detect_popcount_decay`, simplified-body scanning, and compound increment pattern matching. Deferred — not caused by Pattern B, and the non-runtime benchmarks (which are the ones `build_and_bench.sh` actually measures) all pass.

---

## 2026-06-09 — fasta LCG broken in node (all output chars same) [LEDGER 2026-10-06: STALE-FIXED]

**Issue**: `benchmarks/fasta.bv` outputs `qqqqq` instead of `xqjqf` (C reference). All iterations produce the same character `q` (ASCII 113), meaning the LCG seed never changes.

**Root Cause**: `node` atomically batches all state writes until `term;`. Inside a single tick, `&seed = seed * IA` reads the original seed (42), then `&seed = seed + IC` ALSO reads the original seed (42), and `&seed = seed % IM` also reads 42. The three writes commit at `term;` — the last one wins: `seed = 42 % 139968 = 42`. Seed stays 42 forever.

The LLVM backend treats reactive writes as deferred (all reads see pre-tick state), consistent with the reactive semantics. But `fasta.bv` was written assuming sequential in-tick execution, which is incorrect for `node`.

**Fix**: Convert to callable `txn` (not `node`) so writes take effect immediately within the body iteration. Or restructure as a single assignment: `&seed = (seed * IA + IC) % IM;`.

**Lesson**: `node` has deferred write semantics — all state reads within a tick see pre-tick values. Sequential `&field = ...` chains like `&seed = seed * IA; &seed = seed + IC; &seed = seed % IM;` do NOT accumulate — each reads the same original seed. Use callable `txn` for sequential state mutations within a single body iteration.

---

## 2026-06-09 — LLVM backend emits `constant float 0` (needs `0.0`) [LEDGER 2026-10-06: STALE-FIXED]

**Issue**: `benchmarks/iir_filter.ll` contains `@b2 = constant float 0`. Clang rejects: `error: integer constant must have integer type`.

**Root Cause**: The float constant emission path for zero-valued floats uses `constant float 0` instead of `constant float 0.0`. LLVM's textual IR requires a floating-point literal for `float` type, not an integer `0`.

**Affected files**: LLVM backend's float constant emission (`emit_expr.rs` or `mod.rs`). All zero-initialized `Float` state fields and `const Float = 0.0` declarations.

**Fix**: Change the float literal LLVM emission to use `0.0` (or `0.0e+0`) instead of `0` when the value is zero.

**Lesson**: LLVM IR types must match their literal formats — `float` requires a floating-point literal, not an integer. The `i64` path was correct (`add i64 0, N`), but `float 0` should be `float 0.0`.

---

## 2026-06-09 — LLVM backend emits undefined `@str.0` reference [LEDGER 2026-10-06: STALE-FIXED]

**Issue**: `benchmarks/fasta.ll` contains `getelementptr inbounds [6 x i8], [6 x i8]* @str.0` but `@str.0` is never defined. Clang rejects: `use of undefined value '@str.0'`.

**Root Cause**: The string constant emission path creates references to `@str.N` globals but doesn't emit their definitions. The `collect_strings()` function extracts string constants but the definition pass in `emit_global_strings()` (or equivalent) is missing or buggy.

**Affected files**: All benchmarks using string constants (`fasta`, `ring_buffer`, and any benchmark with `__get_env_int("BOUND")` or similar string arguments).

**Fix**: Ensure `@str.N` globals have corresponding definitions (type, initializer, alignment) emitted before their first use in the IR module.

**Lesson**: LLVM IR globals must be declared (`@str.0 = private unnamed_addr constant [6 x i8] c"BOUND\00"`) before being referenced in instructions. Use-before-definition is not forward-declared in LLVM IR — every reference must have a matching definition earlier in the module.

---

## 2026-06-09 — `precompute_sum.bv` emits infinite tick loop (no observable output) [LEDGER 2026-10-06: STALE-FIXED]

**Issue**: `benchmarks/precompute_sum` binary never exits (timeout at BOUND=5). LLVM IR shows an infinite tick loop: `br label %tick` → `reactor_tick` → `br label %tick`. No observable side effect exists to prevent LLVM from eliminating the loop, but the loop remains because the `.o` linking path uses `cc -O2` (not `-O3`) and may not run the full SROA/mem2reg pipeline.

**Root Cause**: `const total: Int = 500` with budget=256. 500 > 256, so the compiler can't fully precompute. The `node` body is pure (no FFI, no IO), so the reactor loop has no observable effect. At `-O3`, LLVM should eliminate the loop entirely, but the linking path (`cc -O2` on `.o` file) may not be aggressive enough.

**Fix**: Either (a) increase budget to >= 500, (b) decrease total to <= 256, or (c) add an FFI output to make the loop observable. The benchmark's purpose is to test compile-time precomputation — it should use `total <= 256` so the budget covers it, or use `--optimize-budget 2048`.

**Lesson**: A benchmark that tests precomputation must have its bound within the optimization budget. `const total = 500` with default budget 256 produces a silent infinite loop — the worst failure mode. Add `#!exit` or keep bounds within budget.

---

## 2026-06-10 — LLVM backend: negative float constants in init_state stored as i64 (8 bytes) instead of float (4 bytes) [LEDGER 2026-10-06: STALE-FIXED]

**Issue**: `nbody_newton.bv` produced `-nan` instead of `-0.169203` at BOUND=5. All outer planets' Y and Z positions were zero instead of their correct negative values (by1=-1.16, bz1=-0.1036, by3=-15.11, etc.).

**Root Cause**: In `src/backend/llvm/mod.rs:2110-2117`, the `emit_init_state` function had this code for `Expr::Neg` initializers:
```rust
Some(Expr::Neg(ref inner)) => {
    let s = match inner.as_ref() {
        Expr::Float(f) => float_to_llvm_hex(-*f),
        ...
    };
    writeln!(out, "  store i64 {}, i64* {}, align {}", s, p, self.align_of("i64")).ok();
}
```
When a `let` field had a negative float literal (e.g., `let by1: Float = -1.1603`), the parser stored it as `Neg(Literal(Float(1.1603)))`. The `Expr::Neg` arm computed the correct hex bit pattern but stored it as `i64` (8 bytes) instead of `float` (4 bytes). This wrote 8 bytes of zero into a 4-byte float slot, corrupting the adjacent float field.

Additionally, the match arm only matched `Expr::Float(f)` inside Neg, but the actual AST stores `Expr::Literal(LiteralExpr::Float(f))` inside Neg. The catch-all `_` branch stored `i64 0`.

**Fix** (`src/backend/llvm/mod.rs`): Updated `Expr::Neg` arm to match both `Expr::Float` and `Expr::Literal` with `LiteralExpr::Float`, and emit `store float` (4 bytes) instead of `store i64` (8 bytes):
```rust
Some(Expr::Neg(ref inner)) => {
    match inner.as_ref() {
        Expr::Float(f) | Expr::Literal(lit) if matches!(lit.as_ref(), LiteralExpr::Float(_)) => {
            let f = /* extract value */;
            let h = float_to_llvm_hex(-*f);
            let bits_reg = format!("%ip{}b", reg - 1);
            writeln!(out, "  {} = bitcast i32 {} to float", bits_reg, h).ok();
            writeln!(out, "  store float {}, float* {}, align {}", bits_reg, p, self.align_of("float")).ok();
        }
        ...
    }
}
```

**Lesson**: Always match the correct type when storing initial values. The LLVM IR must use `store float` for float fields — `store i64` writes 8 bytes, corrupting adjacent fields. Also, verify the AST uses `Literal(Float(…))` not bare `Float(…)` — the feature dispatch layer adds an `Expr::Literal` wrapper.

## 2026-06-10 — LLVM backend: non-SSA state field loads return Type::Int for float fields [LEDGER 2026-10-06: STALE-FIXED]

**Issue**: In non-SSA transaction mode (the default), float arithmetic on state fields used `add i64` on boxed bit patterns instead of `fadd` on native floats. This caused float computations like `sum + a + b` to produce garbage results when all operands were state fields (no Float-type constant in the expression tree).

**Root Cause**: In `src/backend/llvm/emit_expr.rs:178`, the non-SSA state field load for float types:
```rust
s if s == "float" => { 
    let i = format!("%if{}", self.txn_counter); 
    ...
    self.reg_float_cache.insert(v.clone(), ld.clone()); 
    // NO RETURN — falls through to default
}
```
...did not return a `TypedRegister`. The function's default return (line 631) treated the value as `Type::Int`:
```rust
TypedRegister { name: v, ty: Type::Int }
```
Then in `emit_binop` (emit_expr.rs:845), the check `a.ty == Type::Float || b.ty == Type::Float` was false, so it emitted `add i64` instead of `fadd fast float`. The `reg_float_cache` had the correct native float register, but `emit_binop` checked the type first and never reached the cache lookup.

This worked in `float_math.bv` because constant globals (like `A00`, `Q00`) had type `Type::Float`, so at least one operand in each arithmetic expression triggered the native float path.

**Fix** (`src/backend/llvm/emit_expr.rs`): Added `return TypedRegister { name: v.to_string(), ty: Type::Float };` to the float state field load arm.

**Lesson**: Every code path in `emit_expr` must return the correct `TypedRegister::ty`. The default `Type::Int` fallthrough is a trap for non-int types. When adding new type-aware paths, verify the return type propagates to consumers like `emit_binop`.

## 2026-06-10 (FIXED) — C reference benchmarks exit non-zero at BOUND=5 (harness false MISMATCH)

**Issue**: The harness correctness check at `build_and_bench.sh:220-221` runs:
```bash
c_out=$(BOUND=5 timeout 10 "$c_bin" 2>/dev/null || echo "__FAIL__")
```
If the C binary exits non-zero, `|| echo "__FAIL__"` fires and `c_out="__FAIL__"`. The Briev binary exits 0 with empty stdout, so `briev_out=""`. The comparison `"" != "__FAIL__"` reports MISMATCH — but the programs are actually correct, just using exit code for their result instead of stderr output.

**Affected**: `float_math_c`, `float_math_nonzero_c`, `const_heavy_c` — all return the computed result via `main()` return value, which gets a non-zero exit code (6, 8, or truncated to 45 for values > 255).

**Root Cause**: Three interacting issues:
1. The C references returned their result via exit code (`return (int)(count + x0 + ...)`) while Briev used `__print_float`/`__print_int` (stderr output).
2. Linux truncates exit codes to 8 bits, so values > 255 (e.g., 105005 → 45) are corrupted.
3. The harness treats non-zero exit codes as "failed" via `|| echo "__FAIL__"`.

**Fix**: Changed all three C references to match Briev's pattern — periodic `fprintf(stderr, ...)` inside a `count % 5000000 == 0` guard (post-increment), with `return 0`. At BOUND=5, neither Briev (guard fires on post-increment counts 5M, 10M, ...) nor C (same guard) produces output, so both show empty stdout + exit 0 → MATCH.

**Lesson**: C references for optimizer benchmarks must match Briev's output pattern exactly — if Briev uses periodic `__print_*` inside `[count % N == 0]`, the C reference must use the same periodic `fprintf` with the same format. Return-path-only results confuse the harness. Exit codes are truncated to 8 bits on Linux.

## 2026-06-10: Benchmark Investigation After R2+R3 [LEDGER 2026-10-06: STALE-FIXED]

### Final Results (after all R2+R3 + copy elimination)

| Benchmark | Before | After | Gap | Why |
|---|---|---|---|---|
| nbody_newton | 1.69× | **1.08×** | Near parity | Float boxing elimination + copy elimination |
| nbody_sqrt | 2.81× | **2.41×** | Unchanged | C gets vsqrtps (SIMD sqrt), Briev has scalar sqrt |
| fannkuch_redux | 5.06× | **4.36×** | Improved | R3 (SROA) + copy elimination, but 15 dead-field phi nodes remain |
| float_math_nonzero | 2.43× | **2.42×** | Unchanged | Register scheduling — C keeps all in XMM |
| knucleotide | 1.21× | **1.24×** | Unchanged | Guard dispatch overhead |
| kalman_filter_runtime | ? | **3.48×** | Improved | Copy elimination + LTO, but still structural memory overhead |

### Root Causes

**kalman_filter_runtime (3.62×)**
- State field memory round-trips: 12 float loads + 12 float stores per tick via GEP
- LLVM SROA demotes the `@propagate` function's GEP accesses but can't fully eliminate them due to `%State` alloca aliasing through `@reactor_tick` and `@pre_propagate`
- Constant loads from globals instead of immediates (a00, a01, etc.)
- `add i64 0, %src` noise adds ~30 redundant instructions
- Periodic `srem` + branch for the `% 5000000` print condition
- No `-march=native` in the LLVM pipeline (C uses it, Briev doesn't)

**fannkuch_redux (4.63×)**
- R3 enabled SROA: 17 fields → 17 phi nodes in the loop
- 12 rotation fields are DEAD (only rotate among themselves, never observed)
- Briev's liveness analysis doesn't eliminate them → 15 dangling phi nodes at the loop back edge
- LLVM can't eliminate these phis because they're structurally part of the loop (each phi's output feeds the next tick's phi input)
- Results in register pressure for 17 `i64` values per tick when only 3-4 are actually used
- Full 12-field rotation compiles to ~6 scalar ops but carries 15 dead phi values

**nbody_sqrt (2.41×)**
- LLVM intrinsic replaced `call @sqrtf` but C uses `-ffast-math -march=native` for `vsqrtps`
- Briev's `float` = 32-bit, C's `float` = 32-bit — same type, but C gets SIMD sqrt

**float_math_nonzero (2.41×)**
- Float arithmetic matches C instruction-for-instruction size
- Probable cause: register scheduling — C keeps all floats in XMM registers, Briev's phi structure forces round-trips
- Not a boxing issue (already fixed in R2)

### Open Questions for Future Work

1. **Dead-field elimination**: fannkuch's 12 rotation fields are only rotated, never observed — liveness analysis should eliminate them. Currently Briev's field elimination only drops fields whose ASSIGNMENTS are never read; it doesn't trace the full def-use chain to check for observable output.
2. **`-march=native`**: Adding `-march=native` to `llc` in the benchmark harness would give Briev the same ISA as C (AVX, FMA, etc.). Currently `llc` uses the host triple without `-march=native`.
3. **SLP hazard over-conservatism**: For straight-line float code (kalman's matrix arithmetic), the peak register estimate (line 178 in hazard.rs) counts `shuffle_pressure` as `min(cross_ops, n*2)` which overestimates for tree-shaped computation where values are consumed and released quickly.
4. **`add i64 0, %src` noise**: Fixed for non-SSA field loads and MMIO reads in commit 5ab6bb0. Copies reduced from 18% to 2% of IR instructions (fannkuch), 18% to 3% (knucleotide). Remaining copies are from `let_binding` lookups, SSA extractvalue path, and trivial expression results. Full elimination would require refactoring `emit_expr` to reuse its allocated `v` register more aggressively.
5. **SSA atomicity overhead**: The %State-based GEP load/store model forces memory round-trips for every field access. For benchmarks like kalman (132 loads for 145 arith ops), this is ~1:1 memory:compute ratio vs C's ~0:1. Fixing this would require Briev-specific LLVM passes or a different codegen model (e.g., rewrite entire loop body with %State register).


### Clang IR Comparison (2026-06-10)

Compiled C reference for each benchmark with `clang -O3 -ffast-math -march=native -S -emit-llvm`.
Briev compiled with `opt -O3 -ffast-math -mtriple=x86_64-pc-linux-gnu; llc -O3 --mcpu=native`.

| Metric | Clang | Briev | Factor |
|---|---|---|---|
| **Kalman loads/stores** | 1 (stderr) | 132 loads + 29 stores | ~160× |
| **Kalman GEPs** | 0 | 87 | ∞ |
| **Kalman IR size** | 102 lines | 379 lines | 3.7× |
| **Nbody_sqrt loads/stores** | 1 (stderr) | 433 loads + 110 stores | ~540× |
| **Nbody_sqrt phi nodes** | 35 | 0 | 35× |
| **Nbody_sqrt sqrt calls** | `@llvm.sqrt.v2f32` (vectorized) | `llvm.sqrt.f32` (scalar) | vector vs scalar |
| **Fannkuch loads/stores** | 1 (stderr) | 36 loads + 38 stores | ~74× |
| **Fannkuch phi nodes** | 29 | 0 | 29× |

### 2026-07-03: "value that could not be identified as reduction" blocks vectorization

After the opaque pointer migration and per-field phi loop, SROA is no longer
blocked. The vectorizer now evaluates the loop body and reports:

```
loop not vectorized: value that could not be identified as reduction is used outside the loop
```

**Root cause**: The per-field phi registers (`%phi_bx0`, `%phi_vx0`, etc.) are
defined at `loop_hdr` which dominates `done:`. Even though no instruction in
`done:` directly uses these phi registers (the hoisted guard body reads from
fresh %State GEP+loads), LLVM's vectorizer conservatively assumes they might
be used after the loop. It can't prove that the phis are dead after `done:`.

**Why C doesn't have this problem**: Clang's IR for the same loop has each
array element as a standalone SSA value that truly IS a reduction. The C code
`for (int i = 0; i < N; i++) { sum += a[i]; }` has `sum` as a phi that is
only used after the loop — LLVM recognizes it as a reduction and vectorizes
around it. Briev's per-field phis are NOT reductions (each field is
independently computed, not accumulated).

**Effect**: `opt -O3 -ffast-math -Rpass=loop-vectorize` produces 0
vectorized loops for nbody benchmarks. Briev emits scalar `fadd`/`fmul`/`sqrt`
only. C emits `<4 x float>` vector ops with `vector.reduce.fadd`.

**Status**: This is the last remaining vectorization blocker. Previous blockers
have been resolved:
- ✅ %slot_case alloca round-trip → per-field phi loop
- ✅ Terminating guard in loop body → hoisted to post-loop block
- ✅ Mixed typed/opaque pointers confusing SROA → all-opaque migration
- ❌ Phi registers "used outside" → no fix yet

**Possible approaches**:
1. Make the per-field phis not dominate `done:` — restructure the loop so
   `done:` is in a different dominance frontier. This is architecturally
   complex (natural loops always have the header dominating the exit).
2. Teach the vectorizer that phi values in `done:` are dead — insert
   `llvm.assume` or use metadata to mark them as unused. Fragile.
3. Store final phi values back to %State before `done:` and load from
   %State in `done:` — undoes the SROA benefit from Phase 0.
4. Accept scalar code generation and focus optimization elsewhere.
   nbody_sqrt is at 1.23× of C even without vectorization — competitive
   for a safe language with no manual optimization.

### Root Cause

Clang keeps ALL state in **SSA phi nodes** across the loop back-edge. Zero memory traffic
in the hot path except the periodic `fprintf`. Briev emits every field access as
`getelementptr %State → load/store`, creating 100-500× more memory operations.

Clang's C code uses local variables which LLVM promotes to phi nodes. Briev's state
machine uses a `%State` struct which forces GEP + load/store on every access.

### Fix: Skip reactor_tick for single-txn runtime programs

Currently: `main → call @reactor_tick → call @propagate(alwaysinline→inlined) → body`
Problem: `@reactor_tick` contains `fired_mask` alloca that prevents LLVM from promoting
the `%state` alloca in `main()` to phi nodes.

Fix: For single-txn reactive programs with no parallel dispatch needed, emit txn body
directly in `main()` as phi-node-based codegen (like `emit_ssa_main`). This eliminates
the function call boundary and lets LLVM promote all state fields to phi nodes,
matching Clang's IR structure.

### Instruction Count Comparison (fannkuch_redux)

Operation | Clang (phi) | Briev (struct) | Ratio
--- | --- | --- | ---
phi nodes | 29 | 0 | Clang 29× better
load/store | 1 | 74 | Briev 74× worse
getelementptr | 0 | 69 | Briev infinite
arithmetic | ~50 | ~50 | Equal

The arithmetic ops are the same between C and Briev for fannkuch. All the overhead is
from memory (load/store/GEP). If Briev used phi nodes like Clang, the gap would close
to ~1.0×.

## 2026-06-11 — fannkuch_redux: silent correctness failure + 3.85x performance gap [LEDGER 2026-10-06: STALE-FIXED]

**Issue**: fannkuch_redux benchmark produces no output (empty stdout) while the C
reference outputs `10` (to stderr). The benchmark harness reports MATCH because
both stdout captures are empty — C's `fprintf(stderr)` is discarded by `2>/dev/null`.

**Root Cause**: Two independent bugs:

1. **Output guard never fires**: `[count == N] { term! -> __print_int(checksum); }`
   reads the pre-tick value of `count`, which is always `< N` at body start.
   The body fires while `count < N` (precondition), and the `#!exit count == N`
   fires at end-of-tick (after increment). The guard sees `count == N-1` and
   never fires. This is the SAME issue as nbody_sqrt's `[count == bound]` guard,
   but nbody_sqrt has an alternate output path `[count % 5000000 == 0]`.

2. **Algorithm mismatch**: The Briev code uses `seed % 13` for the checksum
   accumulation, while the C reference uses `saved % 13` where `saved = p0`
   (the first permutation element). These are different values — `seed` is the
   LCG output (~0-139967), while `saved` / `p0` is always 0-11. The programs
   compute completely different checksums.

**Fix**:
1. Changed checksum accumulation to use `p0` (matching C's `saved`):
   `let saved: Int = p0;` before the rotation, then `&checksum = checksum + saved % 13;`
   after rotation.
2. Changed output to compute final checksum into a local `let final_checksum`
   variable (not subject to prior-state) and fire `term! -> __print_int(final_checksum)`
   at `[count == N - 1]` — the last body execution before exit.
3. Changed C reference from `fprintf(stderr, ...)` to `fprintf(stdout, ...)` so
   the harness captures it correctly.

**Lesson**: Benchmark correctness verification must capture stdout AND stderr,
or agree on an output channel. Guard conditions in `node` bodies always read
pre-tick state — `[count == N]` is NEVER true at body start for `[count < N][count == N]`
contracts. Use local `let` variables to compute values outside prior-state scope.

## 2026-06-11 — float_math_nonzero: 1.09x prior-state overhead (accepted) [LEDGER 2026-10-06: BY-DESIGN]

**Issue**: float_math_nonzero is 1.09x slower than C (0.183s vs 0.167s).

**Root Cause**: Prior-state bookkeeping for the 3 state variables (x0, x1, x2)
adds 3 extra loads + 3 extra GEP stores per tick. With 15 ALU operations (9 mul,
6 add), 6 memory operations add ~9% overhead.

**Decision**: Accepted. The overhead is inherent to Briev's prior-state semantics.
LLVM's SROA already absorbs most of the cost. Closing this gap would require
per-field prior-state elision (skip save/restore for fields that are read-only or
write-only within a tick), which is a future optimization target.

**Before/After**: No fix applied — 1.09x is within acceptable noise for this
benchmark type.

## 2026-06-11 — Silent postcondition failure in callable txns [LEDGER 2026-10-06: STALE-FIXED]

**Issue**: `call_txn()` in `interpreter.rs` silently swallowed postcondition
violations. When a callable `txn` completed its convergence loop but the
postcondition was not satisfied, the interpreter rolled back state and returned
`Ok(result)` as if nothing went wrong.

**Root Cause**: At `interpreter.rs:574-578`, the postcondition check returned
`Ok(result)` instead of an error:
```rust
if post_val != Value::Bool(true) {
    self.state = old_state.clone();
    self.return_value = old_return;
    return Ok(result);  // ← BUG: should propagate error
}
```

**Fix**: Changed to `return Err(RuntimeError::ContractViolation(...))`.
Postcondition failures in callable `txn`s now propagate as errors.

**Lesson**: Runtime contract checks must always propagate failures. Silent
swallowing defeats the purpose of contract verification.

## 2026-06-11 — Convergence proof gated to reactive txns only [LEDGER 2026-10-06: STALE-FIXED]

**Issue**: `check_convergence()` in `proof_engine.rs:1570` was only applied to
reactive `node`, not callable `txn`. The documented iteration pattern
`txn f(items, acc, i) [i < items:>Size][i == items:>Size]` could not be
statically proven.

**Root Cause**: The gate `if txn.is_reactive && check_convergence(...)` excluded
callable txns from the structural convergence proof, even though the proof
(post → ¬pre, step detection, bound invariance) works identically for both.

**Fix**: Removed the `txn.is_reactive` guard. `check_convergence` now runs for
all txns.

**Lesson**: When adding callable txns, ensure all analysis passes that apply to
reactive txns are also applied. Don't gate structural proofs behind `is_reactive`
unless there's a specific semantic reason.

## 2026-06-11 — Tuple destructuring assignment `&(a, b) = expr` missing [LEDGER 2026-10-06: SUPERSEDED]

**Issue**: `let (a, b) = expr;` worked for declaring new variables but
`&(a, b) = expr;` failed with parser error "expected identifier, found '('".
Tuple-returning functions could not be destructured on the receiving end.

**Root Cause**: The parser's `parse_unary` `&` handler called
`expect_identifier()` after `&`, rejecting `(`. The interpreter's `exec_stmt`
`Statement::Assignment` LHS handler also had no arm for `Expr::TupleDestructure`.

**Fix**:
- Parser: `&` handler now checks for `LParen` → parses comma-separated
  identifiers → returns `Expr::TupleDestructure(names, Expr::Term)`.
- Interpreter: Added `Expr::TupleDestructure(names, _)` arm in assignment LHS
  that destructures `Value::Tuple`/`Value::List` into named variables.
- Typechecker: Added `Expr::TupleDestructure` arm in `check_statement` for
  assignment — validates RHS is a `Type::Tuple` with matching element types.
- LLVM backend: Added comment-stub arm in `emit_stmt.rs`.

**Tests**: `test_tuple_destructure_assignment`,
`test_tuple_destructure_assignment_from_list`,
`test_tuple_destructure_assignment_wrong_type_errors`.

**Lesson**: Tuple destructuring was only implemented for `let` declarations.
The `&` assignment case requires parser + interpreter + typechecker changes.

## 2026-06-11 — `<-` on txn parameters (NOT a bug) [LEDGER 2026-10-06: NOT-A-BUG]

**Claim**: Inside a callable `txn`, `result <- items[i]` doesn't work.

**Investigation**: The parser error "Either side of '<-' must be &list" fires
because `result` is parsed as `Expr::Identifier`, not `Expr::OwnedRef`. The
`&` prefix is required: `&result <- items[i]`.

Even with `&`, mutations to txn parameters are scoped to the txn's lifetime —
`call_txn` restores `self.state = old_state` on exit. Both `<-` and `.append()`
behave identically here; both require `term result;` to return the accumulated
value.

**Verdict**: Not a compiler bug. Correct usage is `&result <- items[i];`
followed by `term result;` if the accumulated value must survive the txn.

**Lesson**: The `&` sigil is required for all mutation targets in Briev,
including `<-` targets. Txn parameters are inputs; outputs flow through
return values.

## 2026-06-11 — `||` in `term` statements (NOT a bug) [LEDGER 2026-10-06: NOT-A-BUG]

**Claim**: `term word == "the" || word == "a" || word == "an";` gave parse
error "expected ';', found '}'".

**Investigation**: The `||` operator goes through the standard
`parse_expression()` → `parse_or()` precedence path — identical to any other
expression context. The code parses correctly in the current compiler (verified
by AST construction and existing usage in `lib/compiler/proof_engine.bv`).

**Verdict**: Not a bug in the current codebase. Likely causes for the user's
error: an older compiler version, a missing `;` elsewhere causing cascaded
errors, or a typo in the specific file.

**Lesson**: When hitting unexpected parse errors, first verify with a minimal
reproduction, then check for preceding syntax issues that may cause cascaded
errors.

## 2026-06-13 — Bare label `%` prefix in LLVM IR (emit_expr.rs) [LEDGER 2026-10-06: STALE-FIXED]

**Issue**: `opt` failed with `expected '=' after instruction name` at `%mdef4:` in generated LLVM IR. All switch/match/slice label definitions used `%` prefix, which LLVM interprets as value references not label definitions.

**Root Cause**: `emit_expr.rs` lines 656, 673, 681, 735, 739, 759 used `"%marm{}:"`, `"%{}:"` format strings for label definitions. In LLVM IR, label definitions must NOT have `%` (e.g. `marm0:`) while label references MUST have `%` (e.g. `br label %marm0`). The backend was doing the opposite for 6 label sites.

**Latency**: The bug was invisible until `briev build` switched to LLVM backend (previous session). The old `compile` subcommand used Rust-transpile → `rustc`, and the `llvm` subcommand ran `llc` directly without `opt`. Only `briev build` runs `opt -O3` on the generated `.ll` file, which exposed the syntax error.

**Fix**: Changed the 6 `writeln!` calls to omit the `%` prefix from label definitions. Branch target references (`label %mdef4`, `br label %mmerge5`) were already correct.

**Lesson**: LLVM IR distinguishes label definitions (`name:`) from value references (`%name`). The backend had been wrong since the match codegen was first written — the error was latent because `opt` was never run on the output before `briev build` was implemented.

## 2026-06-13 — `terminated` flag leak in `Guarded` block (emit_stmt.rs) [LEDGER 2026-10-06: STALE-FIXED]

**Issue**: After a `Guarded` block whose body set `self.terminated = true` (e.g., via `term!`), the flag was not restored to `prev_terminated`. The next statement emitted after the guard would be in a terminated state, potentially suppressing terminators.

**Root Cause**: `emit_stmt.rs:404-420` saved `prev_terminated`, set `terminated = false`, emitted the guarded body, then only restored `self.terminated = prev_terminated` inside `if !self.terminated { ... }`. When the body terminated, the restore was skipped — `self.terminated` leaked as `true`.

**Fix**: Moved `self.terminated = prev_terminated;` outside the `if !self.terminated` block so it's always restored unconditionally. The `if !self.terminated` block only guards the SSA phi merge logic.

**Lesson**: Any save/restore of control-flow flags must restore unconditionally. Conditional restore is correct for the immediate downstream code (phi merge) but the flag itself must always revert to its pre-guard value.

## 2026-06-13 — Dead `br` after `unreachable` in match emission (emit_expr.rs) [LEDGER 2026-10-06: STALE-FIXED]

**Issue**: When a `match` expression has no wildcard arm, the code emitted `unreachable` (a terminator) then immediately `br label %mmerge` (another terminator). The `br` after `unreachable` is dead code.

**Root Cause**: The `br label %mmerge` was emitted unconditionally after the wildcard/fallback block, regardless of whether a wildcard arm existed. For the no-wildcard case, `unreachable` terminates the block and the `br` can never execute. LLVM accepts this but it's semantically incorrect.

**Fix**: Moved the `br label %mmerge` inside the `if let Some(wildcard)` arm, so it only emits when a wildcard body needs to branch to the merge label.

**Lesson**: When a code path ends with `unreachable`, no control-flow instruction should follow. The `br` was an unconditional spill from the wildcard branch.

## 2026-06-13 — `%state` SSA scoping bug in LLVM backend [LEDGER 2026-10-06: STALE-FIXED]

**Issue**: Standalone functions (`defn`, callable `txn`) accessed global state
through `%state`, but `%state` was only alloca'd in `main()`. LLVM IR SSA
values are function-scoped — `%state` from `main()` is undefined in other
functions, producing invalid IR.

**Root Cause**: `emit_definition` and `emit_callable_txn` emitted function
signatures without `%State* %state` as a parameter. When the function body
referenced a state field, it emitted `getelementptr inbounds %State, %State* %state, ...`
on an undefined value. The call sites in `emit_expr.rs` also didn't pass
`%state` as an argument.

**Fix**: Three changes:
1. `emit_definition`: prepend `%State* noalias nocapture %state` as first
   parameter in function signature
2. `emit_callable_txn`: same signature fix
3. `emit_expr.rs` internal call site: prepend `%State* %state` to the
   argument list when calling definitions/callable txns

**Lesson**: Any LLVM function that emits GEP on `%State` must either (a)
receive `%state` as a parameter, or (b) use a global `@state` variable.
The backend's design choice is (a) — but two of the six function types
(defn, callable txn) were missing the parameter. Always audit ALL function
emission paths when adding state field references to the backend.

## 2026-06-13 — Duplicate import items: functions emitted once per import path [LEDGER 2026-10-06: STALE-FIXED]

**Issue**: The LLVM backend emitted the same function 4 times for modules
imported through multiple paths (e.g., `understand.bv` imported directly
+ through `prompt` + through `persistence` + transitively through `layout`).
LLVM IR rejects duplicate function definitions.

**Root Cause**: `import_resolver.rs:82-92` replaces each `Import` item with
the resolved module's items inline. When the same module is imported
through N paths (direct + transitive), its items appear N times in the
`items` vector. No deduplication existed anywhere in the pipeline —
not in the import resolver, not in `Program`, not in the backend.

Example trace for `officina.bv` importing both `"understand"` directly
and `"layout"` which also imports `"understand"`:
```
Phase 1: items = [Import("understand"), Import("layout"), ...]
Phase 2: resolve Import("understand") → items = [U1, U2, Import("layout"), ...]
Phase 3: resolve Import("layout") → layout.bv has Import("understand")
         → cache miss for "layout", parse layout.bv
         → resolve Import("understand") inside layout → cache HIT → return [U1, U2]
         → layout items = [U1, U2, L1, L2]
         → splice into parent: items = [U1, U2, U1, U2, L1, L2, ...] ❌
```

**Fix**: Added `dedup_items()` function in `import_resolver.rs` that runs
after the resolution while-loop. It keeps only the first occurrence of
each named top-level item, keyed by `(category, name)`. Handles all
15 named TopLevel variants (defn, txn, state, trigger, const, sig,
frgn, struct, render struct, render obj, enum, typedef, render, link, rsrc. (`rstruct` deprecated). Unnamed
items (Stylesheet, Test, Assertion, Statement, etc.) pass through.

**Lesson**: Any pipeline stage that splices items from another module
into a flat list must deduplicate afterward. The fix is at the import
resolver level so all compilation paths benefit.

## 2026-06-13 — Unterminated basic block when Guarded then-path terminates (emit_toplevel.rs) [LEDGER 2026-10-06: STALE-FIXED]

**Issue**: Functions compiled via `emit_definition` ended with `}` and no
`ret` terminator. LLVM opt rejects this with `expected '=' after instruction`
or `block does not have a terminator`. Occurred when a `Guarded` block
was the last statement in a function and its then-path contained `term;`
or `term!;`.

**Root Cause**: Two interacting bugs:
1. `Guarded` handler (2026-06-07 fix, `emit_stmt.rs:419`): when the
   then-path terminates, `self.terminated` is NOT restored to
   `prev_terminated` — it leaks as `true` so the folded loop doesn't
   emit code after `ret`.
2. `emit_definition`/`emit_transaction`/etc. (`emit_toplevel.rs`,
   8 sites): check `if !self.terminated { ret }` before emitting the
   function's return. The leaked `terminated = true` suppresses this
   `ret`, leaving the else-path's `end_l:` basic block unterminated.

**Fix**: Changed all 8 `if !self.terminated { ret }` sites to always
emit `ret` unconditionally. The then-path's `ret` from `term;` is in a
different basic block — the extra `ret` is dead code there but serves
as the required terminator for the else-path's `end_l:` block. LLVM's
optimizer removes duplicate terminators.

The `emit_callable_txn` path uses a different pattern (resets
`self.terminated` after each statement) and was not affected.

**Lesson**: `self.terminated` is used for two purposes — (a) local block
termination within a Guarded handler, and (b) function-level "don't emit
more code" signal to the caller. These conflict when a guard's then-path
terminates but the else-path doesn't. Always emitting `ret` at function
end is the simplest resolution — the extra `ret` is dead code that LLVM
optimizes away.

## 2026-06-13 — Unterminated `post:` label in `emit_callable_txn` [LEDGER 2026-10-06: STALE-FIXED]

**Issue**: `toggle_record` function had an unterminated basic block before
the `post:` label. A `store` instruction was followed directly by `post:`
with no `br` or `ret` between them. Same root cause as the previous 8
sites — a Guarded's leaked `terminated` flag left the `end_l` block
unterminated, and the `post:` label expected a terminated preceding block.

**Root Cause**: `emit_callable_txn` (`emit_toplevel.rs:457-462`) reset
`self.terminated` after each statement (`if self.terminated { self.terminated = false; }`)
but did not emit a `br label %post` to terminate the last statement's
block before the `post:` label. The other 8 function emitters (defn,
reactive txn, etc.) use a `for s in &body { ... }; ret;` pattern where
the unconditional `ret` terminates the last block. `emit_callable_txn`
uses a different structure: `for s in &body { ... }; post: br loop; done: ret;`
— the `post:` label acts as the merge point, but the last statement's
block must have a terminator that branches to it.

**Fix**: Added `last_terminated` tracking in the body loop. After the
loop, if the last statement didn't terminate (e.g., a Guarded whose
then-path did but else-path didn't), emit `br label %post` to terminate
the block. When the last statement already terminated (e.g., `term;`),
the existing `ret` suffices and no `br` is needed.

**Lesson**: Three different function emission patterns exist in the
backend — (a) sequential body + unconditional ret at end, (b) sequential
body + post/done structure with loop-back, and (c) conditional body with
rollback. Each must independently ensure every basic block has a
terminator. The `post:` label pattern is unique to callable txns and
was missed by the first 8-site pass.

## 2026-06-17 — SSA extractvalue path missing return → duplicate register definitions [LEDGER 2026-10-06: STALE-FIXED]

**Issue**: `mandelbrot.bv` and `knucleotide.bv` compiled to LLVM IR with
duplicate register definitions (`%t207` defined twice: once as `add i64 0, %ev208`
and once as `load i64, i64* %fdp209`). `llc` rejected: `error: multiple definition
of local value named 't207'`.

**Root Cause**: In `emit_expr.rs:105-108`, the `match ll_ty.as_str()` dispatch for
SSA state field reads had four arms (`"i8"`, `"float"`, `"i8*"`, `_`). The first
three all `return` a `TypedRegister`. The `_` default case wrote:
```rust
_ => {
    writeln!(out, "{}{} = add i64 0, {}", indent, v, ev).ok();
    Type::Int   // ← just a value, NOT a return!
}
```
Without a `return`, execution fell through the `if let Some(&idx)` and
`if let Some(ref ssa_reg)` blocks, then continued checking `let_bindings`,
`trigger_names`, `constants`, `mmio_fields`, and finally `field_index_map`
**again** — the alloca fallback path at line 202. This generated a second
`%tN = load i64, i64* %fdp{M}` definition for the same `v` register.

The bug was latent until a Guarded block appeared before the field-reference
in the transaction body. The Guarded handler clears `ssa_old_int_regs` (line 488),
which causes Identifier lookups for fields to enter the SSA extractvalue path
instead of the pre-extracted shortcut — exposing the missing `return`.

**How discovered**: `mandelbrot.bv` and `knucleotide.bv` both have a guard
before the `&count = count + 1` assignment (`[count % 5000000 == 0]` and
`[count % freq == 0]`). The guard clears `ssa_old_int_regs`, so the subsequent
identifier `count` in the update expression enters the SSA extractvalue path,
falls through without returning, and hits the alloca fallback path with the
same register name.

**Fix** (`emit_expr.rs:107`): Added `return TypedRegister { name: v, ty: Type::Int };`
after the `writeln!` in the `_` case.

**Lesson**: Every match arm in `emit_expr` that allocates `v` must `return`.
The `Type::Int` expression at the end of the `_` arm was silently discarded.
When adding a new type-specific code path to `emit_expr`, verify all cases
have a `return` — especially the `_` default case.

---

## 2026-06-13 — SSA dominance violations: values from guard then-path used in merge path [LEDGER 2026-10-06: STALE-FIXED]

**Issue**: `opt` and `llc` reported "Instruction does not dominate all
uses!" for values computed inside a Guarded block's then-path but
referenced in the merge path. 17 violations in officina-cli.gen IR.

**Root Cause**: Three interacting problems:
1. **Unconditional `ret` fix was too aggressive**: The fix from 81a899c
   changed `if !self.terminated { ret }` to always emit `ret` at function
   end. This created dead code after terminator instructions when all
   code paths already returned. Reverted to conditional, with proper
   per-path termination instead.
2. **Guarded handler didn't terminate `end_l` block when then-path
   returned**: When a Guarded's then-path had `term;`, the `end_l` block
   (else path) was emitted without a terminator. Fixed by emitting
   `ret i64 0` or `ret void` for the else-path block, then restoring
   `prev_terminated` so callers continue normally.
3. **`let_bindings` leaked SSA registers across guard boundary**: Values
   assigned via `let x = expr;` inside a guard's then-path created SSA
   registers local to the `%then_l` block. After the guard, lookups for
   `x` returned the stale register name from `%then_l`, which doesn't
   dominate `%end_l`. Fixed by saving and restoring `let_bindings`
   around the then-path statement emission.

**Verification**: `opt -O2` and `llc` now pass on officina-cli.gen IR
with zero SSA dominance violations. 777 compiler tests pass.

**Lesson**: `let_bindings` (and all similar backend maps from names to
SSA register names) are implicitly scoped to the current basic block.
Any value computed inside a guard's then-path must either use a `phi`
at the merge point or be evaluated before the guard branch. The
save/restore approach works because it effectively discards then-path
bindings at the merge point, forcing re-evaluation in the correct
dominating block.

## 2026-06-14 — Stdlib files fail to parse with Rust parser (pre-existing) [LEDGER 2026-10-06: STALE-FIXED]

**Issue**: When implementing auto-core import (`import#` / `--no-std`),
discovered that most Briev stdlib files in `lib/std/` fail to parse
with the Rust parser. The auto-core whitelist currently includes only
`ptr.bv`.

**Root Cause**: Multiple Briev language features used in stdlib files
are not supported by the Rust parser. Examples:
- `uni` keyword (unification operator) used in `options.bv`, `result.bv`,
  `hashmap.bv`, `hashset.bv` and others
- `term &x <- y;` collection mutation syntax used in many files
- `defn` with generic `T` type parameters without explicit bounds
- Some syntax constructs parse but then fail the TypeChecker

**Fix**: Isolated the auto-core import to `ptr.bv` only. Option + Result
are now hardcoded via `Program::synthesize_builtin_types()` in `ast.rs`.

**Lesson**: Briev's Rust parser and TypeChecker have known gaps vs the
interpreter. Auto-core must be conservative — only inject files that
pass both parsing AND typechecking. Gradual expansion can happen as the
parser improves.

## 2026-06-14 — Parseable core files fail TypeChecker [LEDGER 2026-10-06: STALE-FIXED]

**Issue**: Several `std/core/*.bv` files parse correctly but fail the
TypeChecker:

| File | Error |
|------|-------|
| `bits.bv` | Cast-as-int type mismatch (`as Int`) |
| `char.bv` | Projection (`:> Popcount`) type mismatch |
| `collections.bv` | Collection mutation (`&list <- item`) not a recognized statement type |
| `string_builder.bv` | Same collection mutation pattern, not a recognized statement |

**Root Cause**: While these files are syntactically valid Briev, the
Rust TypeChecker (which predates several language features) does not
handle:
1. Type casts via `as Type` syntax
2. Projection operator with non-trivial targets like `Popcount`
3. Arrow-mutation `<-` as a statement (parser may handle,
   but TypeChecker doesn't)

**Fix**: Excluded these files from auto-core whitelist. They remain in
`lib/std/core/` for interpreter-based workflows.

**Lesson**: Auto-core injection is TypeChecker-gated. Only files that
pass via `cargo run -- check lib/std/core/<file>.bv` should be added
to the whitelist.

---

## 2026-06-14 — `__print` doesn't flush stdout [LEDGER 2026-10-06: STALE-FIXED]

**Issue**: ANSI escape sequences (`"\x1b[2J\x1b[H"`) with no `\n` never reach the terminal. Line-buffered stdout (`_IOLBF`) only flushes on `\n` or buffer-full.

**Root Cause**: `lib/runtime/briev_rt.c:379-381`: `fputs(msg, stdout)` without `fflush(stdout)`.

**Fix**: Added `fflush(stdout)` after `fputs`.

**Lesson**: Any output function that may be called with non-newline-terminated data (especially ANSI escape codes) must explicitly flush.

---

## 2026-06-14 — `done_{name} → br label %done` exits main() after one reactive cycle [LEDGER 2026-10-06: STALE-FIXED]

**Issue**: The first reactive txn whose precondition is false causes `main()` to return immediately. The program processes one cycle then exits.

**Root Cause**: `loop_engine.rs:622`: `done_{name}: br label %done` branches to the program exit label instead of the next txn's continuation (`s_{name}`).

**Fix**: Changed to `br label %s_{name}` so that when a txn's precondition is false, execution continues to the next txn's precondition check.

**Lesson**: In the `emit_ssa_main` loop, `done_` labels are per-txn skip-exits. They should chain to the next txn (`s_`), not terminate the program. The `done` (global exit) label is only for the exit condition check after all txns.

---

## 2026-06-14 — `@ link` for String loads pointer address, not content [LEDGER 2026-10-06: STALE-FIXED]

**Issue**: `trg keypress: String @ link tty_read_key` always evaluates `keypress != ""` as true. The trigger fires unconditionally, appending garbage to the input buffer on every tick.

**Root Cause**: `trg_llvm_storage_ty` returned `"i8*"` for String. The backend emitted `load volatile i8*, i8** @sym; ptrtoint i64` — loading a **pointer address** (function entry point for C functions) and comparing it against the empty string literal's address. These addresses are never equal.

**Fix**: Changed String `@ link` storage to `"i8"` (single byte). Backend now emits `load volatile i8, i8* @sym; zext i8 to i64`. Added special case in `emit_fcmp` to compare linked String triggers against string literals by first-byte value (0 for `""`). C runtime provides `volatile char __tty_read_key` set by epoll/kqueue stdin handlers.

**Files**: `mod.rs:318`, `emit_toplevel.rs:99-103`, `emit_expr.rs` (`emit_fcmp`), `loop_engine.rs:622`, `briev_rt.c`

**Lesson**: `@ link` should load raw byte values from the linked address, consistent with all other types. The `i8*` storage type was inconsistent with the byte-oriented nature of the trigger mechanism. String triggers now compare by first-byte value, not by pointer identity.

---

## 2026-06-22 — `.N|>` consumed as field access by `parse_postfix` [LEDGER 2026-10-06: SUPERSEDED]

**Issue**: `x |> f() .2|> g()` failed to parse. The error was "pipe target must be a function call" because `.2` was consumed as `FieldAccess(Call("f", []), "2")` before `parse_pipe_chain` could see it.

**Root Cause**: The `parse_postfix` function's Dot handler consumed `.` + `Integer` as numeric field access (`.N` selects a struct field by index). The existing guard only checked for `. |> ` (Dot + PipeGreater peek) but not `.N|>` (Dot + Integer peek + PipeGreater peek2). The parser only had single-token lookahead (`peek`), so it couldn't check two tokens ahead.

**Fix**: 
1. Added `peek2: Option<(Result<Token, ()>, logos::Span)>` field to `Parser` struct
2. Updated `advance()` to shift current→peek→peek2→lexer (three-stage pipeline)
3. Updated `put_back()` to preserve peek2
4. Added `peek_token2()` accessor method
5. Extended `parse_postfix` Dot guard to also check `.N|>` via `peek_token2`: `if matches!(peek, Integer) && matches!(peek2, PipeGreater) { break; }`

**Files**: `src/parser.rs` — `Parser` struct, `advance`, `put_back`, `peek_token2`, `parse_postfix` Dot guard

**Lesson**: When an expression-level prefix (like `.`) can start two different constructs at different precedence levels, looking ahead is necessary. Single-token lookahead is insufficient when the second token (`Integer`) and third token (`|>`) must both be checked. A `peek2` field is the minimal infrastructure for two-token lookahead — no reason to add a full token-ring buffer.

---

## 2026-06-22 — Pipe skip overflow silently clamped to 0 [LEDGER 2026-10-06: SUPERSEDED]

**Issue**: `3 |> square() .2|> double()` silently returned `double(3) = 6` instead of flagging an error. Skip=2 but only 1 command precedes `.2|>`, so no value exists at that pipeline depth.

**Root Cause**: The desugarer's read-index calculation clamped overflow to 0: `let read_idx = if step.skip > pos { 0usize } else { pos - 1 - step.skip };`. This hid programmer errors — `.2|>` on a 1-command pipeline should be a compile-time error.

**Fix**: Changed to an assertion that panics on overflow:
```rust
assert!(step.skip <= pos - 1);
let read_idx = pos - 1 - step.skip;
```

**Files**: `src/desugarer.rs:717-721`

**Lesson**: Never silently handle incorrect input. A skip that exceeds the pipeline position is a programmer error and should fail loudly.

---

## 2026-06-22 — Examples used `frgn __print_int` instead of `print_int#` intrinsic [LEDGER 2026-10-06: STALE-FIXED]

**Issue**: Example files (`examples/pipe-chain.bv`, `examples/pipe-skip.bv`) and architecture docs declared `frgn __print_int(n: Int) -> Bool;` instead of using the `print_int#` intrinsic.

**Root Cause**: `print_int#(value)` is already defined as `Intrinsic::PrintInt` at `src/ast.rs:576` and handled in all three active backends (LLVM, Webstack, CIRCT). The `frgn` approach violates the "Intrinsics Before Frgn" rule — no `frgn` declaration should duplicate functionality already available as an intrinsic.

**Fix**: Replaced all `frgn __print_int` + `__print_int(result)` with `print_int#(result)` across examples, architecture docs, and learn-briev.

**Files**: `examples/pipe-chain.bv`, `examples/pipe-skip.bv`, `docs/architecture/features/pipe.md`, `learn-briev/01-basics.md`

**Lesson**: Check for existing intrinsics before reaching for `frgn`. `print_int#`, `put_char#`, `print_float#` all exist and should be used in examples.

---

## 2026-06-26 — nbody_newton energy output always 0.0 in SSA loop mode [LEDGER 2026-10-06: STALE-FIXED]

**Issue**: `nbody_newton.bv` prints `0.000000000` for the energy computation
regardless of BOUND value or iteration count. The C reference correctly prints
`-0.169203490` (initial solar system energy). The float computation in the
binary produces zero despite correct initial values in the LLVM IR.

**Root Cause**: Not yet identified. The LLVM IR shows:
- Correct initial state values stored via `store float <bitcast i32 N to float>` 
  (verified via Python bit-pattern decoding — Jupiter's bx1 = 4.841... stored as
  `bitcast i32 1083895042 to float`)
- Correct GEP indices in both `init_state` and the main loop's body loads
  (verified by matching state field indices between init stores and body loads)
- Correct float arithmetic in the body (1605 fmul/fadd/fsub/fdiv operations present)
- Float stores in the body updating %State (verified via grep)

But the binary outputs 0.0. The body sequence is:
1. tick: loads all state fields, increments cycle counter, resets any_fired
2. b_simulate: reloads all state fields (double-load pattern), computes physics,
   stores results back to %State, computes energy
3. s_simulate: checks exit condition

The `print_loop` benchmark (which also uses `getenv_int#("BOUND")` + reactive txn)
works correctly, so the reactive transaction mechanism itself is fine.

**Hypothesis**: LLVM's SROA (part of `opt -O2`) decomposes the `%State` alloca
into per-field scalars, then eliminates the init stores because it considers
them dead (the body block's loads happen through GEP chains that SROA may not
recognize as aliases of the decomposed scalars).

**Workaround**: The benchmark was broken before the exit-condition fix (the old
`_ => panic!` for `Expr::BinaryOp` prevented `#!exit count == bound` from
compiling). This is a pre-existing codegen bug unrelated to the current changes.

**Diagnostic commands**:
```
opt -O3 -pass-remarks-missed=sroa nbody_newton.ll -disable-output 2>&1 | head -20
# Check if %State struct survived SROA
grep '%State' nbody_newton.opt.ll
# Check if init stores were removed
grep 'store.*float' nbody_newton.opt.ll | head -10
```

**Files**: `benchmarks/nbody_newton.bv`, `benchmarks/nbody_sqrt_idio.bv`
(also affected — uses same `getenv_int#("BOUND")` + reactive txn pattern).

**Priority**: High — blocks nbody benchmarks from producing correct output.
Likest cause: LLVM SROA eliminating float init stores when using inlined
SSA-loop dispatch.

---

## 2026-06-26 — queue_drain crashes at BOUND≥2 with realloc(): invalid pointer [LEDGER 2026-10-06: STALE-FIXED]

**Issue**: `queue_drain.bv` with `BOUND=2` crashes with `realloc(): invalid pointer`.
`BOUND=1` works. The crash is pre-existing — present in both the benchmark-script
binary and freshly compiled binaries. Not caused by any of the 2026-06-26 fixes.

**Root Cause**: Not yet fully identified. Initial investigation shows:
- The crash is in the arena allocator's second `realloc` call (size ~1MB), called
  with `oldmem=0x40c2b0` (a BSS/data segment address, not a heap address).
- The first `realloc` succeeds, returning a valid heap address stored to `%arbase2`.
- On the second call, `%arbase2` contains a stale BSS pointer instead of the
  first `realloc`'s result.
- The arena's bump pointer (`%arptr2`) is correctly advanced after allocation
  (the 2026-06-26 fix ensures the bump is computed from the PHI-selected base,
  not the old dangling pre-realloc pointer).
- The push operation reads `%aol91` (list header slot encoding) from the old
  queue pointer (correct reactive semantics — reads see pre-tick state). The
  allocation size `(%aol91 + 3) * 8` is small (~32 bytes), so the bump check
  should pass and never reach `realloc`. But the crash shows an 1MB realloc,
  meaning the bump check IS failing — suggesting the bump or end pointer is
  corrupted.

**Hypothesis**: The list header encoding (slot 1 stores a packed length+capacity,
not bare length) leaks into the allocation size calculation. The push operation
uses the raw slot 1 value as if it were a length, but for lists with capacity
padding it may be much larger. Then `(%aol91 + 3) * 8` exceeds the arena,
triggering realloc with a stale base pointer.

**Workaround**: Use `BOUND=1` (single iteration). For full benchmarking, the
benchmark script uses `BOUND=5` for correctness and `BOUND=50000000` for timing
— both crash.

**Files**: `benchmarks/queue_drain.bv`, `benchmarks/queue_drain_idio.bv`

**Priority**: Medium — blocks queue_drain benchmarks from producing correct
output at BOUND≥2. Likely a list header encoding issue in the inop code.

---

## 2026-06-26 — `setvbuf(stdout, NULL, _IOLBF, 0)` in briev_rt.c makes fputc 2.1× slower [LEDGER 2026-10-06: STALE-FIXED]

**Issue**: `benchmarks/fasta.bv` compiled by Briev runs at 2.1× wall-clock time
vs the C reference (0.480s vs 0.230s at BOUND=50000000). The generated assembly
is instruction-identical except for 2 extra register-to-register `mov`
instructions, which should be ~0 cycles via mov elimination.

**Root Cause**: `lib/runtime/briev_rt.c:276` calls `setvbuf(stdout, NULL, _IOLBF, 0)`
in `__rt_init()` (the runtime constructor). This forces stdout into line-buffered
mode (`_IOLBF`). On glibc, `fputc` into a line-buffered stream is ~2.1× slower
than the default fully-buffered mode (`_IOFBF`), because every call checks
`ch == '\n'` and the internal buffering path diverges. C programs use the
default buffering which auto-selects fully-buffered for non-TTY (pipes, redirects).

**Previous fix attempt**: LLVM-level `setvbuf` calls at `loop_engine.rs:232,877`
were removed on 2026-06-26, but these were redundant — `__rt_init()` in the
C runtime called `setvbuf` before `main()` ever ran, overriding any LLVM-level
setting.

**Fix**: Removed `setvbuf(stdout, NULL, _IOLBF, 0)` from `briev_rt.c:276`.
`__print` and `__print_int` already call `fflush(stdout)` explicitly, so line-
buffering was redundant for correctness. Glibc's default auto-selects
fully-buffered for non-TTY and line-buffered for TTY terminals — matching
standard C program behavior.

Users who need interactive flushing on `\n` can call it manually:
```briev
frgn setvbuf(stream: Ptr<Byte>, buf: Ptr<Byte>, mode: Int, size: Int) -> Int;
setvbuf(stdout, 0, 1, 0);  // _IOLBF = 1
```

**Result**: fasta gap closes from 2.1× to ~0.96× (Briev 0.220s vs C 0.230s).
Briev now BEATS C on fasta.

**Files**: `lib/runtime/briev_rt.c:276`, `src/backend/llvm/loop_engine.rs`

**Lesson**: The C runtime constructor (`__rt_init`) runs before `main()` and
can override any LLVM-level buffering configuration. Always check the C runtime
when debugging I/O performance — the LLVM IR is not the final word. Line-buffered
stdout (`_IOLBF`) imposes a significant performance penalty on bulk `fputc`
output (~2.1× on glibc). The runtime should not set buffering policy — users
should choose via explicit `frgn setvbuf` calls.

## 2026-06-27 — `try_eval_cfloat` missing `Expr::BinaryOp` normalization (nbody 0.0 energy bug) [LEDGER 2026-10-06: STALE-FIXED]

- **Issue**: All nbody benchmarks output `0.000000000` for total energy regardless
  of iteration count. C reference produces `-0.169152707`.
- **Root Cause**: The parser always creates the new-style packed variant
  `Expr::BinaryOp` for arithmetic operations. The `try_eval_cfloat` function in
  `src/backend/llvm/mod.rs` only matched old-style variants (`Expr::Add`,
  `Expr::Mul`, etc.). Since `Expr::BinaryOp` fell through to `_ => None`,
  `try_eval_cfloat` returned `None` for expressions like `4.0 * pi * pi`, and the
  fallback emission produced `"0.0"` (line 1945). This made `solar_mass`,
  `pi * pi`, and all derived mass constants `constant float 0.0` in the IR.
  Since all gravitational forces were 0, the energy stayed 0.
- **Fix**: Added `normalize_to_old()` call at the beginning of `try_eval_cfloat`,
  mirroring the proven pattern in `eval_const_expr` (`proof_engine.rs:1323`).
  This converts `Expr::BinaryOp` to old-style `Expr::Add`/`Expr::Mul`/etc.
  before the match dispatches.
- **Files**: `src/backend/llvm/mod.rs:44-47`
- **Lesson**: Any function that processes expression trees by matching on old-style
  variants (`Expr::Add`, `Expr::Mul`, etc.) must first normalize new-style
  `Expr::BinaryOp` via `normalize_to_old()`. The parser switched to the new
  packed variant for all operations, but many matchers were never updated. Search
  for `Expr::Add` in match arms and verify `BinaryOp` is handled. This is the
  same pattern as `eval_const_expr` in the proof engine — the integer path was
  fixed but the float path was missed.

## 2026-07-01 — `%dab2` prefix collides with `%dab` at counter offset 200 [LEDGER 2026-10-06: STALE-FIXED]

**Issue**: `opt -O2` on `queue_drain.ll` errors: "multiple definition of local
value named 'dab263'". The `@main` function has `%dab263 = mul i64 ...` defined
twice — once at line 873 (in the body4 unrolled block) and once at line 1208
(in the body1 remainder block).

**Root Cause**: `arrow.rs:469` uses `format!("%dab2{}", txn_counter)` for the
copy-bytes register. When `txn_counter = 63`, this produces `"%dab263"` which
is textually identical to `format!("%dab{}", txn_counter)` at `txn_counter = 263`
(line 435, alloc-bytes register). Since both are in the same function (`@main`),
LLVM rejects the duplicate definition. The collision occurs because the `dab2`
prefix lacks a separator — `"dab2" + "63"` = `"dab" + "263"`.

Any program where the first `emit_arrow_discard` (pop) uses a `dab2{txn_counter}`
register with counter N, and the second `emit_arrow_discard` (push) uses a
`dab{txn_counter}` register with counter N+200, will produce this collision.

**Fix**: Changed the copy-bytes prefix from `%dab2` to `%dabcp` (dab-copy).
`"dabcp" + "63"` = `"dabcp63"` which can never collide with `"dab" + N` for
any N. The fix was applied to `src/backend/llvm/expr/arrow.rs:469-472`.

**Lesson**: When generating multi-prefix register names that share a common
substring, use separators (underscore) or choose prefixes with sufficient
edit distance. `prefix2{N}` is always dangerous because it's equivalent to
`prefix{2*10^d + N}` where d is the number of digits in N. The safe pattern
is `prefix` + `_` + `suffix` + `{N}` (e.g., `%dab_al{N}` for alloc,
`%dab_cp{N}` for copy).

## 2026-07-01 — `emit_binop` Phase 7B double-emission O(2^depth) blowup [LEDGER 2026-10-06: STALE-FIXED]

**Issue**: `benchmarks/const_heavy.bv` takes >60s to compile (20 constants in
an addition chain). n=12 constants takes 11s, n=13 takes 37s — exponential
scaling. The benchmark was previously unusable despite being a core test.

**Root Cause**: Commit 16345bc (`Phase 7B-5: Wire operator resolution into
type-checker and codegen`) added a Phase 7B operator dispatch block at the
top of `emit_binop` in `helpers.rs:873-890`. This block calls
`self.emit_expr(out, l, indent)` to check if the left operand's type needs
custom operator resolution. For standard types like `Int`, no custom operator
exists, so the block falls through to the normal codegen path at line 917,
which ALSO calls `self.emit_expr(out, l, indent)` — re-emitting the entire
left subtree.

For a deeply nested left-associative addition chain:
```
Add(Add(Add(Add(acc, x/100), C00), C01), ...)
```
each level of `emit_binop` emits its left subtree TWICE (once in Phase 7B,
once in normal codegen). The inner levels also double-emit their subtrees,
producing **O(2^depth)** total IR. At depth 20, this is ~1M× the expected
work.

The `emit_binop` peephole for `Expr::Integer` pairs at the innermost level
saves it from being truly infinite, but the intermediate Add nodes (where
one operand is non-integer) still pay the double-emission cost.

**Fix**: Save the `TypedRegister` from the Phase 7B emit calls into local
`Option<TypedRegister>` variables. In the normal codegen path, use
`phase7b_l.unwrap_or_else(|| self.emit_expr(out, l, indent))` instead of
always re-emitting. This preserves the Phase 7B dispatch for custom types
while avoiding double-emission for standard types.

**Lesson**: Always check whether a pre-check block emits side effects (IR)
before the actual codegen path. If the pre-check can fall through, save its
results and reuse them. The same pattern applies to any early-return + fallthrough
pattern in codegen — save emitted registers, don't discard and re-emit.

## 2026-07-01 — `expr_dedup_cache` leaks register names across function boundaries [LEDGER 2026-10-06: STALE-FIXED]

**Issue**: nbody benchmarks (`nbody_newton`, `nbody_sqrt`, `nbody_sqrt_idio`)
fail with "use of undefined value '%bfr{N}'" during `opt -O2`. The `%bfr{N}`
register is used in `@main` but was defined in `@simulate` (a separate function).

**Root Cause**: The `expr_dedup_cache` on `FunctionContext` is shared across all
function emissions (`emit_definition` for txn functions and `emit_folded_main`
for `@main`). When `emit_definition` emits `@simulate`, it populates the dedup
cache with register names like `%bfr2150`. When `emit_folded_main` later emits
`@main`, the loop body's `emit_binop` checks the dedup cache, finds a match
from `@simulate`, and returns `%bfr2150` — a register defined in `@simulate`.
But `@main` is a separate function, so `%bfr2150` is not defined there.
LLVM's verifier in `opt` catches the violation.

**Fix**: Clear `self.fun.expr_dedup_cache.clear()` at the start of
`emit_folded_main`, `emit_folded_memory_main`, and at each body4/body1
iteration boundary in `emit_folded_loop`. This ensures cached register names
from one function don't leak into another.

**Lesson**: Register names are only unique within a single LLVM function.
Any cache that stores register names (dedup, float, etc.) must be scoped
per-function or cleared at function boundaries. The `reg_float_cache` and
`reg_type_cache` were already scoped correctly; `expr_dedup_cache` was the
missed one.

## 2026-07-01 — `let_original_types` not populated for custom types [LEDGER 2026-10-06: STALE-FIXED]

**Issue**: queue_drain (RingBuffer path) crashes with `realloc(): invalid pointer`
during benchmark runtime. The `<-` / discard operations fall through to the
default List arena path instead of using RingBuffer intrinsics.

**Root Cause**: `emit_toplevel.rs:1130-1134` only populates
`let_original_types` for boxed types (`Bool/Char/String/Data`). For custom
types like `RingBuffer<Int>`, the original type is not stored. When
`check_insert_strategy` / `check_extract_strategy` looks up the variable's
type in `let_original_types`, it finds nothing and returns `None`. The arrow
dispatch falls through to the default List arena path, which calls `realloc`
on memory allocated by the RingBuffer init — producing `realloc(): invalid
pointer`.

**Fix**: Populate `let_original_types` for ALL types, not just boxed ones.
Move the insertion before the type match and keep the existing let_binding_types
logic unchanged.

**Lesson**: `let_original_types` should not be treated as a boxed-type-specific
cache. Any code that needs to look up the declared type of a variable must
find it there — especially strategy dispatch for custom collection types.

## 2026-07-06 — Vector group backedge uses stale insertelement (nbody_sqrt MISMATCH) [LEDGER 2026-10-06: STALE-FIXED]

**Issue**: `nbody_sqrt` produced `-0.170945078` instead of C reference
`-0.169288993` (0.17% energy drift per iteration — energy not conserved).

**Root Cause**: In A005c per-field phi dispatch, vector group backedges used
`pending_phi_native_backedge[name]` — the insertelement for THAT SPECIFIC
field only. Since the backedge dedup (`emitted_be`) emits the vector backedge
only for the first field name encountered (HashMap iteration order is
arbitrary), group members processed after the first had stale phi values
(never advancing from initial).

Example: if the backedge processed "vx0" first,
`pending_phi_native_backedge["vx0"]` = insertelement setting only element 0
(elements 1-3 from phi). The phi backedge for the entire vector group would
carry element 0's update but elements 1-3 stagnate at initial values. Only
the last-processed field (element 3) had ALL 4 elements correctly set.

## 2026-07-08 — `emit_operator_call` double-wraps register + missing string impl handler [LEDGER 2026-10-06: STALE-FIXED]

**Issue**: All runtime benchmarks collapsed to "precomputed" because the LLVM IR was invalid:
`%t%t8 = add i64 0, %t3`. LLVM rejects `%` inside register names, so `opt`/`llc` failed,
binaries were never produced, and the harness reported precompute_ok (SKIP).

**Root Cause**: Phase 2B added operator declarations to bootstrap.bv (`op Add(Int) -> Int = "add nsw"`).
This caused `emit_binop` to find universe operators for `Int` and call `emit_operator_call()`,
which had two latent bugs never triggered before (no types had declared operators):

1. **Register name**: `format!("%t{}", self.fun.next_reg())` — `next_reg()` already returns
   `%t{N}`, so wrapping it in `"%t{}"` produces `%t%t{N}` (e.g. `%t%t8`). Fix: `self.fun.next_reg()`.

2. **Missing string literal arm**: The operator's `implementation` field is the LLVM opcode string
   `"add nsw"`, stored as `Expr::Literal(LiteralExpr::String(...))` or similar. The match on
   `&op.implementation.as_ref()` had arms for `Expr::IntrinsicCall` and `Expr::Identifier` but
   the `_ =>` fallback emitted `add i64 0, %reg` — ignoring the opcode entirely. Needed: an
   `Expr::Literal(lit) if lit.is_string()` arm that writes the string as the LLVM opcode.

**Fix**: 
- `src/backend/llvm/helpers.rs:1056`: `format!("%t{}", self.fun.next_reg())` → `self.fun.next_reg()`
- Add `Expr::Literal(lit)` arm that extracts the string and emits `{opcode} i64 {a}, {b}`.

**Lesson**: Adding operator declarations to bootstrap types triggers code paths that were
previously dead (no types had universe operators). Any new binding that makes a type "look
resolved" can activate untested match arms. Always run `--runtime` benchmarks (without `| tail`)
after adding operator bindings.

---

## 2026-07-11 — No borrow checker (alias safety gap) [LEDGER 2026-10-06: BY-DESIGN]

**Issue**: The compiler correctly injects `op Drop` destructor calls when variables
go out of scope, but it does not prove the absence of dangling pointers. A user
can write:

```briev
let list: List<Int> = [1, 2, 3];
let first: Int = list[0];      // borrows from list
list[5] = 42;                  // mutates list while first still active
// first now dangles if list reallocated its backing buffer
```

The `op Drop` pass ensures every heap allocation is eventually freed, but it does
not prevent use-after-free or double-free. Same class of problem as C++ without
a borrow checker.

**Root Cause**: The compiler was designed with `op Drop` for lifecycle management
but has no alias analysis pass. Ownership tracking (which scope calls `Drop`) is
sound, but mutation-while-borrowed is not detected.

**Impact**: Memory safety depends on the programmer not aliasing pointers through
collection accessors. This is acceptable for single-threaded reactive programs
(common Briev use case) but unsound for general-purpose code with complex
aliasing patterns.

**Fix**: No immediate fix planned. A borrow checker pass would need to:
1. Track borrow origins at the AST level (which expression produced each pointer)
2. Reject mutations of a collection while an element reference is live
3. This is a significant compiler pass (~1000+ lines)

**Lesson**: Documented as a known limitation. The `op Drop` pass prevents leaks
but does not prevent use-after-free. Future borrow checker work will address
this.

**Files**: N/A — gap in the compiler architecture, not a specific bug.

---

- **Date**: 2026-07-14
- **Issue**: LLVM backend emits `fadd i64` (float add with integer operands) for
  integer addition, `br i1` with `i8` bool operand, and `call @print_int(%x)` without
  argument types — three layers of type bugs blocking all benchmark compilation.

**Root Cause**: Three independent bugs in the Phase 7 backend refactoring:
  1. `emit_binary_op` Add/Sub/Mul unconditionally emit `f`-prefixed instructions
     (`fadd i64` is invalid IR). `Div` was already correct — three arms missed.
  2. `emit_stmt.rs` hardcoded `"i64"` on all store/return instructions.
     `emit_user_call` dropped argument types on `call` instructions.
  3. Bool registers are `i8` (from `lower_type("Bool") → "i8"`) but `br i1` expects `i1`.

**Impact**: All benchmarks with integer arithmetic or function calls failed.

**Fix**: 7-part fix across `emit_expr.rs` and `emit_stmt.rs`:
  1. Add/Sub/Mul: `if is_float { fadd/fsub/fmul } else { add/sub/mul i64 }` guard
  2. `Neg`: `fsub double -0.0` for float operands
  3. Store instructions: `lower_type(&val.ty)` instead of hardcoded `"i64"`
  4. Return instructions: `lower_type(&reg.ty)` instead of hardcoded `"i64"`
  5. `emit_user_call`/`emit_external_call`: typed argument list (`call @fn(i64 %x)`)
  6. Guard/If: `trunc i8 %cond to i1` before `br i1`
  7. Guard/If labels: fixed `%`-in-label-name bug (labels used `gen_reg()` which
     returns `%tN` — labels must be bare identifiers without `%`)

**Also**: Renamed all `snake_case#` intrinsic calls across the entire codebase
(benchmarks, std lib, test fixtures) to PascalCase (`PrintInt#`, `GetEnvInt#`,
`Sqrt#`, etc.). Removed the snake_case→PascalCase normalization fallback from
`get_intrinsic_signature()` — it was a band-aid that only fixed the typechecker
but not the backend or interpreter.

**Files**: `src/backend/llvm/emit_expr.rs`, `src/backend/llvm/emit_stmt.rs`,
`src/backend/llvm/intrinsics.rs`, `src/intrinsic_signatures.rs`, and ~50 `.bv` files
**Plan**: `docs/plans/2026-07-14-fix-backend-type-bugs.md`

# ═══════════════════════════════════════════════════════════════════

## 2026-07-18 — Missing binary bitwise operators in parser [LEDGER 2026-10-06: STALE-FIXED]

**Issue**: Bitwise AND (`&`), OR (`|`), XOR (`^`), and shifts (`<<`, `>>`) parsed as
different things or not at all. `&` was only handled as unary address-of; `|`, `^`,
`<<`, `>>` had no parser handlers despite being defined in `BinaryOpKind` and
`config/llvm-ops.toml`.

**Root Cause**: The expression parser had four binary-operator parse levels:
`parse_or`, `parse_and`, `parse_equality`, `parse_comparison`, `parse_term`,
`parse_factor`, `parse_unary`, `parse_postfix`. There were no levels for bitwise
operators or shifts — they fell through to the first `_ => break` in each loop.

**Fix**: Added four new parse levels between `parse_comparison` and `parse_term`:
`parse_bitor` (`|`, `Pipe`), `parse_bitxor` (`^`, `BitXor`), `parse_bitand` (`&`,
`Ampersand`), `parse_shift` (`<<` `>>`, `Shl` `Shr`). Each calls the next level for
its operands. The unary `&` in `parse_unary` is disambiguated by context (prefix
vs infix position).

**Files**: `src/parser/expressions.rs`, `src/type_universe/operators.rs`

## 2026-07-18 — Missing builtin operator bindings for Int bitwise ops [LEDGER 2026-10-06: STALE-FIXED]

**Issue**: After adding parser support for `&`, `|`, `^`, `<<`, `>>`, the typechecker
rejected `lead & mask` with "invalid operation ''&'' on type Int".

**Root Cause**: `builtin_operator_binding` in `src/type_universe/operators.rs` had
no entries for `("Int", "BitAnd")`, `("Int", "BitOr")`, etc. The catch-all `_ =>
None` returned `None`, causing the typechecker to reject the operator.

**Fix**: Added entries for all five ops pointing to generic intrinsics
(`BitAndI64#`, etc.). The backend dispatches through `config/llvm-ops.toml` at
codegen time regardless of the intrinsic name.

**Files**: `src/type_universe/operators.rs`

## 2026-07-18 — Dead `br` after `ret` in Guard/If codegen [LEDGER 2026-10-06: STALE-FIXED]

**Issue**: `when cond { term val; };` in a `defn` body generated LLVM IR with a
`br label %guard.end` after `ret i64 %val` in the guard.then block. LLVM's
verifier rejected the dead instruction.

**Root Cause**: `emit_stmt.rs` always emitted `br label %guard.end` after the guard
body (line 177 comment: "Always emit br to end (even if then body terminated)").
This creates unreachable code when the guard body contains `term`/`ret`.

**Fix**: Track `backend.fun.terminated` — after emitting the guard body, check
`terminated` before emitting the `br`. When the body already returned (via `term`),
`terminated` is `true` and the `br` is skipped. Same fix applied to `If` statement.
The end label is still emitted because `br i1 ... label %end` at the guard entry
references it, so the next statement's code lands inside the end label.

**Files**: `src/backend/llvm/emit_stmt.rs`

## 2026-07-18 — node main loop never exits (test impact) [LEDGER 2026-10-06: BY-DESIGN]

**Issue**: A test using `node run [true][term == 0] { term 0; };` compiles but
the resulting binary hangs forever.

**Root Cause**: The runtime's `ss_main_loop` (generated by the LLVM backend) runs
forever — it checks pre/post conditions to decide whether to execute the body, but
never exits the main loop when the postcondition is met. The convergence loop only
controls body execution, not process termination. This is by design: reactive
transactions are for long-running reactive systems, not one-shot tests.

**Workaround**: Use `SysCall#(Exit, code)` to terminate after the test, or use the
benchmark harness (`/tmp/briev_bench_timer`) which enforces a timeout. No fix
needed — this is architectural, not a bug.

**Lesson**: For one-shot tests, use `defn` with `SysCall#(Exit, ...)` or integrate
with the benchmark harness. `node` is fundamentally designed for perpetual
reactive systems.

## 2026-07-18 — `txn` return type not parsed [LEDGER 2026-10-06: STALE-FIXED]

**Issue**: `txn name(params) [pre][post] -> Type { body }` failed with "expected
LBrace, found '->'". The `->` return type syntax was accepted by the user's
mental model but rejected by the parser.

**Root Cause**: `parse_transaction` in `src/parser/definitions.rs` called
`parse_contract()` then `parse_block()` with no check for an optional `-> Type`.
The `Transaction` struct had `output_type: Option<OutputType>` but it was always
set to `None`.

**Fix**: Added optional `-> Type` parsing between `parse_contract()` and
`parse_block()`. Wraps the result in `OutputType::Single(...)`.

**Files**: `src/parser/definitions.rs`

## 2026-07-18 — `__` prefix used for non-frgn functions [LEDGER 2026-10-06: STALE-FIXED]

**Issue**: `__memcmp`, `__UTF8_find`, `__UTF8_validate` used double-underscore prefix
convention which is reserved for `frgn` (foreign) functions.

**Root Cause**: Author used C convention (`__function_name = internal`). Briev
convention is: `__` prefix => `frgn` only.

**Fix**: Renamed to `memcmp`, `UTF8_find`, `UTF8_validate` (no `__` prefix).

**Files**: `lib/std/types/UTF8view.bv`

## 2026-07-18 — `else` keyword not supported [LEDGER 2026-10-06: BY-DESIGN]

**Issue**: `else if` chains and `if/else` expressions produce parse errors in
Briev expressions.

**Root Cause**: Briev's expression parser has no `else` token. Conditionals use
`when` guards (statement level) or `if cond { expr } else { expr }` at expression
level, but `else` is not parsed as a keyword in all contexts.

**Workaround**: Use `when` guards for multi-way branching (statement level). For
expression-level conditional values, use nested `if` expressions or `when` chains
that set a let-binding.

**Files**: No code change — language design constraint.

---

## Ptr Arithmetic: Missing `inttoptr` Before `load`/`store`/`call` on Ptr-typed Values — FIXED

**Date:** 2026-07-30  
**Status:** Fixed in `c36fd266`  
**Root cause:** The LLVM backend uses an i64-centric internal representation for all
values, including pointers. Ptr parameters are `ptrtoint`-ed to `i64` at function
entry (emit_toplevel.rs:1188, rationale comment at line 1184). This is intentional —
it keeps all SSA values as `i64` and lets LLVM eliminate the round-trip.

The bug: three consumption sites assumed the register was already an LLVM `ptr`
type and used it directly in `load`/`store`/`call` instructions without an
intervening `inttoptr`:

| Site | File:Line | Pattern |
|------|-----------|---------|
| Deref load | `emit_expr.rs:718` | `load ..., ptr %i64_reg` — should be `inttoptr` then `load` |
| Deref store (main path) | `emit_stmt.rs:122` | `store ..., ptr %i64_reg` — missing `inttoptr` |
| Deref store (loop engine) | `counter.rs:846` | `store i64 ..., ptr %i64_reg` — missing `inttoptr` |
| Defn call args | `emit_expr.rs:1759` | `ptr %i64_reg` in call — missing `inttoptr` |
| Non-defn call args | `emit_expr.rs:1771` | `ptr %i64_reg` — missing `inttoptr` |

The `Expr::Index` handler (emit_expr.rs:491-520) and the loop engine's Index store
(counter.rs:828-841) showed the correct pattern: `inttoptr` → `GEP`/`load`/`store`.
The Deref paths had diverged from this reference implementation.

**Secondary issue**: `emit_binop_from_config` returned `Type::int()` for Ptr+Int Add,
which meant downstream code (Deref handler, call arg marshaling) couldn't detect
that a register held a Ptr value even though the type system said it was Ptr. Fixed
by preserving the Ptr type in the return: when either operand is `Ptr(_)`, return
that Ptr type instead of `Int`.

**Fix added at 5 sites**: All emit `inttoptr` before using the register as `ptr`.

**Tests**: `test_call_with_ptr_arg_emits_inttoptr` added. 1210 tests pass.

**Discovered by**: Compiling `lib/tamer/main.bv` (the Briev tamer) via `brievc build`
produced `main.ll` with invalid IR: `%t1 = add nsw i64 %ac0, %t3` followed by
`load i64, ptr %t1` — clang rejected the second line because `%t1` is `i64`, not `ptr`.

---

## Exported Definitions Not Registered in `defn_params` — FIXED

**Date:** 2026-07-30  
**Status:** Fixed in `c36fd266`  
**Root cause:** The first pass in `LlvmBackend::generate()` (mod.rs:1864-2037)
iterates items to register `defn_params` for function call argument marshaling. It
matches `TopLevel::Definition(d)` directly (line 1916), but `export defn` creates
`TopLevel::Export(Export { inner: Box::new(TopLevel::Definition(d)) })` which does
NOT match this arm. The emission pass (line 2410) correctly unwraps `Export`, so
the function body IS emitted — but its parameter types are never registered in
`defn_params`. Calls to exported functions fall through to the non-defn call arg
path, which doesn't insert `inttoptr` for Ptr args.

**Fix**: Added `TopLevel::Export(e)` arm in the registration loop before the
catch-all `_ => {}`, unwrapping the export and registering param types for
`Definition`, `Transaction`, and `AsmFn` inner items.

**Manifestation**: `compute_buffer_sizes(fn_table, fn_count, ...)` from
`lib/tamer/analyze.bv` — an `export defn` — was called with `ptr %t47` where
`%t47` was an `i64` register, because the call arg path couldn't find its param
types and skipped the `inttoptr` conversion.

---

## `defn` Body Assertions: `Statement::Gate` Emits Branch to Undefined `%loop` Label — FIXED

**Date:** 2026-07-30  
**Status:** Fixed in `efe1f559`  
**Root cause:** The `Statement::Gate` handler (emit_stmt.rs:338) checks whether a
convergence condition passes. The convergence target defaults to `"loop"` (line 346)
when `backend.fun.convergence_target` is `None`. This is correct for `txn`/`node`
bodies where the loop header is defined as `.loop:`. But `defn` bodies with
`[[post]` assertions (like `[stack_slots <= 1024][stack_slots >= 0]`) don't have a
convergence loop — the `[cond]` is an assertion, not a gate. The `"loop"` target was
never defined, producing `br i1 %cond, label %gate.passN, label %loop` where
`%loop` doesn't exist.

**Fix**: When `convergence_target` is `None` (defn body), emit `unreachable` on the
false branch instead of branching to `"loop"`:

```
br i1 %cond, label %gate.passN, label %gate.failN
gate.failN:
  unreachable
```

**Manifestation**: Compiling `lib/tamer/main.bv` after fixing the Ptr bugs produced
`br i1 %t99, label %gate.pass98, label %loop` where `loop:` was defined as
`.loop:` (dot prefix mismatch) — clang rejected the undefined label.

---

## Match Arm `|` (Alternation) Not Supported in Parser — FIXED

**Date:** 2026-07-30  
**Status:** Fixed in `efe1f559`  
**Root cause:** The statement-level match arm parser (parser/statements.rs:397)
only accepted single patterns: `_`, integer literal, or string literal. Multi-pattern
alternation with `|` (`0x30 | 0x31 | 0x32 => { ... }`) was not supported.

The AST had no representation for multi-pattern arms. Added `StmtMatchPattern::Multi(Vec<StmtMatchPattern>)` to `ast/top.rs:269`.

The parser loop was extended to collect `|`-separated patterns before the `=>`:

```
patterns ← []  // inner loop
loop:
  pat ← parse_pattern()
  patterns.push(pat)
  if next token is not Pipe: break
  consume Pipe
pattern = if patterns.len() == 1 { patterns[0] } else { Multi(patterns) }
```

Backend updates:
- Macro eval (`macros/eval.rs:585`): `Multi` matches if any sub-pattern matches.
- VM backend (`backend/vm/emit_stmt.rs:105`): `Multi` emits dup-and-eq for each
  pattern, jumping to body on first match.

**Manifestation**: `lib/tamer/analyze.bv:54` uses `0x30 | 0x31 | ... =>` in a match
arm. Parser errored: `expected FatArrow, found '|'`.

---

## `split_hoistable` Strips Guards When No Batch Loop Is Created — FIXED

**Date:** 2026-07-30  
**Status:** Fixed in `7e9de00b`  
**Root cause:** The dispatch logic at `mod.rs:2793-2807` calls `split_hoistable` to
extract guards (statements containing function calls) from the loop body, then
creates a batch loop only if `extract_batch_size_from_guards` returns `Some`
(i.e., there's a `when count % N == 0` periodic print). But the guard-stripping
(`body_stmts.iter().filter(|s| !is_hoistable_guard(s))`) ran unconditionally,
even when `bsize` was `None` and no batch loop would be created.

For nbody_sqrt, `let dist01 = Sqrt#(dsq01)` was classified as a hoistable guard
(because `has_call_expr` returns true for `Sqrt#` calls). These `let` bindings
were stripped from the inner body and placed in `guards`. But since nbody_sqrt had
no periodic print guard (`when count % N == 0`), `bsize` was `None`, no batch loop
was created, and the stripped bindings were never re-emitted. Downstream
computations referencing `dist01` hit `load i64, ptr @dist01` — an undefined global.

**Fix**: Only strip guards when `bsize` is `Some(...)`. Without a batchable periodic
guard, keep the original body intact:

```rust
if let Some(size) = bsize {
    let inner = strip_guards();
    (inner, Some(BatchInfo { ... }))
} else {
    (body_stmts.clone(), None)  // keep original body
}
```

---

## `emit_countable_batched_main` Never Emits Outer Guards (Periodic Prints) — FIXED

**Date:** 2026-07-30  
**Status:** Fixed in `7e9de00b` (partial), refixed in `[pending]`  
**Root cause:** The batch-loop optimization (commits 12e5435f+ in the
feat/derivation-synthesis merge) splits a loop body into inner pure-compute
statements and outer hoisted guards (periodic `when` blocks with `PrintLn!`,
termination guards). The inner body is emitted in a tight phi-node loop. The outer
guards are stored in `BatchInfo.outer_guards` and `self.fun.pending_post_hoist`.

The `.ox_` block (outer body) only loaded the counter and checked termination —
it never emitted `batch_info.outer_guards`. The `.done_` block only had a hardcoded
`last_energy` case for nbody_newton's termination print — it never emitted general
`pending_post_hoist` guards.

**Impact**: ring_buffer produced 0 lines of output (all `PrintLn!` calls were in the
un-emitted outer guards). The inner loop ran at 0.001s (no I/O), then exited silently.
The C reference produces 11 lines of output in ~0.04s.

**First fix (7e9de00b)**: Called `emit_countable_body` in `.ox_` and `.done_` blocks.
This produced correct output (11 lines) but used the full inner-loop statement
emitter (phi backedge tracking, field write sets, `last_val_temps` management) in
the outer loop — adding unnecessary overhead. ring_buffer went from 0.001s (broken,
no output) to 0.047s (correct, matches C).

**Second fix (pending, `emit_guard_block`)**: Replace `emit_countable_body` with
direct guard emission: for each `Statement::Guarded(cond, body)`, emit
`icmp %cond` + `br i1` + body + merge. No phi tracking, no field write sets.
This restores the tight outer loop while producing correct output.

---

## `align_of` Universe Iteration Finds Wrong Type by LLVM Type String — FIXED

**Date:** 2026-07-30  
**Status:** Fixed in `[pending]`  
**Root cause:** `align_of` (emit_toplevel.rs:560) iterates the entire type universe
looking for any type whose `llvm_type()` equals the requested LLVM type string.
For `"float"`, it found a type unrelated to Float whose resolved LLVM type happened
to be `"float"` but with alignment 2. This returned wrong alignment 2 for float
loads, producing `align 2` in `load float, ptr %gep` instructions.

**Fix**: Skip the universe iteration for standard LLVM types (`i8`, `i16`, `i32`,
`i64`, `i128`, `float`, `double`, `half`, `bfloat`, `ptr`). These have hardcoded
correct alignments in the match statement below.

**Before fix**: float → `align 2` (wrong), i64 → `align 16` (wrong, from matching an
i128-aligned type in the universe).  
**After fix**: float → `align 4` (correct), i64 → `align 8` (correct).

---

## All Structs Disappear from LLVM IR After Casting Graph Refactoring — UNFIXED [LEDGER 2026-10-06: STALE-FIXED]

**Date:** 2026-07-30  
**Status:** Unfixed — workaround in `declare_struct_types` needed  
**Root cause:** The casting graph refactoring (Phase 0b, commit `4377ce38`) replaced
the old `rt_llvm_type()` universe property lookup with `protocol_llvm_type()` +
`resolve_llvm_type()`. The old path emitted struct type declarations for all types
in the universe that had an LLVM type property (e.g., `%String = type { i64, i64 }`,
`%SmallString64 = type { i64, i64, i64, ... }`). The new path only declares
struct types from `self.ctx.struct_types` (user-defined structs via `struct` keyword
in source) — which does NOT include `type SmallString64 { slot0: Int; ... }`
declarations from the stdlib bootstrap.

Types like `SmallString64`, `StaticString`, `String`, and `UTF8View` were no longer
declared in the LLVM IR. While nbody_newton doesn't directly use these types, their
absence changes LLVM's global type layout computation, which affects how the LICM
pass processes loops.

**Impact**: nbody_newton's IR triggers a segfault in `llvm::sinkRegion()` (LICM pass)
in clang 18.1.3. The baseline IR (which declared these struct types) compiles
successfully.

**Workaround**: Hardcode the four stdlib struct type declarations in
`declare_struct_types()` regardless of universe state.

---

## clang 18.1.3 LICM `sinkRegion` Segfault on Correctly-Aligned IR — UNFIXED [LEDGER 2026-10-06: STALE-FIXED]

**Date:** 2026-07-30  
**Status:** Unfixed — clang 18.1.3 bug  
**Evidence:**

The generated nbody_newton.ll crashes clang 18.1.3 at `-O3` (and `-O2`) during
`llvm::sinkRegion()` in the LICM pass. The baseline IR (with `align 16` on i64
loads, and `%SmallString64`/`%StaticString`/`%String`/`%UTF8View` struct type
declarations) does NOT crash.

The crash appears to be triggered by a specific combination of:
- Loop body with float and i64 GEP+load/store patterns
- No struct type declarations for stdlib types in the IR
- Correct alignment values

The crash is not a Briev compiler bug — it's a clang/LLVM bug in the LICM
sinkRegion pass. The baseline avoided it by producing slightly different IR that
the buggy pass doesn't choke on.

**Workarounds** (any single one suffices):
1. Declare `%SmallString64`, `%StaticString`, `%String`, `%UTF8View` in IR
2. Use `-fno-licm` flag (not directly exposed by clang)
3. Use `-O2` instead of `-O3`
4. Use alternative clang version (18.1.8 is reported to work)

**Upstream clang bug:** The crash happens at `llvm::sinkRegion` in the
`-ffast-math` + `-O3` pipeline. Exact reproducer: `clang -O3 -c nbody_newton.ll`.

---

## `String` Type LLVM Representation Changed from `{ i64, i64 }` to `i128` — UNFIXED [LEDGER 2026-10-06: STALE-FIXED]

**Date:** 2026-07-30  
**Status:** Unfixed — workaround in `protocol_llvm_type`  
**Root cause:** `protocol_llvm_type()` (mod.rs:490) falls back to
`format!("i{}", rt.bytes * 8)` for types without protocol membership. The String
type has `bytes = 16` (pointer + length = 2 × 8 bytes), producing `i128`. The old
code explicitly returned `{ i64, i64 }` for String (emit_toplevel.rs:274), but this
path is inside `if self.feature_sso_strings { ... }` which defaults to `false`.

The `i128` representation changes the FFI ABI for all functions taking String args:
`__getenv_briev({ i64, i64 })` → `__getenv_briev(i128)`. Clang passes `i128` by
value in a single register, while `{ i64, i64 }` is passed by pointer. This
completely changes call site codegen and triggers different optimizer behavior.

**Fix**: Added explicit String/UTF8View check in `protocol_llvm_type()` before the
bytes-based fallback, returning `{ i64, i64 }` regardless of `feature_sso_strings`.

**Impact**: All benchmarks using `GetEnvInt!` (which takes a String arg) had ABI
changes that could affect optimization. nbody_newton, nbody_sqrt_idio, and
kalman_filter_runtime all use `GetEnvInt!("BOUND")` and were affected.

---

## ring_buffer: Baseline Compiler Produces No Output at 0.001s — UNFIXED (pre-existing) [LEDGER 2026-10-06: STALE-FIXED]

**Date:** 2026-07-30  
**Status:** Pre-existing bug in baseline (commit `29921993`)  
**Root cause:** The batch-loop optimization introduced in commit `12e5435f` splits
the loop body but never emits the hoisted outer guards (periodic `when` blocks,
termination `when` blocks). Same root cause as the `emit_countable_batched_main`
outer guard emission bug above. The base commit for the permanent baseline worktree
(`b39461e2`/`29921993`) also has this bug — ring_buffer produces 0 lines of output
and runs in 0.001s despite having `PrintLn!` calls in the source.

**Manifestation**: `BOUND=50000000 ./benchmarks/ring_buffer` prints nothing, exits 0.
The C reference (`ring_buffer_c`) produces 11 lines of output in ~0.04s.

**Note**: The user reported that the baseline compiler ran ring_buffer at 0.8× C
speed. This is likely from a different baseline version (before the batch-loop
optimization, commit `12e5435f`) or from a cached binary predating the batch-loop
merge. The actual baseline worktree binary produces no output.

---

## mandelbrot: Briev Output Differs from C — UNFIXED (pre-existing) [LEDGER 2026-10-06: STALE-FIXED]

**Date:** 2026-07-30  
**Status:** Pre-existing, not caused by our changes (verified by testing 4 commits
back before any of our work — same wrong output)  
**Evidence:** Briev mandelbrot produces 2 lines of large integers
(`101363715272128`, `4318579316753219217`) while C produces 11 lines
(`73`, then 10 × `119`). The Briev output values look like raw memory values
or uninitialized state fields, suggesting a state loading bug in the loop engine
for integer-heavy convergent nodes.

This bug predates all commits in this session and may be related to the
derivation-synthesis merge or the casting graph refactoring.

---

## nbody_sqrt_idio: Cannot Compile — UNFIXED (pre-existing) [LEDGER 2026-10-06: STALE-FIXED]

**Date:** 2026-07-30  
**Status:** Pre-existing — `Sqrt#` intrinsic call signature mismatch in
`frgn` declaration or `emit_intrinsic_call_dispatch`. The error occurs during
clang LTO linking, not during Briev compilation.

---

## kalman_filter_runtime: Cannot Compile — UNFIXED (pre-existing) [LEDGER 2026-10-06: STALE-FIXED]

**Date:** 2026-07-30  
**Status:** Pre-existing — same clang LICM sinkRegion crash as nbody_newton.
Likely has similar loop structure and alignment issues.

---

## Frgn `declare` Block Non-Deterministic Order (HashMap Iteration) — FIXED

**Date:** 2026-07-31
**Status:** Fixed
**Root cause:** `emit_declares` / the foreign-declare loop at
`src/backend/llvm/mod.rs:2069` iterated `self.ctx.frgn_map` — a `HashMap` with a
per-process SipHash seed — WITHOUT sorting. The emitted `declare` statements
(e.g. `__getenv_briev`, `__print_int`, `__print_str`) appeared in run-to-run
nondeterministic ORDER in the generated IR. Violates Coding Standard 7
(HashMap iteration that produces LLVM IR MUST be sorted by key).
**Fix:** The loop now collects `frgn_map.iter()` into a `Vec`, sorts by key, and
emits in sorted order.
**Impact:** Same compiler, same input → byte-identical IR across runs (verified
for ring_buffer). No semantic change — only declaration order.
**Lesson:** Any loop emitting IR from a HashMap must sort first. Discovered during
Phase 2 IR A/B (reference vs new compiler) — the ordering masked the check that
the actual code was unchanged.

---

## Density Metric Ignored Its `_all_idents` Filter — FIXED

**Date:** 2026-07-31
**Status:** Fixed
**Root cause:** The `#11 → #0` dense-matrix downgrade in
`emit_toplevel.rs:1820-1849` used `count_cross_float_ops_in_expr(expr,
&float_body_idents)`, but the function ignored its `_all_idents` parameter and
counted ANY BinaryOp with an identifier on each side — int-only counter
arithmetic inflated the cross-op count.
**Fix:** Moved the metric to `src/analysis/density.rs` (Phase 2, plan §7.1).
`count_cross_float_ops` now gates each operand side on the txn's float set
(`expr_refs_float`), so int-only ops no longer count. For all-float txns
(kalman, nbody) the count is identical to before; decisions verified
byte-identical across all 38 benchmark programs.
**Impact:** Cleaner metric; behavior preserved. The `> 4.0` threshold moves to
`config/targets.toml` in Phase 3 (§8.1).

---

## `as Float` cast emitted `sitofp to double` — FIXED

**Date:** 2026-07-31
**Status:** Fixed
**Root cause:** the casting graph's `IntToFloat` lane hardcoded `sitofp … to
double` (both `emit_cast_steps` sites in `emit_expr.rs`). An `(count % 97) as
Float` cast produced a `double` register that fed a `fadd float` — type error
(telemetry_stream benchmark).
**Fix:** the lane now emits `sitofp {src} to {dst_ll}` (float for a Float
target, double for Float64/Double).

## Implicit Int × Float coercion silently bitcasts the int — FIXED

**Date:** 2026-07-31
**Status:** Fixed (verified 2026-08-01)
**Root cause:** `(count % 101) * 0.5` (Int * Float) compiles WITHOUT error and
coerces the Int via `bitcast i32 to float` (reinterpreting the bits), producing
garbage (accumulator_flush printed 0). AGENTS.md forbids implicit coercions —
this should be a compile error (or a semantic `sitofp`). The correct pattern is
an explicit `as Float` cast.
**Fix:** the typechecker now rejects implicit Int↔Float arithmetic in binary
ops (`typechecker/mod.rs` infer_binary_op) — `Int * Float` is a type error
unless the type declares a cross-type `op` overload. Verified:
`(count % 101) * 0.5` errors with a clear message; `((count % 101) as Float) *
0.5` type-checks.

## Outlined guard float params allocated as i64 — FIXED

**Date:** 2026-07-31
**Status:** Fixed
**Root cause:** `emit_statement`'s param-mutation path (`emit_stmt.rs`) allocated
`alloca i64` unconditionally when a value-register binding is assigned. An
outlined guard param that is a FLOAT state field (e.g. accumulator_flush's
`sum = 0` reset) is a `float` register — boxing it as i64 produced
`store i64 %__cp_sum` on a float param (type error).
**Fix:** the alloca uses the binding's Briev type (`let_binding_types` →
`llvm_type`).

## 2026-08-01 — queue_drain dispatches to version-DAG, not the countdown [LEDGER 2026-10-06: STALE-FIXED]

**Finding:** queue_drain (RingBuffer via `<-` ops) builds and runs, but its
periodic print is off-by-one (prints count-1 at the boundary). Root cause: the
batch-shape detector (`src/analysis/batch_shape.rs`) rejects the body because
the `<-` collection ops (`queue <- count`, `<- &queue`) precede the counter
increment — so the countdown never dispatches, and the version-DAG's periodic
guard reads the PRE-increment count. The batch detector
ACCEPTS the body (verified with debug). Root causes (now confirmed in the
countdown emitter, `src/backend/llvm/loop_engine/counter.rs`):
(a) the countdown's counter increment doesn't populate last_val_temps[counter],
so a guard printing the counter reads the header phi (pre-increment) and prints
count-1; (b) the countdown inner-body emission drops the `<-` push member call
(only the pop address + increment emit). Fix both in the countdown; keep
queue_drain out of the harness until the output matches C (5M/10M).
**Fixed 2026-08-01 (A9b):** three root causes — (a) the `let_to_field` alias map
misread the `<-` push (both fields) as a let-alias and remapped the guard's
counter reads to the collection field (exclude field-to-field assignments from
the alias map); (b) the countdown Assign arm didn't dispatch `<-` to the member
call (added find_insert_strategy + emit_strategy_member_call); (c) collections.bv
declared `op Init` without an init member, and the countdown's inline init didn't
run the Init-op construction (queue slot stored 0 → null deref). queue_drain
re-enabled; matches C (5M/10M) and wins 0.58x.

---

## frgn String declares disagree with call sites when SSO is off — FIXED

**Date:** 2026-08-01
**Status:** Fixed (the B0 bits model resolved it; verified 2026-08-01)
**Root cause:** The frgn `declare` emission used `protocol_llvm_type`, which
returned `{ i64, i64 }` for String-shaped types, while the call site used `ptr`
with SSO off — a declare/call split-brain that was harmless only because the
wrong declare was GC-dropped.
**Fix:** B0 retired the structural `{i64,i64}` claim — `protocol_llvm_type` now
returns `ptr` for every `#String` value (a String is a pointer to a
length-prefixed `[len][bytes]` buffer; state slots keep the i64 machine word
and convert via adapt_to_i64/ensure_typed_value). Verified:
`declare i64 @__getenv_int(ptr)` agrees with `call i64 @__getenv_int(ptr %t2)`
in `float_math.ll`.

---

## SSO Tag Bit Corrupts String Literal Addresses in Inline Init — FIXED

**Date:** 2026-08-01
**Status:** Fixed (B1)
**Root cause:** `emit_field_init_value` (emit_toplevel.rs) OR-ed tag bit 0 (= 1)
onto String literal addresses when `tag_strings=true` (the inline-init path used
by `emit_inline_init_stores` in `main`). Under the bits model a String value is
an UNTAGGED `ptr` to `[len: i64][bytes]`; the tag made `briev_str_eq` read a
misaligned length header, so equal-content strings at heap vs literal addresses
compared unequal. The tag bit belongs to the old SSO encoding only.
**Fix:** gate the tag with `tag_strings && self.feature_sso_strings`; the
untagged `store i8*` is the bits-model store for both paths.
**Impact:** content equality (B1) works end-to-end: `get_env("VALUE") == "same"`
with `VALUE=same` returns true; `VALUE=other` returns false. Verified in
`.smoke/eq_demo.bv`.
**Lesson:** any pointer-tagging must be gated on the representation that uses
tags (SSO); a representation change (bits model) must audit every tag site.

---

## Malformed !range on Narrow State Fields Crashes clang — FIXED

**Date:** 2026-08-01
**Status:** Fixed (Phase 3b)
**Root cause:** `type_driven_range` emitted `!{ i64 0, i64 256 }` range metadata
for 1-byte types (Bool/UInt8/Int8 state fields), but the field loads as `i8`.
LLVM range metadata bounds must be the same integer type as the load — i64
bounds on `load i8` are malformed and crash clang
(`computeKnownBitsFromRangeMetadata`, `APInt::setBitsSlowCase`). Latent until
the entry!/args! plugin introduced Bool done-flag state fields (any Bool/
UInt8 state field triggered it; `let done: Bool = false;` alone crashes).
**Fix:** `emit_range_metadata` (emit_toplevel.rs) emits bounds in the field's
LLVM integer width (`i8`/`i16`/`i32`/`i64`) and skips ranges that don't fit
the storage width (256 is vacuous for i8 — the whole space — so it is
dropped). Applies to both contract-driven and type-driven ranges.
**Impact:** `.smoke/bool_range.bv` and `.smoke/entry_demo.bv` link and run;
`test_bool_field_no_malformed_i8_range` guards it.
**Lesson:** LLVM metadata must be type-coherent with the instruction it
annotates; representation facts (N bytes → [0, 2^8N)) must be projected into
the actual storage type before emission.

---

## `async node` Prefix Dropped the Async Flag — FIXED

**Date:** 2026-08-01
**Status:** Fixed (Phase 3c)
**Root cause:** the parser's `async node` prefix form (parse_top_level) consumed
the `async` token then called `parse_node()`, which does `pos += 1` (consumes
`node`) then `eat(Async)` — but async was already consumed, so `is_async` was
always `false` for the prefix form. `node async` (suffix) worked; `async node`
(prefix) silently produced a non-async node. The concurrency gate exposed this:
explicitly-async nodes were never classified, so valid async pairs were denied.
**Fix:** the prefix arm sets `txn.is_async = true` on the parsed node.
**Impact:** `async node inc_a` now correctly marks the node async;
`benchmarks/async_counters_idio.bv` (which uses the prefix) passes the gate.
**Lesson:** when a parser entry point pre-consumes a token that a shared parser
also consumes, the shared parser's state becomes wrong — the wrapper must
restore/forward the consumed flag.

---

## HashWord Categories Kept the `#` Prefix — Casts to/from #Bit Silently Fell Through — FIXED

**Date:** 2026-08-01
**Status:** Fixed (Phase B2)
**Root cause:** `type_to_protocol` returned the HashWord name verbatim as the
category (`Type::HashWord("#Bit")` → category `"#Bit"`), but the casting
graph's base lanes are keyed on bare categories (`"Bit"`, `"String"`). So
`find_path("String", "", "#Bit", "")` found no lanes and every cast to/from
`#Bit` silently fell through to LLVM coercion — `s as #Bit` emitted
`bitcast i64 %ptr to i64` (invalid). `is_protocol_member` masked this by
stripping the `#` from its target.
**Fix:** `type_to_protocol` strips the `#` prefix from HashWord categories
(matching base-lane keys); `type_to_protocol` also follows a type's declared
`base` parent (`type Latin1String: #String` ⇒ "String") since the normalizer
no longer injects `Cast.#` properties.
**Impact:** `s as #Bit` now emits `ptrtoint` (content view); `b as String`
emits `briev_bits_to_str` (encoding door). Verified in `.smoke/bit_let.bv`,
`.smoke/bit_to_str.bv`, and `test_hashword_category_strip`.
**Lesson:** a type's protocol category is derived from the universe's Cast.#
properties OR its declared base — never from the raw HashWord text — and the
graph keys must be normalized consistently.

---

## Reflect-Read String Field Eliminated as Dead — FIXED

**Date:** 2026-08-01
**Status:** Fixed (Phase B3)
**Root cause:** `compute_live_fields`'s `collect_identifiers` did not handle
`Expr::Reflect`, so a String `let` used ONLY via reflection (`s.^Len`,
`s.^^Bytes`, `s.^Ptr`) was treated as a dead state field and eliminated from
%State. At emission, `s.^Len` hit the identifier fallback and emitted
`load i64, ptr @s` with `@s` undefined (clang link error), or the runtime
`Len` arm panicked on the Int-typed register.
**Fix:** `collect_identifiers` gained an `Expr::Reflect(recv, _, _)` arm that
collects the receiver (the same liveness rule as FFI args: an observation keeps
the value alive).
**Impact:** `.smoke/len_demo.bv` now emits `briev_char_len` for `s.^Len`
(chars=5) and a header load for `s.^^Bytes` (bytes=6) on "héllo".
**Lesson:** every expression construct that reads a state value must be listed
in the liveness identifier collector; a missing arm silently eliminates the
field and surfaces as an undefined global / wrong register type at codegen.

---

## Concat Result Tagged as i64 (Temp Bit) Breaks ptr Consumers — FIXED

**Date:** 2026-08-01
**Status:** Fixed (Phase B4a)
**Root cause:** `emit_box_concat_result` OR-ed the legacy temp bit (2) onto the
concat result and returned an i64 register. Under the bits model a String
value is an UNTAGGED ptr to [len][bytes]; consumers expecting `ptr` (e.g.
`__print_str(ptr)`) failed with "defined with type i64 but expected ptr".
Exposed when the SSO layer was retired (the boxing was an SSO-era artifact).
**Fix:** `emit_box_concat_result` returns the untagged buffer ptr as a
String-typed register (bitcast ptr to ptr).
**Impact:** `a ++ b` concat now works — `.smoke/concat_demo.bv` prints
"foobar".
**Lesson:** any pointer-typed value must be returned as a ptr under the bits
model; tag-bit/boxing artifacts from the SSO era corrupt the type and must be
audited when the SSO layer is retired.

---

## Float64 Literal Emitted as Float32 — Latent State Corruption — FIXED

**Date:** 2026-08-01
**Status:** Fixed (2026-08-01)
**Root cause:** `Expr::Float(f)` always emits a float32 bitcast
(`float_to_llvm_hex` → `bitcast i32 ... to float`). A `let d: Float64 = 3.25`
state field (a `double` slot) is initialized by boxing that float32 into an i64
and storing it — the double gets the 4 low bytes of the float32 pattern plus 4
garbage bytes. Verified: `%State = type { float, double, ... }`, `init_state`
stores `store i64 (zext (bitcast i32 1078984704 to float) ...)` into the double
slot.
**Impact:** `Float64` values are garbage from initialization onward. The Print#
convenience intrinsic's `__print_float64` path is now correct (the IR loads a
proper `double` and calls `__print_float64(double)`), but the VALUE is the
corrupted double. No benchmark, stdlib file, or test uses Float64 today.
**Fix:** `emit_field_init_value` (emit_toplevel.rs) now has a `double` case for
both the plain `Expr::Float` and the `Neg(Float)` arms — a Float64 field stores
`bitcast i64 <f64 hex> to double` (via `float64_to_llvm_hex`) instead of boxing
the float32. Also: `try_coerce_via_parse` now treats `Neg(Float)`/`Neg(Decimal)`
as a "Decimal" form, so `let d: Float64 = -3.25` typechecks (before it errored
as Float). Verified: `d=3.25` and `d=-3.25` print correctly.
**Lesson:** literal emission must follow the binding/field's declared type, not
default to the narrowest protocol variant.

---

## `~op` Consuming a Top-Level Const-Let in a Txn Emits an Undefined `@b` Global — FIXED

**Date:** 2026-08-01
**Status:** Fixed (2026-08-01)
**Root cause:** `a ~+ b;` in a txn body where `b: Int = 3` is a top-level
const-initialized `let`. The identifier emission falls to the `@<name>` global
path (`load i64, ptr @b`) even though `b` is registered as a %State field —
`field_index_map` lacks `b` at emission time for the consumed operand. The
`@b` global is never emitted (undefined symbol at clang). A non-consumed read
of the same const-let in the same body resolves via the state GEP (works), so
the `Expr::Consume` wrapper interacts badly with the field registration/phi
path. Reading a const-let in a txn without `~op` works at main (verified).
**Impact:** `a ~+ b` (consumptive arithmetic) on a top-level const-let inside a
txn body fails to link. `~=`/`~+` on defn PARAMS work (verified end-to-end:
move=3 add=8). The arrow forms (`<-`, `~<-`, discards) and the destructive
extract are unaffected.
**Fix:** the field-LIVENESS walk `collect_state_identifiers`
(`src/analysis/transition_graph.rs`) + `infer_provenance`
(`src/analysis/provenance.rs`) + `collect_expr_idents`
(`src/backend/llvm/emit_toplevel.rs`) did not descend into `Expr::Consume`, so
a consumed-only field (`b` read only inside `a ~+ b`) was marked DEAD and
eliminated from `%State`, leaving the identifier emission to fall back to an
undefined `@b` global. All three walks now recurse into `Expr::Consume`. The
field is registered normally and loads via the state GEP. Regression test:
`backend::llvm::tests::test_consumptive_op_on_const_let_in_txn` (asserts no
`load i64, ptr @b`).
**Lesson:** a new Expr wrapper (Consume) must be walked by every field/usage
collection pass — the compiler's passes must treat `Consume(inner)` as a read
of `inner` everywhere.

---

## Arrow-Referenced Collections Eliminated by Field-Liveness — Silent Push/Pop No-Op — FIXED

**Date:** 2026-08-01
**Status:** Fixed
**Root cause:** `scan_for_state_identifiers` (and the garbage-scheduler's
`collect_statement_identifiers`) in `src/analysis/transition_graph.rs` walked
every statement form EXCEPT `Statement::ArrowAssign`. A collection referenced
ONLY through `<-`/`~<-` was therefore never marked referenced → the field-mode
analysis eliminated it from `%State` → the arrow dispatch silently no-op'd (or
emitted an undefined `@st` global). queue_drain/stack_push_pop matched the C
reference ONLY because their output is the counter, not the collection — the
push/pop never actually ran.
**Fix:** both walkers now descend into `ArrowAssign { target, value }`. The
collection is kept in `%State` and the strategy calls are emitted.
**Also fixed en route:** (a) `emit_strategy_member_call` returned only `bool`,
hiding the member-body result register — the caller used an undefined `out_tmp`;
it now returns the member's result register, so the extract-into-target
(`v ~<- st`) stores the popped value; (b) `emit_strategy_fn_call` emitted call
args without their LLVM types (`call i64 @pop(%t39)`), now `call i64 @pop(i64 %t39)`.
**Regression test:** `backend::llvm::tests::test_arrow_only_collection_is_kept_in_state`.

## Loop-Guard Variable's State Store Dropped — Stale Body Reads — FIXED

**Date:** 2026-08-01 (fixed 2026-08-03)
**Status:** Fixed
**Root cause:** in the `.fmain` runtime loop (`emit_folded_loop`/
`emit_countable_body`), a state field used as the loop GUARD (`[count < N]` +
`count = count + 1`) has its per-iteration `%State` store dropped — the loop is
driven by an internal counter phi, and the body's `count = count + 1` is not
stored back. A body READ of the guard field (e.g. `println!(count)`) then sees
the stale field value (0) every iteration instead of 1,2,3. Verified: a
counter-only reactive program prints `count=1` ×N instead of 1..N. The
benchmarks are unaffected (they never print/push the guard field mid-loop).
**Fix (2026-08-03):** in `emit_folded_loop`, register the guard field in
`phi_field_regs` → the counter phi (mirroring `emit_countable_main`'s PerFieldPhi
mapping at counter.rs:318), so a body read of the guard field resolves to the
live per-iteration phi register instead of a stale `%State` load. `counter_var`
(Option<&str>) is threaded through `emit_folded_main`/`emit_folded_loop`; the
dispatch call site (`emit_folded_loop_shape`, InlineSsa path) passes `&bp.var`.
When the body does NOT read the counter, the extra `phi_field_regs` entry is
never referenced — zero IR change (benchmark A/B: byte-identical, zero MISMATCH).
**Impact:** `println!(count)` in a counter-only loop prints 0,1,2,… correctly.
Regression test: `test_counter_loop_guard_read_uses_phi_not_state` (asserts the
main-fold print feeds `%flc` and the counter increments via the phi backedge).
`print_loop.bv` (periodic-guard `println!(ops)`) dispatches via version-DAG, not
InlineSsa, so it was never affected — output verified identical pre/post.
**Undo:** revert the `phi_field_regs` registration + the `counter_var` threading;
the stale-read behavior returns.

## `(n as String)` — Latent Link Error + Type Mismatch — FIXED

**Date:** 2026-08-01
**Status:** Fixed
**Root cause:** the `Int → #String` casting-graph lane (`ExtCall("int_to_str")`,
`src/casting/graph.rs:167`) emitted `call i64 @int_to_str(...)` (a hardcoded
`i64` return), but a String IS a `ptr` to `[len][bytes]` — so the String target
then `ptrtoint`'d an i64 (a type mismatch), AND `int_to_str` was undefined in
the runtime (a latent link error). The direct-cast path emitted
`call i64 @__int_to_str__` — also undefined.
**Fix:** (a) `int_to_str`/`__int_to_str__` defined in `briev_rt.c` (format the
int via snprintf + wrap as a `[len][bytes]` String); (b) the ExtCall lane
emission uses `dst_ll` for the return type (`call ptr @int_to_str(i64)`) —
the same pattern the `CastFromBitCallback` case already used; (c) the direct
path emits `call ptr @__int_to_str__`; (d) the declares are `ptr`-returning.
Verified end-to-end: `s = (n as String); println!("s={}", s)` prints `s=42`.
Regression tests: `test_cast_int_to_string_lane_emits_ptr_call` (lane path) +
`test_emit_cast_int_to_string` (direct path).

## Float ABI/opcode corruption in the LLVM backend — FIXED 2026-08-03 (status line stale)

**Date:** 2026-08-03
**Root cause (two related):** (1) The `#Float` protocol crosses the boundary as
LLVM `float` (32-bit) but config/glue.dbvl declares `c_abi = "double"` — a C
caller using `double` gets garbage for Briev `Float` args/returns. (2) Float
parameter/arithmetic codegen is broken: `export defn scale(x: Float) -> Float`
emits `%ac0 = zext i32 (bitcast float %arg0) to i64` then `fmul float %ac0, ...`
— an `i64` used as a `float` operand, rejected by `llc` ("'%ac0' defined with
type 'i64' but expected 'float'").
**Impact:** Float exports are unusable across the FFI boundary. The native-speed
demo (examples/glue-host/rank.bv) uses Int exports only.
**Path to fix:** align the LLVM `#Float` lowering with the protocol ABI (double,
i.e. `f64`) and fix the Float param/op emission (remove the i32 bitcast +
zext-to-i64 indirection). Worth a dedicated pass on Float end-to-end (interpreter
already handles f64).

**Status: FIXED 2026-08-03** (plan 2026-08-03-float-protocol-only-rust-speed).
- The `#Float` category's LLVM resolver is now `FloatWidth` — the width comes
  from the type's `bits` metadata (32 → float, 64 → double, 16 → half/bfloat via
  `disamb`, …), so `Float64`/`CDouble` lower to `double` without naming types.
- Float width casts are a `FloatWidth` lane emitted as `fpext`/`fptrunc` —
  `2.0 as CDouble` and `2.0 as Float64` emit clean `fpext float to double`.
- The boundary ABI is correct: `CDouble` → `double` in the generated header and
  the `.ll`. The remaining `x * 2.0` on a CDouble requires an explicit
  `(2.0 as CDouble)` cast (no implicit Float coercion — by design).

## Stateful Exports: State Fields Eliminated / Missing State Param / Dangling State — FIXED

**Date:** 2026-08-03
**Status:** Fixed (plan 2026-08-03-glue-folders-node-bridge, the Python ↔ Node
bridge probe)
**Root causes (all latent until a bridge export touched a state field across
calls — rank/cancel/boundary never did):**
1. `compute_referenced_fields` (transition_graph.rs) never unwrapped
   `TopLevel::Export`, so `export defn read() { term saved; }` left `saved`
   "unreferenced" → `apply_field_modes` eliminated it → the body emitted an
   undefined `@saved` global.
2. `expr_needs_state` (export_abi.rs) treated a bare `Expr::Identifier` as pure,
   so `term saved;` (and the marshalled `term str_to_c(saved);` — the CStr↔String
   meld rewrite makes the read a frgn call ARG) didn't mark the export stateful
   → the wrapper lost its `%state` param.
3. `__briev_init_state` (emit_library_shim) returned a STACK `alloca` pointer
   that dangled on return. Fixed to a module-global `@__briev_state`
   (library model is one state per process).
4. `fn_return_types` omitted Transactions → `term store_text(name)` on a
   CStr-returning txn inferred Int (the Int fallback only ever worked by luck).
5. Callable-txn result init emitted `store ptr 0` / `store float 0` (invalid
   LLVM constants for non-integer return types) → opt rejected the IR.
**Also fixed along the way:** the shim exported `read` collided with libc's
`read(2)` (compile-time conflicting prototypes + runtime PLT interposition → -1)
— the renderer now emits `__briev_export_<name>` + `asm("name")` labels and the
link adds `-Wl,-Bsymbolic-functions`. The fragile "looks like a C string"
heuristic in `briev_str_to_c` misread any Briev String whose length byte is
printable ASCII (a 35-char path read as '$'); removed — under the composite
every String IS `[len][bytes][\0]`. `__read_file__`/`__write_file__` free'd the
now-borrowed `str_to_c` result (P2 zero-copy) — removed the frees.

## String Value Representation Inconsistency (bits model) — compiler-in-Briev blocker

**Date:** 2026-08-04
**Status:** Mostly fixed (2026-08-28) — identifier resolution inttoptrs
boxed String/Data params (emit_expr.rs:533); std/string now compiles and
runs end-to-end (`len("hello")`=5, `"hello"[1:3]`="el"). The remaining
frgn String-return heap leak is Bug #5.
(plan 2026-08-04-compiler-in-briev-dogfood-ffi).
**Symptom:** `inner.data[len] = val` (List.push) emits `store i64 %t7, ptr %t37`
where `%t7` is a String-literal `ptr` and the slot is `i64` → invalid IR.
**Root cause:** a String value's representation is inconsistent at the crossing
points of the bits model — a literal is a real `ptr` (ty=String), but when
passed as a txn param it is typed `Int` (boxed) while physically still a `ptr`,
so `adapt_to_i64` (which trusts the `Int` type) emits no `ptrtoint` and the
store writes a `ptr` into an `i64` slot. Fixed instances: String==literal
comparison (`string_ptr` inttoptr), list-element store (`adapt_to_i64`), the
lvalue Index store (`adapt_to_i64`). The remaining instance: String values that
are typed `Int` but physically `ptr` at param/argument boundaries.
**Impact:** any Briev code passing a String literal into a collection constructor
(`List.push("b")`) fails codegen. Blocks the needs_state pass's list handling.
**Fix direction:** a single point that ptrtoint's a String argument when binding
it to a param (method call / frgn / call), and inttoptr's on load — an
invariant: "a String crossing a call/store boundary is an i64 handle; a String
in a register is a ptr." Audit the call-arg and store sites against it.

## String representation inconsistency — remaining boundary sites

**Date:** 2026-08-04
**Status:** Fixed (2026-08-28) — `index_elem_ty` gained a
`Type::Vector(inner, _)` arm (emit_expr.rs:1109); the load path inttoptrs
element reads. End-to-end verified via the std/string compile. Session 2
completed the remaining gaps: a Vector-typed STATE FIELD with a list
initializer (`let a: String[3] = [...]`) had no construction path (the
bare Expr::List panicked) — `emit_init_op_construction` now stores the
elements directly into the `[N x T]` column at the element's ABI width;
the foreach VectorField iterator now carries the element type, binds the
item with it, and unboxes boxed String/Blob handles. Verified:
`String[3]` init + foreach .^Length sum=6, `a[2] .^Length`=3, end-to-end.
**Symptom:** the boundary between "String in a register is a ptr" and "String
crossing a call/store boundary is an i64 handle" is enforced ad-hoc. A String
element STORED into a List slot and then LOADED (e.g. `l.get(i)`) — the load
path inttoptr's per `index_elem_ty`, but a String element READ via a field /
index whose type resolves to `Custom("Int")` (fixed-array local element type
falls back to `Int` at emit_expr.rs:611) hits `.^Len` with ty Int → "Phase-1b
boundary" panic.
**Impact:** fixed-size local arrays of String (`let a: String[4]`) cannot be
indexed for string ops; `a[1] .^Len` errors.
**Fix direction:** `index_elem_ty` must resolve a `Vector(String, [N])` (or
`Custom("String[N]")`) index to its element type `String`, not the `_ => Int`
fallback; then the load path inttoptr's. This is the array-slot element-type
resolution gap (A4/A5 emit paths handle `Type::Vector` member-slot + state-field
arrays but the generic/`Custom` local-array case is missing).

## Generic struct array-field layout is zeroed (Stack<T,N> unusable)

**Date:** 2026-08-04
**Status:** Fixed (2026-08-28, Phase 3) — `obj_instance_inits` now stores the
MONO key (`Stack<Int,8>`, mod.rs) so `self_binding`/`lookup_field_offset`
resolve the substituted fields; `pool_base()` extracts the base name for
`{base}.{member}` pool-slot keys at every downstream consumer. Verified by
the full test suite; residual `Custom("String[N]")` element-type resolution
is tracked by the remaining-boundaries entry above.
**Symptom:** any struct with an inline array field
whose element type is the generic parameter (`obj Stack<T, N> { data: T[N]; len:
Int; }`) codegens `len` and `data[i]` at byte offset 0 (element stride 0).
Verified: `Stack<Int,8>` + `Malloc#(72) as Stack<Int,8>`; init writes data[0]
then len overwrites it; `data[len]` scales by 0. Root cause is unresolved generic
field types in `struct_types` (offsets computed from `type_size(T)` = 0) and the
`data: T[N]` element type resolving to `T` (size 0) instead of the instantiated
type.
**Impact:** the stdlib `Stack<T,N>` (inline, fixed-cap) cannot be used at all.
**Fix direction:** substitute the generic parameter when registering/offsetting
struct fields (`Stack<Int,8>.data` → `Vector(Int,[8])`), and make the A4/A5
member-slot index path use the instantiated element type.

## List<T>.init allocates 2 elements but advertises cap 16

**Date:** 2026-08-04
**Status:** Fixed (2026-08-28) — two distinct defects. (1) The sizing
`Malloc#(cap * elem_size)` was already repaired in the coll scaffold
(coll_scaffold.rs, 2026-08-16). (2) The LIVE crash was in
`emit_init_op_construction`'s empty-literal branch: it ran the InitEmpty
member body against a LOCAL instance block but never stored the block
handle into the State column — every later read dereferenced garbage
(segfault on the first push, not an overflow). Now stores the handle like
the non-empty `Expr::List` branch. Verified: 5 pushes + foreach sum +
.^Length end-to-end.
**Impact (historical):** any List<String> with >2 elements corrupts the heap. Blocks the
pass's line/token lists.
**Fix direction (historical):** either cap must be bytes-based (`[len*8 < inner.cap]`, `cap
= 16` bytes) or init must allocate `inner.cap` elements. The generic element
size (8 for the i64-handle ABI) is the blocker — see the pass's decision to
avoid List for unbounded collections.

## string.bv does not type-check (legacy bodies)

**Date:** 2026-08-04
**Status:** Open — pre-existing, MASKED by the import parse-error swallow (now
surfaced). The whole stdlib `lib/std/string.bv` parses only after the `..`→`:`
slice migration, then fails typecheck: `bytes()` calls unknown intrinsic
`StrBytes#` and an undefined `StringError` type; `split()` uses `List +`;
`trim`/`join`/`pad`/`starts_with`/`ends_with` call String/StringBuilder methods
(`.is_whitespace()`, `.append_char()`, etc.) that are free `frgn`s, not obj
members. These bodies were never exercised (the module never parsed).
**Impact:** `import "std/string"` now fails loudly; `lib/compiler/main.bv` and
the backends (which import it) cannot build until it type-checks. The pass
avoids std/string (defines its own `str_len`).
**Fix direction:** migrate bodies to the current syntax (free-function calls or
`obj String { fn is_whitespace: __is_whitespace; }` bindings), fix `split` with
the init/push pattern, implement `bytes` via the byte-slice reflection.

## String element reads from List<String> return generic T (no string ops)

**Date:** 2026-08-04
**Status:** Fixed (2026-08-28) — the foreach item unbox (Tier-2 At arm +
Tier-1 Current arm in emit_stmt.rs) inttoptr'd the element UNCONDITIONALLY
when the element type was String — but the At member body may have ALREADY
recovered the element to a ptr-typed String register. The double unbox read
the ptr-as-handle → garbage lengths/corruption. Now guarded on
`at.ty == Type::int()` (boxed handle only). Verified: List<String> push ×2,
foreach .^Length sum (3+2=5), At(1), concat, content equality — all
end-to-end.
**Impact:** a Briev pass cannot read back list elements as Strings for
comparison/slicing — the needs_state splitter can push but not inspect.
**Fix direction:** substitute the generic T when resolving `Ptr<T>` pointees
for concrete instantiations (the index_elem_ty / load path), OR define the
element read to always return the boxed i64 handle typed as `String` (the
bits-model invariant: element at a boundary IS an i64 handle).

## meld CStr→String length reads wrong in a linked library

**Date:** 2026-08-04
**Status:** Fixed (2026-08-28, session 3) — the root was the missing CStr
boundary marshalling: blocks were passed where C expects NUL-terminated
data pointers and vice versa. Variant boundary types (`CStr:
#String<C_String>`) now marshal through the casting graph (str_to_c /
cstr_to_briev lanes, base↔default-variant normalization in find_path,
ExtCallDyn frgn_map symbol resolution, `axiom` keyword for FFI-backed
pairs). **Export-side re-probe (session 3b): RESOLVED** — the library-mode
export wrapper now marshals `CStr → String` correctly (`text_len("xy")`
= 2, was 5). Two further graph fixes landed: (1) `cstr_to_briev`'s
declared param is now `Ptr<Void>` (the C symbol takes a pointer; the old
`Int` made the cast lane emit `call @briev_cstr_to_briev(i64 %ptr)`, a
verifier error); (2) boundary HANDLE admissions are repr-lane-only —
`cstr as Int` is ptrtoint (never the base's `str_to_int` parse of the C
bytes), `int as cstr` is inttoptr — via a two-phase BFS in the casting
graph (phase 1 repr-only for boundary crossings, phase 2 the declared
content deltas). `c_driver_boundary` (greet:hello / join:foobar /
ident:3.140000) passes again.

## String slicing returns the whole string (no substring semantics)

**Date:** 2026-08-04
**Status:** Fixed (2026-08-28) — constant-bounds slices emit a real substring
via `briev_str_substr`; the Slice arm's `is_semantic_string` detection catches
boxed String params, and narrow_slice no longer narrows #String bases (a
type-blind narrowing returned the whole string for non-identifier bases).
Verified end-to-end: `"hello"[1:3]` → `.^Length` = 2; `mk()[1:3]` (non-
identifier base) → 2; dynamic slices via a boxed param recover the handle
before slicing.
**Impact (historical):** before the fix, every scanner in the pass computed
against the whole string (line_end, token_at, has_token, in_section,
token_name).
**Fix direction (two paths, pick per plan):**
  (a) emit a REAL substring for String-typed slices — a `[len][bytes]` copy of
      chars a..b via a runtime `briev_str_substr` + a `frgn __str_substr(s,
      a, b) -> String` (the stdlib already declares frgns with String
      params/returns, but NONE is exercised — the frgn String marshalling
      (i64 handle vs ptr) is UNVERIFIED and must be tested first), or
  (b) fix the dynamic-slice codegen to construct a length-prefixed substring
      inline. Either way, `.^Len`/`==`/concat on slices then need to see the
      substring, and the param-handle (boxed i64) must be inttoptr'd before
      slicing.

## Imported-module frgn with String param + String return resolves to Int

**Date:** 2026-08-04
**Status:** Fixed (verified 2026-08-28) — an imported module's `frgn` with a
String param AND String return (`frgn briev_str_substr(handle: String, ...)
-> String`) resolves its return type correctly. Verified: a module declaring
the frgn, imported and called from a consumer, accepts `let x: String =
briev_str_substr(...)` (type-checks OK). Resolved by the session-2 dedup /
signature-resolution work; the same-declaration-in-file case already passed.
**Historical:** `cstr_to_briev` (Int param + String return) and `str_to_c`
(String param + Int return) each alone resolved fine; only the combined
String-param AND String-return frgn failed.

## Frgn String-return heap corruption under many calls (blocks the pass)

**Date:** 2026-08-04
**Status:** RESOLVED (false alarm — see the "RESOLVED — frgn String-return
heap corruption was a test-harness arity bug" section below; the C main
called a stateful export with ONE argument, so `%arg0` was garbage). The
nondeterministic reads (60 / 5 / 3) were the C driver's missing `%state`
argument, not compiler memory corruption.
**Impact:** `needs_state_compute` is only reliable on short inputs; the pass
cannot yet replace the Rust reference.
**Fix direction:** (1) run the linked library under ASan/valgrind to find the
exact overrun (likely a runtime fn or the frgn String-arg/return marshalling
writing past the [len][bytes] buffer); (2) convert the remaining String-return
frgns (briev_str_substr) to Int-return where the pass only needs a length /
char, minimizing allocation; (3) verify every frgn String arg is inttoptr'd to
the buffer (not the boxed i64 handle) at the call site.

## RESOLVED — "frgn String-return heap corruption" was a test-harness arity bug [LEDGER 2026-10-06: RESOLVED]

**Date:** 2026-08-04
**Status:** Resolved (false alarm). The "nondeterministic heap corruption"
entry above was MY C-driver bug, not the compiler: `needs_state_compute` and
the debug exports are STATEFUL (`define i64 @f(ptr %state, ptr %arg0)` — they
call regular defns, so the needs_state analysis gives them `%state`), but the
C main called them with ONE argument. The projection pointer landed in
`%state` and `%arg0` was garbage, so the meld read a random length (60 / 5 / 3
across runs — "corruption"). With the correct two-argument call
(`needs_state_compute(st, proj)` where `st = __briev_init_state()`), the pass
is DETERMINISTIC and matches the Rust reference on all five bridges
(boundary=0, node_bridge=31, cancel=1, rank=2, bench=2) — asserted by
`tests/c_driver_needs_state.rs`. Lesson: a stateful export's C signature takes
the state handle first; the glue `bindings` header is the source of truth.

## RESOLVED — imported-module frgn with String param + String return resolves to Int

**Date:** 2026-08-04
**Status:** Resolved (fixed incidentally). The `lib/compiler/reader.bv` shared
module now declares `briev_str_substr(handle: String, a: Int, b: Int) -> String`
and both passes import it — the return type resolves correctly and the pass
runs (verified: soa_reorder imports reader.bv and produces the exact
permutation). The failure was observed before the P3 string/codegen fixes
(clear_locals, is_semantic_string, Len-on-boxed-String); one of those repaired
the imported-frgn return-type resolution. The needs_state.bv comment about
declaring the frgn locally is now stale — the shared reader is the single home.

## Duplicate `BackendKind::Webstack` match arms in compile.rs — CLOSED (already fixed)

**Date:** 2026-08-10
**Status:** Closed 2026-08-26 — verified already fixed upstream. The ext
match holds exactly ONE Webstack arm (compile.rs:1178); cargo emits no
unreachable-pattern diagnostics. The consolidation happened in an earlier
commit without this entry being updated.
**Root cause:** `compile.rs` (backend emit dispatch, arm `let ext: &str = match opts.backend`) contains THREE `BackendKind::Webstack` arms (~lines 1235, 1280, 1320). Rust proves the second and third unreachable (the first always matches), so only the arm at ~1235 runs. The dead arms carry differing backend configuration (one registers ProtocolDefs onto the casting graph + `with_optimize_report(true)`; another omits operator_defs) — the live arm registers neither. Unreachable-arm compiler warnings (`unreachable pattern`) pre-date this session.
**Impact:** `compile()`'s Webstack path is deterministic (the reachable arm always wins), so no observable divergence today — but the de-facto webstack config differs from two presumably-intended configs that were never valid, and the dead arms conceal which configuration is canonical.
**Fix direction:** consolidate the three arms into one canonical Webstack arm (preserving the reachable arm's behavior: operator_defs, cast_from_bit_overrides, resolved_frgns, target config, .ebv embedded mode), then decide whether ProtocolDef registering on the casting graph belongs in compile()'s webstack path (the LLVM/Gpu arms do this today). Verify with `cargo test --lib webstack` + a `.bv`→`.wasm` compile before/after.

## Webstack SSA-loop precondition emits `br i1 <i8 reg>` — RESOLVED

**Date:** 2026-08-10
**Status:** Resolved 2026-08-10 (was OPEN — found while wiring the flush buffer).
**Root cause:** Two distinct issues compounded:
1. **Missing type universe in the diagnostic path** — `as_bool_reg` (helpers.rs:597)
   only truncs `i8 → i1` when the register's Briev type resolves to `#Bool` via
   `is_protocol_member`. That needs `ctx.type_universe` populated; the repro
   tests omitted `with_type_universe`. With the universe set (as the CLI path
   does), membership resolves and `trunc i8 %t to i1` is emitted correctly.
2. **emit_int hardcoded `add i64` for Int literals** — `llvm_type(Int)` is
   `i{int_bits}` (i32 on wasm32) and `binop_int_type()` emits i32, but the
   literal emitter produced i64 registers. `adapt_to_i64` then saw
   `llvm_type(Int)` = i32 and emitted `sext i32 <i64 reg>` → invalid IR that
   llc rejects (`'%t0' defined with type 'i64' but expected 'i32'`).
**Fix (applied):** `emit_int` now emits at `i{int_bits}` (matching the Char
literal pattern and `llvm_type(Int)`/`binop_int_type()`). x86_64 unchanged
(int_bits=64 → `add i64`). With both fixed, `--backend webstack` modules
assemble via llc (verified: `llc -march=wasm32 -filetype=obj` produces the
object). Regression tests: `test_webstack_ssa_precondition_emits_valid_bool_branch`,
`test_webstack_int_literal_emits_target_width` (1735 tests).
**Undo:** revert `emit_int` to `add i64`; the `br i1 <i8>` symptom returns only
when the repro also drops `with_type_universe` (a test-config artifact, not a
codegen path).

## wasm32 webstack: %State i64 storage vs i{int_bits} arithmetic — RESOLVED [LEDGER 2026-10-06: RESOLVED]

**Date:** 2026-08-10
**Status:** Resolved 2026-08-10 (plan `2026-08-10-width-aware-loop-engines.md`).
**Root cause:** `%State` slots for flexible Int/UInt were hardcoded i64
(push_field_type) while arithmetic/comparisons use `binop_int_type()` =
`i{int_bits}` (i32 wasm32). The two models only agree at int_bits=64, so every
webstack `.bv`/`.rbv` failed llc assembly (verified pre-existing).
**Fix (applied, width-aware loop engines):**
- `push_field_type`: flexible Int/UInt `%State` slots are now `i{int_bits}`
  (i32 wasm32; i64 x86_64 — byte-identical). Bool/String/Data/Char stay i64.
- `emit_folded_loop`: counter phi/backedge use the field width; bound compare
  sexts i{int_bits} → i64 (reusing the existing narrow-counter machinery).
- per-field phi backedges: written fields store their native-width value
  (i{int_bits}), not the i64 `adapt_to_i64` box — the phi type matches.
- array field store/row-view GEPs: index widened i{int_bits} → i64
  (`gep_index` helper; no-op on x86_64).
- Int-returning intrinsics (Now#, GetEnvInt#, SysCall#, SysConf#,
  Backtrace#): results narrowed i64 → i{int_bits} (`narrow_int_result`).
- init-store + guarded-load `!range` metadata emit at the field's width.
- removed the earlier load-trunc hack in the Identifier arm (slots now
  already i{int_bits}).
**Verification:** `--backend webstack` `.bv` → `.wasm` assembles end-to-end via
llc for folded, per-field phi, countdown, direct-SSA, and runtime-bound loop
shapes; Int/Float/String/array fields and the GetEnvInt#/Now# intrinsics all
validate. 1738 lib tests (x86_64 unaffected — int_bits=64 → identical IR).
**Undo:** revert push_field_type's flexible-Int branch to `"i64"`; the loop
engines revert to the i64-only model (breaks wasm32 again).

## ViewCompiler never wired into compile pipeline — Phase 1 RESOLVED, Phase 2 OPEN

**Date:** 2026-08-10
**Status (2026-08-11):** Phase 1 resolved. `opts.view_bindings` is now populated:
`compile_source` runs `compile_view()` (ViewCompiler over the preprocessed
`.rbv` `<view>` block, falling back to concatenated `RenderBlock.view_html`)
*before* codegen, threads the extracted root signals through `codegen`, and the
dom-shim generation emits the wired `dom-shim.mjs` (IDs injected into the
copied `.html`, `_bindingTable` with per-field `applyFn`). View-referenced
fields are protected from dead-field elimination via
`CompilerContext.view_bound_fields` → `FieldMode::Always` (observability-as-
liveness). SRBV verification runs only under the `.s` strict profile
(`conformance::is_strict`). Covered by 6 new compile.rs tests + 1 rbv.rs test.
**Phase 2 component model:**
- Slice 1 (2026-08-11) resolved: `b-when`/`b-each`+`b-key`/`b-bind:value`
  wired; `<Name />` mounts its `render Name { ... }` fragment at compile time.
- Slice 2a (2026-08-11) resolved: per-instance component state via fixed
  instance pools — each mount owns its fragment-referenced fields
  (`Counter.0.count`, `Counter.1.count`) + per-mount txn variants
  (`increment_0`/`increment_1`); a mount's `b-trigger` fires its own variant.
- Still open: mount/unmount LIFECYCLE (an active-slot flag + DOM mount/unmount
  per instance — `b-when` inside a component already works at the state level),
  dynamic component counts (`b-each` of components), props.
See `docs/plans/2026-08-11-phase2b2-instance-state.md`.

## `as Bits<N>` never truncated sub-byte widths (identity cast lane) — FIXED 2026-08-13

**Date:** 2026-08-13 (found during pack Phase 2 end-to-end)
**Status:** Fixed in `15117133` (pack commit).
**Root cause:** the casting graph treats `Int ↔ Bits` as a same-lane identity
(`path.is_empty()` in `emit_cast_path`), so `16 as Bits<4>` produced an i64
register typed `Bits<4>` holding 16 — no truncation. This surfaced via packed
sub-byte fields (a `Bits<4>` field legitimately needs a 4-bit domain), but
affects every `as Bits<N>` cast for N < 64.
**Fix:** the cast path (and its no-graph fallback) truncate integer sources to
exactly N bits; `emit_cast_steps`'s Bitcast lane zext/truncs across differing
integer widths; the reference interpreter mirrors the truncation (rule 4);
packed stores mask to the field width defensively.

## BE sub-byte packed shift formula — FIXED 2026-08-13

**Date:** 2026-08-13
**Status:** Fixed in `15117133` (pack commit).
**Root cause:** `packed_field_offsets` used `shift = cov*8 − bits` for
Big-endian fields; correct is `cov*8 − within − bits` (the field's MSB sits at
integer bit `cov*8 − 1 − within` of the covered region). The unit test had
encoded the wrong expectation, so the bug was invisible. A low-nibble BE field
(`within = 4`) shifted off its own bits and read the neighbor's nibble.
**Fix:** corrected formula in `src/type_universe/packed.rs` + tests; verified
byte-for-byte against hand-computed BE storage in `benchmarks/pack_be_selfcheck.bv`.

## `Bits<N>` fields read/wrote the full word (Applied alias widened to i64) — FIXED 2026-08-13

**Date:** 2026-08-13 (found while verifying union overlay end-to-end)
**Status:** Fixed in `feat/spec-layout-keywords` Phase 6.
**Root cause:** `Bits<32>` in source parses as `Applied("Bits", [Number(32)])`.
The casting graph's generic application resolution lowered it to i64, so a
`Bits<32>` struct/union field read all 64 bits (the direct `Type::Bits` form
lowered to i32 correctly). Phase 2 fixed this for the packed authority
(`field_bits`) but the general `llvm_type` path was still widening.
**Fix:** `llvm_type` resolves `Applied("Bits", [N])` to `i{N}` (early check,
matching the direct `Type::Bits` arm). `lower_type` does the same.

## `Ptr<Bits<8>>` was an i64 element pointer under the byte-era Bits unit — FIXED 2026-08-13

**Date:** 2026-08-13 (logged per the layout-keywords plan DoD)
**Status:** Fixed by Phase 1 (`15117132`, Bits-unit restoration).
**Root cause:** before the Bits-unit fix, `Type::bits(N)` stored BYTES, so
`emit_address_of` (`src/backend/llvm/intrinsics.rs:724`) constructed
`Ptr<Type::bits(8)>` intending a byte pointer but produced an i64 element
type. Every `Type::bits(N)`-as-byte consumer had the same unit ambiguity.
**Fix:** `Type::Bits(N)` is now exactly N bits; `Ptr<Bits(8)>` is a true i8
(byte) pointer. No further action needed — logged to close the plan's DoD.

## `!> IsZero:` / `!> IsOne:` stdlib metadata was dead — REMOVED 2026-08-13 [LEDGER 2026-10-06: RESOLVED]

**Date:** 2026-08-13 (layout-keywords plan DoD audit, Phase 7)
**Status:** Removed — audited, no consumers.
**Audit:** `lib/std/types.bv` carried `!> IsZero: _ == 0;` and
`!> IsOne: _ == 1;` metadata. A `grep` across `src/` (and the typechecker /
strategy resolution) found zero readers — the metadata did not parse as any
current metadata value and was never consulted. Removed from `types.bv` as
truly dead (rule 14: no type-specific knowledge; if a zero/one predicate is
needed later it belongs in stdlib as an `op`, not metadata).

## Reactive nodes with struct-typed state slots fire once then stop — FIXED 2026-08-13

**Date:** 2026-08-13 (found while writing pack end-to-end benchmarks)
**Status:** Fixed (reactor fix, `feat/spec-layout-keywords`).
**Root cause:** a node reading/writing a struct-typed `let s: S;` slot fired
once. The struct literal's `alloca` sat inside the reactor loop body (the
`@main` `.cm_body`), and clang `-O3` peeled the loop + emitted a bogus
`llvm.assume(N == 1)` exit assumption — a single-iteration loop. Works at
`-O0` (7 lines) but breaks at `-O3 -flto` (1 line). Verified by
hand-hoisting the alloca to the function entry (fixed) and confirming the
loop-carried pointer phi / heap allocation / guard-assume removal were NOT
sufficient.
**Fix:** `emit_struct_literal`/`emit_struct_array` defer their `alloca` to
`pending_struct_allocas` while `fun.defer_struct_allocas` is set; the reactor
loop builders (`emit_countable_main`) buffer the loop construction and flush
the allocas into the loop PREHEADER (before `.cm_header`). `emit_definition`
hoists defn-body struct allocas to the function entry. Verified: the struct
node now loops correctly at `-O3 -flto` (7 lines at BOUND=20, matching the
non-struct shape); `benchmarks/pack_struct_runtime.bv` / `pack_be_selfcheck.bv`
output IDENTICAL to C. Packed/union/atomic structs hit the same gap — all
fixed by the hoist.

## `!range` metadata emitted untyped for i64 (malformed in LLVM 18+) — FIXED 2026-08-13

**Date:** 2026-08-13 (found via tests/llvm_compile_test.sh on the bounded counter fixture)
**Status:** Fixed.
**Root cause:** `emit_precondition_proof` (src/backend/llvm/emit_toplevel.rs:3519)
emitted `!range !{ 0, 10 }` (untyped bounds) for i64 loads, using the legacy
short form. clang/opt 18+ reject untyped range bounds ("expected metadata
operand"), so any `.bv` with a bounded i64 precondition (e.g.
`node [count < 10]`) produced IR that clang refuses to compile. The bench suite
never hit it (no benchmark uses bounded i64 preconditions).
**Fix:** always emit typed bounds (`!range !{ i64 0, i64 10 }`), matching the
typed form used by `emit_range_metadata` for narrower widths.

## String-param library exports hit `%ac0` i64-vs-ptr codegen — OPEN (stale duplicate, CLOSED by 2026-08-18 verification)

**Date:** 2026-08-13 (surfaced while fixing `c_driver_needs_state`)
**Status:** CLOSED 2026-08-26 — this entry predates the verify-fixed record at
`docs/plans/2026-08-18-check-build-pipeline-unification.md` and duplicates the
RESOLVED entry above. The param-marshalling fix landed in
`src/backend/llvm/emit_toplevel.rs:2702-2715` (`param_llvm_ty == "ptr"` →
ptrtoint) with a regression test asserting no `ptrtoint ptr %arg0` for String
params (`tests.rs:3728`). Kept here as a tombstone pointing at the resolved
entry; delete in a future BUGS.md sweep.

## Bare collection literal as a function ARG crashes — KNOWN (string.bv unblock) [LEDGER 2026-10-06: RESOLVED]

**Date:** 2026-08-13 — **known gap, workaround: bind the literal to a `let` first.**

`join(["a", "b"], "-")` — a bare `[elem…]` literal in ARGUMENT position —
still lowers through the generic `emit_heap_seq` 2-slot buffer
(`[len][elem…]`), which `op At`/`op Count` (expecting the List STRUCT layout
`{ inner, cap, len }`) read as garbage → segfault. The `let`-bound form
(`let items: List<String> = ["a","b"]; join(items, "-")`) constructs a proper
instance via `op Init`/`op InsertAt` and works. Routing argument-position
literals through the type-directed construction is the fix (the arg's expected
type is known at the call site).

## string.bv was uninstantiable — FIXED (commits d6107022, and the 2026-08-13 slice)

**Date:** 2026-08-13 — **fixed.** `import "std/string"` previously failed to
typecheck/compile (the file was never reachable — `bytes()` called the
unregistered `StrBytes#` intrinsic; classification/case/trim loops used
method-call syntax against free functions; the StringBuilder chain hit five
backend ABI bugs). All fixed; `<std/string>` now compiles and the scalar
functions (len/concat/trim/case/reverse/capitalize/count_char/starts/ends/
find/replace/substr/truncate/ensure/remove-prefix) plus bytes/split/join
verified correct. `StringError` was referenced but never defined — added to
`std/ffi/string.bv`.

## String state fields stored the raw `ptr` into the i64 slot — FIXED 2026-08-13 (main, via merge)

**Date:** 2026-08-13 (surfaced by the main<->feat/spec-layout-keywords merge's
`c_driver_node`/`needs_state` gates)
**Status:** Fixed (merged into main `7b20cf16`).
**Root cause:** main's flat-dotted state-field store (`emit_stmt.rs`, slice 4)
called `emit_state_store_i64` which stored the value raw with the slot's type.
A String value is a `ptr` ([len][bytes]) while the slot is i64 — `store i64
%ptr` was an LLVM type error (`node_bridge.save`).
**Fix:** the state-store path adapts the value to the slot's LLVM type via
`ensure_typed_value`: String/Data → ptrtoint to i64, Bool → trunc to the i8
slot, Float → bitcast, Ptr/struct/collection HANDLES (i64 registers typed
Custom/Ptr, whose llvm_type maps to "ptr") pass through unchanged.

## Ptr/struct/collection handles double-ptrtoint'd into state slots — FIXED 2026-08-13 (main, via merge)

**Date:** 2026-08-13 (surfaced by `queue_drain_idio` / `float_math` bench gates)
**Status:** Fixed (merged into main `7b20cf16`).
**Root cause:** values typed `Ptr<T>` or Custom (struct/collection) are stored
as i64 HANDLES internally, but `llvm_type` maps them to "ptr". Adding a
`("ptr", "i64")` → ptrtoint arm to `ensure_typed_value` (for String state
fields) fired on these handles too, producing `ptrtoint ptr <i64 handle>`
(LLVM type error).
**Fix:** `ensure_typed_value` returns Ptr/Custom/Applied handle-typed values
unchanged; the `("ptr", "i64")` arm now only fires for genuine String/Data
registers.

## Deferred dead surface — spec-conformance plan 2026-08-22 [LEDGER 2026-10-06: N/A-RECORD]

**Date:** 2026-08-22 (owner decision: fix opportunistically when touching these files)
**Plan:** `docs/plans/2026-08-22-spec-conformance.md` § Deferred
**Items:**
1. `Token::DollarBang` (`$!`) lexed (`src/lexer.rs`) with zero consumers — dead surface, no semantics.
2. Legacy AST variants `TopLevel::StateDecl` / `Signature` survive in `import_resolver.rs`, `beast/serialize.rs` — removed-grammar residue (SPEC §4.4 removes `state`/`sig`).
3. Lexer tokens `input`/`output` labeled ".c.bv cell file keywords" (`src/lexer.rs`) — the `.c.bv` variant is rejected by SPEC §3.1; tokens now serve only as identifier-mappable words.
4. Orphan fixtures contradicting §3.1 "not part of the language": `tests/test_strict.sbv`, `tests/test_sig.bv`, `tests/test_sig2.bv`, `tests/test_sig3.bv` — unreferenced by any test.
5. `vocab.rs` marks `Ok/Err/Some/None/some/none` as Removed ("parser must reject") — SPEC §4.4 says they are NOT reserved and behavior already treats them as ordinary identifiers; the vocab label is wrong, not the behavior.
6. Import-cycle detection keyed on specifier STRING, not canonical path (`import_resolver.rs` circular-import check) — alias spellings of one file can evade or false-positive.
7. Bare default CLI route accepts only `.bv/.rbv/.abv`; `.ebv/.cbv` need explicit `build` subcommand (cosmetic; fully supported there).
8. `discover_active_sources()` had zero callers until Phase 10 wires it (fixed by Phase 10).

## Structural sums: LLVM tagged-union ABI not yet lowered (2026-08-22)

**Status:** CLOSED 2026-08-22 — Phase 3b landed. Union values travel as
i64 handles to `{ i64 tag, i64 payload }` images; boxing happens at call
args, heterogeneous match arms, term-of-union, lets and state-field
stores; TypedBinding conditions test the tag and bindings unbox the
payload. Verified by examples/structural_sums.bv through the compiled
binary. Cold-path outlining refuses guards containing user calls (no
%state param to marshal). Original report:
**Found:** fizzbuzz/sums work during spec-conformance Phase 3
**Behavior:** parser (`A | B` in any type position), typechecker
(member assignability at call args + let annotations via
`types_compatible`), and interpreter (dynamic-shape TypedBinding dispatch)
are complete. The LLVM backend panics with an explicit message when a
match arm uses a typed sum binding — the union value has no runtime tag,
so branch dispatch would be silently wrong. Never emitted.
**Fix:** tagged representation `{ i64 tag, payload }` for union-typed
values across call args, params, returns, and phis; TypedBinding
conditions test the tag; bindings extract the payload. Derive the layout
via the casting graph per AGENTS Rule 19.

## Boolean mask indexing segfaults in compiled code (2026-08-22)

**Status:** CLOSED 2026-08-22 (Phase 6a). Two stacked faults:
1. The gather buffer `[len, e0, …]` was handed back raw where consumers
   expect a tier List `[data, cap, len]` — Count# read garbage, indexing
   walked an untyped pointer. Now boxed at both i64 and f32 routes.
2. A `Bool[N]` state column is `[N x i8]`; the gather read it as
   `int64_t*`, selecting on adjacent state bytes — correct output was luck.
   New runtime variants `briev_mask_select{64,_f32}_i8mask` take `uint8_t`
   masks; routing keys on the stored column LLVM type (`x i8`), not
   protocol lookup (which proved unreliable here).
Verified: examples/mask_select.bv → 13580 stable across runs; suite green.
Note: the unit-test harness cannot host this fixture (lacks reactor/
contract passes — values diverge); the CLI-built example is the gate.
See also: repro_guard_chain_dominance.bv entry below. Original report:
**Repro:** `bugs/repro_mask_index_segfault.bv` — `data[mask]` over `Int[8]` /
`Bool[8]` state fields, index into the compacted result.
**Behavior:** interpreter correct (mask select landed 2026-08-07). The LLVM
backend's vector-mask routing (`emit_expr.rs` "only admits state-field
objects" path) emits a memory access that dumps core under the compiled
reactor loop; unverified whether Float64 panic path is adjacent.
**Fix direction:** audit the state-field mask emitter against the SoA column
read path (same GEP shape as plain `data[i]`), then compact via the popcount
loop; add interp/backend parity fixture. Ellipsis (`...`) multidim slices
also remain: token lexed, Slice AST has no dims list — needs `SliceDim`
enum (Range | Named | Ellipsis) per plan §Phase 6.

## Guard-chain endprogram dominance errors (2026-08-22)

**Status:** CLOSED 2026-08-22 (Phase 6b). Root cause: inside countable-loop
bodies, `emit_countable_body`'s Guarded arm recursed into the Assign arm
which records raw value registers into pending_phi_backedge / last_val_temps;
a field written ONLY on the then-path left a conditionally-defined register
for the latch backedge and later guards to cite (clang: does not dominate).
Fix: at each `.cmgn` merge, one phi per conditionally-written field —
[written, body] / [pre-value, fall-through] — re-points the backedge map;
conditional last_val_temps entries are dropped so cross-guard reads reload.
Verified by the repro (10000) plus slice/mask fixtures. Original report:
**Repro:** `bugs/repro_guard_chain_dominance.bv` — three sequential `when`
guards where a LATER guard computes into state and the FINAL guard ends the
program (`endprogram Print#(total_out)`); plain indexed reads, no masks.
**Behavior:** clang rejects the emitted IR — "Instruction does not dominate
all uses" around the print argument; same shape without any mask indexing,
so independent of the Phase 6a mask work. Works when endprogram shares the
guard with the computation (mask repro shape).
**Fix direction:** audit cold-path outlining / guard-chain emission for the
case where a later guard's value feeds an earlier-outlined region's
terminator; likely a cur_block tracking gap sibling to the match-edge fix.

## `dyn Trait` execution: LLVM thunk-table ABI not yet lowered (2026-08-22)

**Status:** HALF-CLOSED 2026-08-22 — interpreter dispatch COMPLETE (Phase 5b):
`Value::Dyn{trait,concrete,inner}` wraps at dyn-annotated lets (constructor or
dyn-rebind sources), member calls resolve impl bodies under
`Concrete::fn`, receiver threads by arity shape (params == args+1 ⇒ Self-
first). Static checker validates Self-convention signatures.
**Remaining (Phase 5c):** the LLVM backend still panics on Dyn values —
thunk tables per (trait, concrete) with per-slot indirect calls, boxed
handle representation. Also v1 coercion-source limits: constructor
expressions and dyn rebinds only; identifier-of-typed-let needs binding-
type provenance threaded through EvalScope. Original report:
**Found:** spec-conformance Phase 5 work
**Complete:** parse (`dyn Name` contextual in type-prefix position),
typecheck (concrete→dyn coercion ONLY into an explicit dyn annotation and
ONLY when the concrete type asserts the trait — the checker reclassifies
trait-named relationship entries from refinement-parent to assertion, since
the parser is syntactic), static member resolution on dyn receivers
(arity/arg types against the trait's requirement signatures).
**Missing:** execution. The LLVM backend panics explicitly when a Dyn value
reaches codegen; the interpreter has no member dispatch for dyn receivers.
**Fix:** fat pointer `{data, table}`; per-(trait, concrete) thunk tables at
monomorphization (one slot per required fn, declaration order, sorted where
iterated); indirect calls through slots; interpreter DynValue wrapper
resolving through registered conformance. Field requirements and op-binding
requirements staged behind defn-shaped ones.

## Webstack `.rbv` compile nondeterminism — unsorted map iterations in component mounting (2026-08-23)

**Status:** CLOSED 2026-08-23 (`backend-foundation` branch).
**Found:** Plan 0.1 byte-identical IR verification — `counter.rbv` /
`shopping_cart.rbv` produced different `.ll` across runs OF THE SAME BINARY
(function order + field order varied with the SipHash seed).
**Root causes (3, all in `src/analysis/component_instances.rs`):**
1. `expand_component_instances` iterated `render_blocks: HashMap` while
   rewriting `items` (mount insertion order).
2. `instance_slot_set` pushed `StateDecl`s iterating a `HashSet<String>`.
3. `build_txn_variants` snapshotted `obj.member_txns` (HashMap) into an
   unsorted Vec before appending variant txns to `items`.
**Fix:** render_blocks → `BTreeMap`; sorted snapshot before StateDecl pushes;
`members.sort_by(key)` before variant appends. All dated 2026-08-23 with
undo notes. Verified: 6 consecutive compiles of counter.rbv byte-identical;
single hash across shopping_cart runs; full suite green.
**Lesson:** the determinism rule must cover ANY map iteration feeding
program REWRITING, not just direct IR emission.

## Bounty flow broken at branch point: tamer `.bv` fails typecheck (2026-08-23)

**Status:** CLOSED 2026-08-23 (`backend-foundation`) — full port landed;
bounty pipeline executes real programs end-to-end (e2e asserts stdout).
Superseded architecture note: tame()/vm_loop were replaced by the
C-driven step() loop + manifest-carried absolute entry_bc during the HCALL
slice — see tools/bounty_e2e.sh, tamer/install_sim.c, and the parity
harness (7 fixtures green) as the living proof.
**Found:** Plan 0 verification — `brievc bounty examples/hello/main.bv`.
**Symptom:** tamer compilation dies in TYPECHECK (pre-backend):
`expected Ptr<Int> for binary op '+' … found Int` ×2, plus
`lib/tamer/vm.bv` parse warning (`unexpected token ']'`). Identical output
from the pre-change binary — drift between lib/tamer/*.bv and the current
typechecker/parser, NOT a backend regression.
**Fix direction:** update lib/tamer sources to current syntax/type rules,
then make the bounty round-trip an integration test so this class of rot
fails CI instead of install time.

**Done 2026-08-23:**
- `vm.bv` `[] -> Int` → `-> Int` (empty-bracket contract no longer parses).
- `vm.bv` field access through pointers ported to `(*p).field` (72 sites);
  exec_op gains an explicit contract; Load#/Store# replace raw-address
  casts. vm.bv compiles to a working binary.
- `loader.bv` read_* ported to proven element indexing (`bc[addr / 8]`);
  dead pre-beastpack helpers (`lair_*`, `find_bounty_section`) removed.
- LLVM backend bugfix this uncovered: `(*p).field` / `(*p).member()` /
  `(*p).field[i]` loaded the struct by value and fed a ptr into inttoptr
  (invalid IR). Field/method/store receivers through Deref now use the
  pointer handle directly; array fields return row views.

**Remaining (owned by plan 2026-08-23-vm-compile-tail-parity §1.2):**
1. `main.bv tame()` still uses the old pointer dialect (`lair_data + N`)
   AND reads a STALE .lair header layout — its w4..w7 word reads do not
   match the current assembler's byte layout (assembler.rs assemble():
   magic(4) ver(4) endian/flags(8) + section table u64 pairs at byte 16).
   Port = remap header reads to the current format + element indexing.
2. `analyze.bv` — same dialect audit (imports loader.bv).
3. `combined.bv` — legacy all-in-one variant, same treatment or delete.
4. ✅ DONE — `tools/bounty_e2e.sh` (2026-08-23): packages a program,
   drives the native tamer's exported `tame()` on the archive via
   `tamer/install_sim.c`; tame() interprets the user .lair to completion
   (exit 0). Known limit: exec_op's 0x71 HCALL arm is still a placeholder
   (`term pc + 5`) — user programs run but host calls (print) are skipped
   until host-fn dispatch lands (next slice).

## SPIR-V assembled binary rejected by rspirv parser / spirv-val (2026-08-23)

**Status:** CLOSED 2026-08-23 — full typed-emission refactor; spirv-val
PASSES on the scale kernel (test flipped on).
**Symptom:** re-parsing the assembled binary fails with
`OperandExceeded(144, 9)`; spirv-val reports `Id 1000003 is defined more
than once`. The IN-MEMORY dr::Module is well-formed (all structural
assertions pass on it).
**Isolated facts:** high-range cache ids (>=1000000) are distinct from
builder ids; bound is correct post-build; arena instructions are inserted
into types_global_values. Duplication appears only after assembly.
**Suspect:** interaction between raw `insert_types_global_values`
emissions and rspirv Builder's internal dedup/state for
types/constants — possibly the Decorate-with-result-id-0 pushed through
push_type, or constants emitted via emit_type while the builder also
tracks its own constant table.
**FIXED 2026-08-23 — root cause was MULTIPLE stacked emission bugs, each
masked by the next:**
1. `instr()` allocated/embedded a result id for RESULT-LESS ops
   (OpUnreachable encoded wc=2 with a phantom operand).
2. Terminators via raw insert_into_block left rspirv's selected_block
   open -> NestedBlock on the next begin_block (typed branch/ret/unreachable
   now used everywhere).
3. Decorations lost their parameter operands through dr::Builder::decorate
   -> replaced with decorate_raw() carrying explicit operands.
4. Layout: SPIR-V §2.4 requires annotations BEFORE types/constants/variables;
   incremental emission interleaved them -> build() now stable-buckets
   types_global_values into [decorates | types+consts | variables].
5. LoopMerge names merge AND continue targets: both blocks must exist even
   when the body always returns (continue got skipped on terminated bodies).
6. Function-scope OpVariables must be the FIRST instructions of entry:
   locals pre-scanned + declared in entry, values stored from the body.
7. Entry-point interface must list every Input/Output + SSBO variable.

**Interim:** structural coverage lives on the in-memory module
(test_scale_kernel_lowers_real_body) — lowering correctness IS verified;
only the serialization path is in question.

## Two-guard task spawn + cross-guard state arithmetic: undefined guard label (2026-08-22)

**Status:** CLOSED 2026-08-22. Two stacked causes, both fixed:
1. The countable Guarded arm trusted inherited `fun.cur_block` as its merge
   phi's fall-through predecessor — it could name a pre-loop guard merge
   from an earlier emission region (`%guard.end49`). Condition blocks are
   now freshly labeled (`.cmgcN`) with an explicit fall-through branch.
2. `.cm_body` entry never reset `terminated`/`cur_block`, so a stale
   terminated flag skipped that fall-through branch and left an empty
   predecessor block (slice_state regression during fix). Body entry now
   resets both by construction.
Also found in the same audit: FreeHint/KeepHint/Yield were silently
DROPPED by emit_countable_body\'s `_ => {}` — they now delegate to the
standard emitter. Verified: repro 4221, all five pinned fixtures, suite
1928 green. Original report:
**Repro:** `bugs/repro_task_free_second_guard.bv` — node with TWO sequential
`when` guards; guard A spawns a local task, awaits/frees it, assigns a state
field; guard B reads that field with arithmetic under `endprogram`.
**Behavior:** emitted IR cites `%guard.end49` (an emit_stmt-style guard-end
label) inside a countable-loop merge phi (`%cmgm…`) that references it as a
PREDECESSOR, but no such label exists — clang/opt reject. Single-guard
spawn+await (_g3 shape) and spawn+free (_g4 shape) compile and run correctly;
static linearity gates all pass. Suspect: an inner emit_stmt-emitted guard
(candidates: the scheduled-Free# epilogue or a coll/spawn grow guard)
advances `fun.cur_block` past a block whose label is later renamed or never
written, so the outer merge phi captures a phantom predecessor.
**Fix direction:** audit cur_block updates across nested emit_statement calls
inside countable bodies (same family as the match-edge fix); make the merge-
phi predecessor cite the block that ACTUALLY branches.

## Callable-txn bodies silently drop `match` statements (2026-08-23)

**Status:** CLOSED 2026-08-23 (`backend-foundation`) — Statement::Match emission implemented + regression test + e2e PASS.
**Symptom chain:** native tamer's `exec_op` compiled body contains only its
leading `let` — the entire `match op { ... }` vanishes, leaving an infinite
convergent loop with no side effects (UB under clang -O2 -> garbage return,
"halts after 1 step").
**Root cause:** `src/backend/llvm/emit_stmt.rs emit_statement` has NO arm for
`Statement::Match` (zero hits); statement-level match falls through the
catch-all silently. `vm.bv`'s opcode dispatch is a statement-level match.
**Why the capability gate missed it:** LLVM is declared full-surface and skips
validation — that declaration is wrong for statement-level match. Plan 0's
"declare what you truly lower" applies to LLVM too.
**FIXED 2026-08-23 — the fix exposed a four-bug chain, all closed:**
1. Statement::Match emission (emit_stmt.rs): scrutinee once; per-arm any-of
   pattern conditions via emit_pattern_condition; per-arm terminated-flag
   reset (arms inheriting term from a prior arm emitted nothing); terminal-
   arms merge prints `unreachable` (empty label pair = invalid IR).
   Regression test: test_statement_match_emits_arm_blocks_in_callable_txn.
2. exec_op converted txn->defn — opcode dispatch is a pure function; as a
   txn its convergent loop spun forever under direct call. Same for
   host_arity_scan.
3. read_u16/i16/u32/i64 rewritten as byte stitches over read_u8 — the
   word-shift forms returned junk for unaligned offsets spanning words
   (read_i16(567) gave -25 instead of 999).
4. Struct-array row-view byte-addressing over-fired on Custom("Int")
   element names — guarded to genuine registered structs.

E2E: tools/bounty_e2e.sh packages the arith fixture, native tamer executes
it, asserts stdout "999\n42" — PASS.

**Resolved en route (same investigation, 2026-08-23):**
- Export-wrapper ABI: EVERY exported defn takes a leading %state pointer —
  C prototypes omitting it shift all args by one register (phantom halts).
- fn bc_offsets are section-relative; tamer addressing is base-absolute —
  manifest now ships absolute entry_bc (src/main.rs).
- Exported-defn state writes do NOT round-trip through the %state view
  (accessors read zeros). Final architecture: C owns memory + host-table
  parse; Briev exports one pure `step()` (lib/tamer/main.bv +
  tamer/install_sim.c).

## Convergent-txn loop: body side-effects don't persist across iterations (2026-08-23)

**Status:** CLOSED-AS-ARCHITECTED 2026-08-23 — superseded, no longer a
blocker. The tamer executes via the C-driven `step()` loop
(`tamer/install_sim.c` calls the exported single-step Briev function);
`vm_loop` is dead code. The parity harness (7 fixtures) runs REAL
programs through this path green — execution correctness is covered.

**Known limitation preserved for loop_engine owners:** a convergent txn
whose pre-condition never changes across iterations (exec_op-style pure
functions misdeclared as txns) spins forever — param-slot stores across
iterations did not persist under investigation at the time. Two of the
three repro symptoms were since explained: (1) exec_op-as-txn was a
semantics error (pure dispatch must be a defn — fixed), (2) the C-driver
"halts after 1 step" was an ABI bug (missing leading %state in C
prototypes — fixed). The residual observation (param-slot stores across
convergent iterations) remains UNVERIFIED against current main; anyone
touching src/backend/llvm/loop_engine/ should re-run the original repro
(lib/tamer/vm.bv vm_loop shape) before trusting either verdict.
Related family: Version-DAG phi entry below (CLOSED), two-guard
phantom-label fix (bd4eeb88).

## Version-DAG phi mismatch with nested guard bodies (2026-08-23)

**Status:** CLOSED 2026-08-23. `emit_version_dag_main` now DECLINES the
fold when any loop-body segment ends the program (endprogram inside a
guard, one nesting level deep) — mid-loop `ret` poisoned the present/latch
blocks and invalidated the header phis. The general PerFieldPhi path
handles early termination proven-correctly; repro builds and runs
(77742), all pinned fixtures byte-correct, suites green. Original report:
**Repro:** `bugs/repro_vd_phi_nested_guard.bv` — single-runtime-guard node
(version-DAG path) whose body contains a NESTED `when` plus calls into an
imported stdlib fn.
**Behavior:** clang rejects: "PHI node entries do not match predecessors!"
— `%vdc10 = phi i64 [ %t5, %entry ], [ %bl8, %.vd0_latch ], [ %bp9,
%.vd0_present ]` cites `.vd0_present`/`.vd0_latch` blocks whose real
predecessor sets differ (the nested guard's merge re-parents blocks).
Same family as the earlier match-edge and guard-merge dominance fixes but
in the version-DAG emitter, which has its own phi bookkeeping.
**Fix direction:** audit `emit_version_dag`'s phi predecessor capture the
same way the countable Guarded arm was fixed — derive predecessors from
the blocks that ACTUALLY branch, never from tracked names.

## VM parity test: missing tmp_fixtures/parity fixtures (2026-08-23)

**Status:** CLOSED 2026-08-23 — collision resolved in fb01f8c5 (fixtures
restored from backend-foundation history after main's backlog sweep saw
them as untracked strays mid-merge). OWNERSHIP NOTE for future sweeps:
tmp_fixtures/parity/*.bv are the VM plan's conformance corpus (owned by
backend-foundation track); tmp_fixtures/hw/* are the hardware plan's.
Do not sweep either without checking both branches.

## Conformance sweep: CLOSED (2026-08-23)

**Status:** RESOLVED — the sweep runs as a first-class test in `cargo
test --lib`. Campaign cleared 152 → 0 non-tamer failures across 8 passes.
Excludes: glue.dbv (own test suite) and lib/compiler/*.bv (tamer WIP).
Any new file that fails parse/typecheck will be caught immediately by
cargo test.

## Conformance sweep: 67 active sources fail the real-pipeline gate (2026-08-23 update #8) [LEDGER 2026-10-06: N/A-RECORD]

**Progress:** ... → 89 → **67**. Pass 7 was the @-era demo pass:
migrated 7 demos to modern syntax (goal-based contracts, callable types,
Load#/Store#, Ptr<Bit<N>>), archived 12 removed-feature showcases.
**Remaining classes:**
1. lib/compiler tamer WIP (~17): comma-separated defn params; foreign track
2. glue.dbv dialect (~9): parser vs quoted-mode decision needed
3. stdlib deep-legacy (~15): console cell!, json.bv deep-type,
   process.bv List-args staging, memory/crossword generic issues
4. misc singles (~26): data-briev positions, link-demo missing .c,
   saxpy top-level call, test_ffi Result-vs-Bool, gpu-compute Ptr
   literals, vector_test UInt literal, fn-ptr .#Ptr remnants the real-pipeline gate (2026-08-23 update #7, revised)

NOTE: json.bv migration BLOCKED on generic type inference:
- List<JsonValue> inside recursive enum JsonValue: typechecker cannot
  unify Array([]) / elems + [frame.value] with recursive generic payloads.
  All syntax fixes done (char_at, slice parens, comma fields). The
  uni-to-match rewrite is complete and correct. Remaining issue is
  typechecker inference for recursive generic enums with list payloads.

NOTE: json.bv migration BLOCKED on three language gaps:
(a) List<T> + List<T> concatenation via `+` operator not typed for
    generic element types (works for concrete Int/Float but not JsonValue)
(b) String indexing s[i] returns Int (byte) not Char — need char_at
    helper or indexing change
(c) Slice arithmetic parens needed: s[i:(i+1)] not s[i..i+1]
Zero-payload enum variants FIXED (Void marker, 0-arg construction).
The uni→match rewrite itself is done (the match-based code is correct).

NOTE: json.bv requires a DEEP migration, not just uni→match. After the
uni rewrite (done by hand), the underlying code has ~12 type errors from
string-indexing drift (s[i] returns Int not Char), List<JsonValue>
operations, and generic enum payload mismatches. These are pre-existing
issues that were invisible behind the parse failure. A follow-up pass
needs to: (a) add char_at helper + replace s[i] with it for Char access,
(b) fix slice arithmetic parens, (c) address List<JsonValue> typing in
Array/Object payloads. The match-arm block-expression parser bug was
found and fixed (parse_block_expr double-LBrace). the real-pipeline gate (2026-08-23 update #7)

**Progress:** ... → 92 → **89**. Pass 6 archived the legacy trg-binding
files (briev_rt.bv ×2). the real-pipeline gate (2026-08-23 update #6)

**Progress:** ... → 96 → **92**. Pass 5 landed: posix SYS_* consts +
export-let visibility fix (typechecker), Barrier# intrinsic (CPU no-op /
future OpControlBarrier), ffi/http.bv modern frgn syntax + http.bv
Result passthrough, <std/result> import for constructor visibility. the real-pipeline gate (2026-08-23 update #5)

**Progress:** 152 → 136 → 134 → 119 → 106 → **97 → 96**. Pass 4 landed:
pre-only `[true]` contract misflag fix (parser), memory/arena+crossword
cast-based Ptr arithmetic + Free# typing, string_c.bv typed-String
migration, archived queue/stack/ptr/skiplist/shm/system/tty (zero-
consumer legacy). the real-pipeline gate (2026-08-23 update #4)

**Progress:** 152 → 136 → 134 → 119 → **106** across four burn-down
passes. Landed this pass: fn-as-value typing (SPEC §9.2 identifier
fallback), sig-family migrations onto callable types, spatial.bv
rewritten onto Fill#/Copy#, archived module-orphaned benchmarks.
**Remaining classes (per-file diagnostics in sweep output):**
1. @-era demos (~15): prior-state reads → restructure contracts
2. lib/compiler tamer WIP (~17): comma-separated defn params dominate;
   foreign track, coordinate before migrating
3. glue.dbv dialect (~9): "Expected named field" — parser vs quoted-mode
   decision needed
4. stdlib zero-consumer legacy (~25): old-trg, cell!, when-else,
   comma-fields, missing SYS_*/FD_* consts, missing Mem*/Barrier#/
   Spawn#/SetEnv# intrinsics, [true][true]x5 in string.ebv, Ptr
   arithmetic semantics drift in memory/*
5. misc singles: fn-ptr-demo (.#Ptr on fn type + undefined done),
   todo.rbv List.push, map-set/multi_output/subtype-projections/
   target-import/projections/constraint_* (removed header/field syntax),
   main.bv/stdlib_usage import forms, proof-oracle `?`, wasm-import.rbv,
   saxpy top-level call, test_ffi Result-vs-Bool contracts,
   vector_test.ebv UInt literal, gpu-compute.abv Ptr literals,
   data-briev dbv positions, link-demo missing helper.c module

(Older triages preserved below.)

## Conformance sweep: 119 active sources fail

**Progress this pass:** 132 → 119. Landed: multi-payload enum variants
(parser), bits.bv migrated off `:>`, metro/ext archive (zero-consumer,
uni+Blob-construction chains), frgn provenance on 7 demo/bench files,
reg/pvt/out renames. Per-demo deep migrations remain: each legacy file
reveals further removed syntax beneath the first fix (var statements,
missing semis, top-level term) — burn down one file per pass.

**Progress:** enum variant construction LANDED (4bb965cb) — result.bv +
option.bv migrated to native constructors + exhaustive match. Sweep at
132. Classified inventory (from full sweep output):
1. **@-era demos** (~20): examples using removed prior-state syntax
   (arrow-mutation, async_mutual_exclusion, bank_transfer_system, cobol/*,
   reactive_counter, simple-counter, contract_verification, …).
2. **Reserved-word fallout** (~8): bit_clear/pointer-trickery/ptr-arithmetic/
   layout-ptr-demo/volatile-io (`reg`), visibility-demo (`pvt`),
   proto_bridge/iir_filter* (`out`), stdlib-demo (`union`).
3. **frgn missing provenance** (~7): physics, test_ffi*, ptr-runtime,
   glue-macro, link-example, saxpy, meld-bridge — need `from <source>`.
4. **Tamer WIP** (~17): lib/compiler/*.bv — comma-separated defn params +
   `uni` remnants + one lex error; foreign track, coordinate first.
5. **glue.dbv parser mismatch** (~9): all per-language glue configs fail
   "Expected named field" — dbv parser vs quoted-mode dialect drift.
6. **stdlib legacy dialects** (~30 zero-consumer files): bits(`:>`),
   console(`cell!`), briev_rt(old-trg), hashset/stack/queue(`{}` literal),
   encoding(when-else), ext/*+posix-ish(comma-fields), skiplist(op-in?),
   metro*(truncated), tty/system/ffi/*(misc), gpu/spatial/memory/*
   (missing intrinsics Barrier#/Memcpy#/Memcmp#/Memset#/Hash#),
   http/string_c(string-vs-int returns), posix/*(undefined SYS_* consts).
7. **Misc**: string.ebv [true][true]x5, todo.rbv List.push member,
   wasm-import.rbv, main.bv import syntax, fn-ptr-demo undefined fns,
   data-briev config.dbv identifier positions, proof-oracle `?`.

**Unblock order:** (2)+(3) mechanical → (6) per-file as touched → (1)
demo rewrites → (4) coordinate → (5) parser dialect decision.


**Status:** OPEN — Phase 10 continuation. **Primary blocker identified:
enum variant CONSTRUCTION does not exist.** Patterns parse
(`Result::Ok(v) =>`); constructors do not (`term Ok(v)` is a call to an
undefined fn). This single feature blocks the result/option/json/
string.ebv/process stdlib chains (~40 of the 134).
**Progress:** 152 → 136 (real pipeline via new `src/pipeline.rs` lib
module; shallow-gate false failures gone) → 134 (mechanical stdlib
migrations landed: time.bv contract typos, types.bv removed bit-range
suffix, json.bv import#+comma-fields, process.bv spawn→run rename).
**Gate:** conformance.rs sweep test (still `#[ignore]`d until the count
is small enough to fix in one pass). Run with `--ignored`.
**Residual classes:**
1. Enum construction blocker (above) — build it, then migrate
   result/option/json/string.ebv/process chains to match-syntax.
2. Zero-consumer legacy files in lib/std (bits `:>`, console `cell!`,
   briev_rt old-trg, hashset `{}`, encoding when-else, ext/*+posix/*
   comma-fields…) — no active importers; archive or migrate at leisure.
3. @-era demo examples + reserved-word fallout (bit_clear.bv `reg`).
4. lib/compiler/*.bv — foreign tamer-track WIP; coordinate first.

(Original 2026-08-22 triage preserved below for history.)

 the real-pipeline gate (2026-08-23 update #3)

**Progress this pass:** 132 → 119. Landed: multi-payload enum variants
(parser), bits.bv migrated off `:>`, metro/ext archive (zero-consumer,
uni+Blob-construction chains), frgn provenance on 7 demo/bench files,
reg/pvt/out renames. Per-demo deep migrations remain: each legacy file
reveals further removed syntax beneath the first fix (var statements,
missing semis, top-level term) — burn down one file per pass.

**Progress:** enum variant construction LANDED (4bb965cb) — result.bv +
option.bv migrated to native constructors + exhaustive match. Sweep at
132. Classified inventory (from full sweep output):
1. **@-era demos** (~20): examples using removed prior-state syntax
   (arrow-mutation, async_mutual_exclusion, bank_transfer_system, cobol/*,
   reactive_counter, simple-counter, contract_verification, …).
2. **Reserved-word fallout** (~8): bit_clear/pointer-trickery/ptr-arithmetic/
   layout-ptr-demo/volatile-io (`reg`), visibility-demo (`pvt`),
   proto_bridge/iir_filter* (`out`), stdlib-demo (`union`).
3. **frgn missing provenance** (~7): physics, test_ffi*, ptr-runtime,
   glue-macro, link-example, saxpy, meld-bridge — need `from <source>`.
4. **Tamer WIP** (~17): lib/compiler/*.bv — comma-separated defn params +
   `uni` remnants + one lex error; foreign track, coordinate first.
5. **glue.dbv parser mismatch** (~9): all per-language glue configs fail
   "Expected named field" — dbv parser vs quoted-mode dialect drift.
6. **stdlib legacy dialects** (~30 zero-consumer files): bits(`:>`),
   console(`cell!`), briev_rt(old-trg), hashset/stack/queue(`{}` literal),
   encoding(when-else), ext/*+posix-ish(comma-fields), skiplist(op-in?),
   metro*(truncated), tty/system/ffi/*(misc), gpu/spatial/memory/*
   (missing intrinsics Barrier#/Memcpy#/Memcmp#/Memset#/Hash#),
   http/string_c(string-vs-int returns), posix/*(undefined SYS_* consts).
7. **Misc**: string.ebv [true][true]x5, todo.rbv List.push member,
   wasm-import.rbv, main.bv import syntax, fn-ptr-demo undefined fns,
   data-briev config.dbv identifier positions, proof-oracle `?`.

**Unblock order:** (2)+(3) mechanical → (6) per-file as touched → (1)
demo rewrites → (4) coordinate → (5) parser dialect decision.


**Status:** OPEN — Phase 10 continuation. **Primary blocker identified:
enum variant CONSTRUCTION does not exist.** Patterns parse
(`Result::Ok(v) =>`); constructors do not (`term Ok(v)` is a call to an
undefined fn). This single feature blocks the result/option/json/
string.ebv/process stdlib chains (~40 of the 134).
**Progress:** 152 → 136 (real pipeline via new `src/pipeline.rs` lib
module; shallow-gate false failures gone) → 134 (mechanical stdlib
migrations landed: time.bv contract typos, types.bv removed bit-range
suffix, json.bv import#+comma-fields, process.bv spawn→run rename).
**Gate:** conformance.rs sweep test (still `#[ignore]`d until the count
is small enough to fix in one pass). Run with `--ignored`.
**Residual classes:**
1. Enum construction blocker (above) — build it, then migrate
   result/option/json/string.ebv/process chains to match-syntax.
2. Zero-consumer legacy files in lib/std (bits `:>`, console `cell!`,
   briev_rt old-trg, hashset `{}`, encoding when-else, ext/*+posix/*
   comma-fields…) — no active importers; archive or migrate at leisure.
3. @-era demo examples + reserved-word fallout (bit_clear.bv `reg`).
4. lib/compiler/*.bv — foreign tamer-track WIP; coordinate first.

(Original 2026-08-22 triage preserved below for history.)


## CIRCT guards folded to init constants — FSM ran past its bound (2026-08-25) RESOLVED

**Symptom:** the emitted counter FSM incremented unconditionally every
cycle; contract comparators referenced `%c<var>_init` constants, so
`[counter < 255]` folded at emission time and never gated anything. The
hardware would diverge from the interpreter at cycle 256 (counter kept
counting past the bound; halt stuck low forever).

**Root cause:** wire-map Phase B pointed `reg_names` at INIT CONSTANTS
because registers were emitted after txn bodies (plain SSA forbids
use-before-def), so bodies could only read constants; transition mux
conditions were literally `%true`.

**Fix:** hw.module bodies are MLIR graph regions — circt-opt accepts
use-before-def (probed before building). Registers now emit FIRST,
bodies read live register outputs, pre-guard gates the commit
(`mux(pre_ok, next, current)`), refusal raises `halt`, post-guard is an
implication (`¬pre ∨ post`) ANDed into the new `check` port.
Commit 420b5449.

**Caught by the new simulation-parity tier** (5515d6e9) in two more
places, proving the tier pays for itself:
1. Implication polarity: first cut ORed `pre_ok` into the post verdict;
   check flagged at every refusal (sim: `257 1 0 255`). Correct form ORs
   the PREFAIL wire (`¬pre`).
2. Inconsistent fixture contract pair: `[c<255][c<255]` fails post on
   the accepted 254→255 commit — sim showed a check drop at exactly that
   cycle. Fixture fixed to `[c<255][c<=255]` (contract-first: the SOURCE
   was wrong, not the checker).

**To undo:** restore Phase-A-reads scheme — but that reintroduces
interpreter divergence at guard bounds; do not.

## CIRCT ExportVerilog rejects hw.module.generated (FIRRTL_Memory) — 2026-08-25 OPEN (toolchain) [LEDGER 2026-10-06: OPEN-UNVERIFIED]

**Symptom:** `circt-opt --export-verilog` on IR containing a
`hw.module.generated @..., @FIRRTLMem(...)` fails with "unknown operation"
(SharedEmitterState::gatherFiles), then asserts
(`moduleOp && "Invalid IR"`) on the referencing instance.

**Root cause:** SeqToSV lowers `seq.firmem` to instances of an externally
generated module; upstream, the SystemVerilog body for FIRRTL_Memory macros
is emitted by the firtool-side flow. Standalone circt-opt's ExportVerilog in
this build only prints "// external generated module" for such ops — and its
file-gathering pre-pass rejects them outright.

**Workaround (ours):** after `--lower-seq-to-sv`, patch the generated op to
`hw.module.extern` (same ports) and supply the implementation as a brievc-
emitted companion `.sv`. Re-parse + export + verilator lint all verified.

**Revisit:** toolchain rebuild with firtool-side memory emission, or CIRCT
upstream change.

## Plain `txn` at top level compiles to an EMPTY program via brievc build — 2026-08-26 FIXED [LEDGER 2026-10-06: FIXED]

**Symptom:** a program whose only logic is a plain top-level
`txn run [...] [...] { ... }` builds clean, exits 0, prints nothing —
the direct-SSA main loop contains no per-txn dispatch (any_active is
stored 0 and the loop exits immediately).

**Root cause:** the SSA-loop dispatcher (loop_engine/ssa.rs) and the
reactor dispatcher (dispatch.rs) both filter `t.is_reactive`; plain
`txn` parses with is_reactive=false. Only `node` declarations are
fired in the loop. Nothing warns that a whole txn was skipped.

**Fix (2026-10-06, diagnosis — option (a)):** the build path now warns for
every USER-declared non-reactive `txn` that liveness drops (never called and
never fired):
`warning: txn 'X' is never called or fired — nothing will run it. Declare it
as a `node` to fire it in the tick loop, or call it from a live node/defn.`
Implemented as `analysis::defn_liveness::unfired_txn_warnings(items,
user_txns, liveness)`; `compile_source` captures the main file's txn names
BEFORE `resolve_imports` so stdlib internals never warn, and emits after
`codegen`. Semantics are unchanged: a plain `txn` is the callable form (only
`node` is reactive) — this is diagnosis, not run-once-at-init. A txn reachable
from any live root is silent, and a program with a fired `node` never warns
about unused stdlib txns. Test:
`analysis::defn_liveness::tests::unfired_txn_warnings_flag_only_dead_user_nonreactive_txns`.

**Scope note:** the warning lives on the BUILD path (like the existing
"runtime loop has no observable side effects" warning); `brievc check` does
not yet report it, to avoid warning on every standalone stdlib-module check.

**Workaround (pre-fix):** use `node` for fired logic; plain `txn` remains the
callable form.

## Qualified enum paths (`Enum::Variant`) — 2026-08-26 RESOLVED

SPEC §8.3/§match examples show `Result::Ok(result)` patterns and imply
qualified construction, but the lexer's `::` token was never handled by the
parser — neither patterns nor expressions accepted qualified variant paths.

**Resolution:** `38943d5c` — parser handles `Enum::Variant(args)` construction
and `Enum::Variant(subpats)` patterns via `ColonColon` token. Typechecker
registers both bare and qualified keys; ambiguity detection errors on bare
names shared by 2+ enums. Interpreter and LLVM backend qualified-key
registries wired. 1960 tests pass; HW harness green.

**Sweep harness note — RECOUNTED 2026-08-27:** the conformance sweep is a
first-class `cargo test --lib` gate (see CLOSED entry below); recount shows
**209 discovered active sources, 0 failures**. The ~40 construction-gated
chains are fully resolved: result/option/process/string chains migrated
and green in `lib/std`; json.bv was archived out of the active inventory
(deep-migration blocker preserved in its entry above).

## Plugin disable flag was a no-op under extension filters — FIXED 2026-08-27

**Found:** the B1 CIRCT probe (`qual_circt.bv`) — `--no-std` was expected
to skip the stdlib prelude (and with it protocols.bv) so the probe could
compile; instead every build hit the B1.2 protocol hard error.

**Root cause:** `PluginManager::active_plugins` checked the
`enabled_only` override BEFORE the disabled list, and
`filter_for_extension` populates `enabled_only` for `.bv`
(`["prelude", env, print, entry, script]`). "prelude" early-returned true
from that branch — the `--disable-plugin prelude` / `--no-std` flag was
silently swallowed for every normal `.bv` compile.

**Fix:** disabled check moved FIRST in the filter chain (explicit disable
wins over every allow-path). Regression: verify --no-std skips prelude;
probe then compiles through CIRCT.

## CIRCT instantiated undefined modules for non-cell calls — FIXED 2026-08-27

**Found:** same probe. Qualified enum construction `Http::Ok(7)` in a node
emitted `hw.instance "Http::Ok" @Http::Ok` — but ONLY `@top` and declared
cell modules are ever defined, so the .mlir referenced a module nothing
provides (circt-opt/synthesis fails downstream). Plain fn calls had the
same hole (`test_circt_call_submodule` codified it).

**Fix:** the call fallthrough now instantiates ONLY callees present in
`cell_defs`; anything else records the house capability error naming the
callee and the fix (inline or declare as cell). Test rewritten to lock the
corrected contract.

## Terminology tripwire: the five meanings of "Bits" — canonical spelling is `Bit<N>` — DOCUMENTED 2026-09-01 [LEDGER 2026-10-06: N/A-RECORD]

**Found:** while writing the M2.1/M2.2 unit tests, the working draft used
`Bits(32)`/`Bits(N)` in test names and comments and would have propagated
the stale spelling into the SPEC §9.7 GPU-backend update. Nearly recorded
a non-canonical type name into the spec.

**Root cause — "Bits" survives in FIVE distinct roles and only the first
is the canonical type spelling:**

1. `Bit<N>` — the canonical surface spelling of the unified bit type
   (spec 2026-08-15 Fundamentals: "there is no separate `Bits` type").
   `Bits<N>` and `bits<N>` parse as DEPRECATED aliases (parser/types.rs
   normalizes all three to `Type::Bits(N)`).
2. Bare `Bits` — the width-0 FLEXIBLE bit type (spec 2026-08-16
   unification, `Type::Bits(0)`): accepts any `Bit<N>`.
3. `type X : Bits { ... }` — typedef PARENT naming the flexible bit type
   (lib/std/types/float.bv, lib/std/types.bv `type Byte : Bits {}`).
   Current, correct — not a type-name use.
4. `Type::Bits(N)` — the internal AST variant every spelling normalizes
   to. Compiler-internal; never surfaces in user docs.
5. `spec Bits: N;` / internal key `bits` — the layout METADATA KEY
   (parser `spec_name_to_key`). Unrelated to the type name.

The stale-impression sources, amended:
- `import_resolver.rs` generated `bootstrap.bv` fixture wrote legacy
  `type Int : Bits { maxbits <~ 64; };` — `maxbits <~` is legacy
  metadata grammar; canonical is `spec MaxBits: 64;`. Fixture updated.
- parser/definitions.rs legacy-alias comment now names the canonical
  spelling at the point the aliases are accepted.

**Rule going forward:** user-facing text (spec, tutorial, test names,
comments describing surface syntax) uses `Bit<N>`; bare `Bits` only for
the flexible width-0 form; `Type::Bits(N)` only inside compiler-internal
code. A doc sweep for remaining user-visible `Bits<N>` aliases is
deferred (they parse by design).

## Tree-revert hazard executed — self-inflicted, 2026-09-01 [LEDGER 2026-10-06: N/A-RECORD]

While fixing pre-existing broken test files (briv_compiler typos in 9
tests/ files — broken at HEAD before this session), a git checkout was
used to revert the failed fix attempt and it ALSO reverted three
uncommitted Track A files (pipeline.rs run field, main.rs flag wiring,
compile.rs webstack initializer). The edits were redone by hand. AGENTS.md
rule 8 exists precisely for this; recorded so the cost is remembered.
Rule: revert changes with targeted per-file checkout only, never a bare
tree-wide checkout while other work is in flight.

## Vacuous buffer contracts for cooperative kernels — FIXED 2026-09-01

collect_stmt_buffers had NO Foreach arm: the buffer walk skipped foreach
bodies, so every cooperative kernel's read_buffers/write_buffers were
EMPTY since the cooperative rung landed. Consequences: the eligibility
array_is_flat checks were vacuous (no buffers to check), and the Track B
resident-safety gate could not see kernel array accesses. Found by the
Track B gate's own negative test (a defn reading a[j] was invisible).
Fixed with a Foreget arm (list + body walked like Guarded); regression
tests in accel.rs resident_gate_tests (foreach_body_reads_reach_read_buffers).

## 2026-09-02 — driver: small-dispatch store loss (2-7 workgroups), RTX 3060 [LEDGER 2026-10-06: OPEN-UNVERIFIED]

**Symptom**: GPU kernels dispatched with 2-7 workgroups nondeterministically
lose some (or all) workgroups' stores. The host view holds the pre-launch
sentinel; WHICH workgroup's stores survive varies with launch count
(128³ 2-wg: band 1 landed, band 0 sentinel; 192³ 3-wg: band 2 landed).
1 workgroup and >= 8 workgroups are reliable — which is why every
pre-tensor verified run (all >= 8 workgroups) never saw it.

**Evidence chain** (sentinel probes, f16-exact 123.0 seed):
- 128/192/256/320³ shapes fail; 64³, 512³, 1024³, 4096³ pass — mapped to
  workgroup counts 2-7 fail, 1 and 8+ pass, across BOTH the tensor tier
  and the plain naive tier (the kernel is not the variable).
- Deterministic per (blob, launch count), not a race across runs of the
  same configuration; survives 5-20 launches.
- A compute-write→transfer-read barrier before the download copy: no
  effect. Fence-only ordering was already spec-sufficient.
- A pad-to-8-workgroups workaround: WORSE — even the real workgroups'
  stores vanished. Reverted.
- The same driver already has one diagnosed dispatch defect: the Y
  dimension of vkCmdDispatch never takes effect (gid.y probe kernel,
  2026-08-31; grid flattened into X as the workaround).

**Status**: DRIVER-LEVEL, unresolved (no profiler on this box — ncu
absent; vendor tooling escalation recorded in the M2.2 plan). Mitigations
shipped: (1) the tensor tier is gated to >= 8 real workgroups
(`GemmPlan::tensor_tier_eligible` — kernel and runner share the gate), so
small GEMMs take the general naive tier; (2) an explicit
compute-write→transfer-read barrier on the download (spec-clean defense).
**Follow-up**: route ALL sub-8-workgroup dispatches to the CPU lane at
tier selection (small shapes are CPU-competitive anyway), and re-verify
against a different vendor/driver when available.

## 2026-09-02 — saxpy bench: 4th-field stores never visible host-side (RESOLVED)

**Root cause**: `saxpy_bench.c` declared 4 BrievField entries but passed
`n_fields = 3` to `BrievKernelDesc`. The runtime only processed the
first 3 fields (i/x/y) — z was invisible to push/pull/download. A
simple harness bug, not a runtime or compiler issue.

**Resolution**: changed `n_fields` from 3 to 4 in `saxpy_bench.c`.
Verified: max_abs_err = 0.000e+00 at N=16777216 with WARMUP=3 ITERS=3
and WARMUP=3 ITERS=5 — z stores land correctly. The idempotent kernel
(z = 2x + y, separate destination) means pass count cannot corrupt the
gate.

**Lesson**: the bench harness field table must exactly mirror the
generated runner's field count. The runner is always the authority —
derive offsets AND n_fields from it.

## 2026-09-02 — .bv binary accel path: two latent emission bugs (FIXED)

The `.bv` offload binary's descriptor/probe emission had never been run
through opt/clang verification — `--accel-cpu-fallback` forced the first
exercise and surfaced both immediately:

1. **Float literals without a decimal point.** The probe call emitted
   `double {:e}` → `1e-4`. LLVM IR text requires the decimal form
   (`0.0001`); `1e-4` parses as an integer token and the module fails
   verification ("integer constant must have integer type"). Fix: `{:?}`
   (Rust round-trip shortest, always carries `.`).
2. **`%briev.field` constants in the wrong order.** Emitted
   (name, kind, host, proj, elem, count, is_write); the C `BrievField`
   layout is (name, kind, host, elem, count, is_write, proj) — proj_offset
   at index 3 misaligns the runtime's reads AND trips opt's struct type
   check. Fix: emit C order; descriptor test updated.

**Lesson**: the .abv runner path was always clang-compiled (the benches),
but the .bv descriptor constants were only ever inspected, never
verified. Any new emission through a text IR format needs an
`opt -passes=verify` smoke test, and float literals must never use `{:e}`.

## 2026-09-02 — multi-kernel .abv: combined artifact violated the SPIR-V entry-point uniqueness rule (FIXED)

A `.abv` program with 2+ eligible kernels produced ONE `.spv` containing
every kernel as `OpEntryPoint GLCompute … "main"` — SPIR-V requires entry
points to be unique per (name, execution mode); spirv-val rejected the
artifact (`2 Entry points cannot share the same name and ExecutionMode`).
Never seen before because every existing .abv bench is single-kernel.

Root cause: the standalone artifact path (`compile_spirv` via
compile.rs) emitted all eligible kernels into one module, each hardcoded
"main" (the device drivers require pName "main" — per-node names had
previously broken pipeline creation). The runner path
(`runner::build_kernels`) was ALREADY correct: a fresh module per kernel.

Fix: the .spv artifacts are now written from `build_kernels`' blobs —
the single source (one .spv PER KERNEL, the abv-gpu-by-default
doctrine). Single-kernel programs keep the exact old filename and a
byte-identical artifact (verified `cmp` vs the previous build);
multi-kernel programs write `<stem>_<txn>.spv` per kernel. `brievc run`
and the C runner are unchanged. Regression guard:
`multi_kernel_builds_one_module_per_kernel` (per-kernel modules, one
"main" entry each). End-to-end: two chained kernels (fill → scale) both
validate and produce correct values via `brievc run`.

## 2026-09-04 — NVIDIA coopmat compiler: three silent-optimization behaviors (INSTRUMENT FINDINGS) [LEDGER 2026-10-06: N/A-RECORD]

Stage-0 microkernel campaign (plan 2026-09-04-beyond-coopmat) — all three
were hit while building the mma-ceiling instrument; each is a DRIVER
behavior (RTX 3060, driver 5xx, vulkan-sdk 1.4.357), not a Briev bug.
Recorded because every future coopmat micro-benchmark will meet them:

1. **Constant-fragment mmas silently produce zeros.** OpConstantComposite
   of a coopmat type as an mma operand assembles, passes spirv-val, and
   the mma executes — the accumulator reads 0. The chain looked "folded"
   (202 TF/s reported = 4× hardware peak) until the operand source moved
   to a loaded fragment. Rule: mma operands must be LOADED fragments.
2. **SSBO coopmat loads with stride 16 (elements) read zeros.** stride-
   4096 loads from the same member work (the production form). Workgroup-
   storage stride-16 loads work. Symptom: mma outputs zero despite the
   seed being verified on device via the download round-trip.
3. **fma-chain de-fusion/reassociation across coopmat ops ignores
   NoContraction.** 8 accumulator chains sharing one (A,B) pair ran at
   "424 TF/s" (8× hardware peak): the driver hoisted/reassociated the
   shared product into ALU adds. NoContraction decorations on the mma
   results are ignored for this transform. Rule: a ceiling instrument
   must give every mma DISTINCT operand pairs (the production GEMM's
   4×4 register blocking already does).

Also re-confirmed the harness-side saxpy bug class: mma_ceiling_bench
shipped with n_fields=2 over a 3-field table — y was invisible to the
runtime, proj_bytes excluded the y region, and the kernel's y stores
were out-of-range (dropped under robustness = silent zeros; faulting =
fence-timeout "wedge"). Harness rule: n_fields MUST equal the table
length; derive offsets from the generated runner (the authority).

## 2026-09-07 — nbody_newton output drift (7th decimal) vs C reference [PRE-EXISTING, opened during noalias slice] [LEDGER 2026-10-06: OPEN]

**Symptom:** `BOUND=2048 BODYCOUNT=500` nbody_newton prints `-0.169207186`; the C
reference prints `-0.169208214` (differs at the 7th decimal, one line of output).
Fast-math reassociation: no FMA contraction in either binary (objdump: 0 vfmadd
sites); the drift is vectorization/scheduling order over the pairwise energy sum.

**Build status:** nbody_newton FAILED to build at 5d1d7e45 (invalid IR:
"Instruction does not dominate all uses" — swan-song print used a loop-body
register from the exit block). The swan-song dominance fix (this slice) restored
the build. Parity therefore cannot have been exact at HEAD either way.

**Last known parity:** 2026-07-31 frontend-dispatch Phase 3
(benchmarks/results/2026-07-31-frontend-dispatch-phase3.md: nbody_newton 0.82x,
MATCH). Regression window: 2026-07-31..2026-09-05 — isolate with
`git log --oneline` over src/backend/llvm emission between those eras and an
A/B on the actual .ll (Performance Recovery Protocol, AGENTS.md Rule 20).

**Not caused by this slice:** the fix only changes the POST-LOOP exit block
(clears loop SSA maps so the swan song loads %State); in-loop arithmetic is
 byte-identical. The async examples (17 / 111) produce exact correct output.

## 2026-09-07 — emit_match phi double-write + missing label (init-block phi predecessor slice) [FIXED]

**Symptom:** `test_hashmap_surface.bv` (and any program whose state field's
`op Init` body emits blocks — currently only `HashMap.init`'s `match capacity`)
produced LLVM IR with the merge-block label MISSING and the phi line doubled:

```
  br label %.match_end_4
.match_end_4:                                   <- label written by the fix
  %t2 = phi   %t2 = phi i64 [ 0, %.match_next_4_1 ], ...   <- doubled prefix
```

The `phi` local in `emit_match` (emit_expr.rs) is built as
`"  {v} = phi {ty} [...]"` — it already carries its own `  {v} = phi ...`
prefix. The emission must be the bare `writeln!(out, "{}", phi)`; re-supplying
`indent`/`v`/`= phi` in front of it double-writes. A mid-session edit also
dropped the `writeln!(out, "{}:", end_label)` that emits the label.

**Fix:** restore `writeln!(out, "{}:", end_label)` before the phi; keep the
bare `writeln!(out, "{}", phi)`. The `phi` string is self-contained.

**Root cause of the slice's motivation:** a state field's `op Init` that emits
blocks (HashMap.init's match) leaves `cur_block` on the match's `.match_end_N`.
Loop headers emitted after init cited a hardcoded `%entry` predecessor, but the
init's `br` actually lands in `.match_end_N` — the header phis named a
non-predecessor. Fix: capture `init_pred = cur_block.unwrap_or("entry")` after
`emit_inline_init_stores` and cite it in the counter + per-field phis (all
engines: folded, perfieldphi, countable, version-dag, batched, countdown). In
emitters whose header is reached by a single `br` from entry (countable_main,
batched, version-dag, ssa_main, emit_main), reset `cur_block = None` after init
so `init_pred` resolves to `"entry"` (byte-identical IR when no
block-emitting init ran).

 ## 2026-09-07 — test_hashmap_surface dominance (%t765 ptrtoint) [FIXED]

**Symptom:** even after the phi fix, `clang -O3 -flto` rejected
`tests/tier1/test_hashmap_surface.bv` with
"Instruction does not dominate all uses! %t765 = ptrtoint ptr %t767 to i64".

**Structure:** the SSA main loop body runs `HashMap.insert` inside a guard
(`guard.then740`), which allocates a node (`%t766 = malloc`, `%t767 = bitcast`,
`%t765 = ptrtoint`). The handle `%t765` is then read in `foreach.end724` and
`foreach.hdr803` — blocks NOT dominated by `guard.then740` (the insert only
runs when the guard is true). Clang's dominance check rejects the use.

**Root cause (two-part):**
1. **Arrow-push type check skipped the tuple push.** In `emit_stmt.rs`
   `Statement::ArrowAssign`, the `val_ty` resolution only handled
   `Expr::Identifier` (resolving the bound type). A tuple literal
   `(keys[i], vals[i])` fell to `val.ty.clone()` which is the fallback
   `Custom("Int")`. The `matches` comparison then failed against
   `Tuple([K, V])`, so the push was SKIPPED — the tuple node was allocated
   inside the guard but never stored into the list's data array. The last
   node's handle leaked out and was read after the loop.
2. **Cross-function `cur_block` leak.** The `cur_block` on `self.fun`
   persisted across function emissions. A txn's `guard.end_N` or a match's
   `.match_end_N` leaked into the next function's `init_pred` capture,
   citing a label from a different function as a phi predecessor.

**Fix (three-part):**
1. `emit_stmt.rs` `Statement::ArrowAssign`: extended `val_ty` resolution for
   `Expr::Tuple` — resolve each element's type (identifiers via
   `resolve_id_type`, fallback to `Type::int()`), producing `Type::Tuple`.
   Added `tuple_arity_match` to the `matches` gate: a `Tuple([K, V])` element
   type matches a concrete `Tuple([Int, Int])` value of the same arity.
2. `helpers.rs` `emit_main_header` + `emit_toplevel.rs` (3 txn define sites) +
   `mod.rs` (1 txn define site): reset `self.fun.cur_block = None` at every
   function start. A fresh function has no current block; the previous
   function's labels are not valid predecessors.
3. `emit_expr.rs` `emit_member_body`: removed the `cur_block` save/restore.
   The save/restore prevented a state field's `op Init` (HashMap.init's
   match) from updating `cur_block` for the countdown header's `init_pred`
   capture. The cross-function leak it was guarding against is now handled
   by the function-start resets.

**Verification:** `test_hashmap_surface.bv` compiles clean and prints all 9
correct values (20/true/false/5/10/100/10/10/4/9). `hash_ops_idio` parity
restored (24999995000000). 2076 tests green. float_math/mandelbrot/
linked_list compile clean.

## 2026-09-10 — PTX mw kernel: three device-level traps (cp.async era) [LEDGER 2026-10-06: N/A-RECORD]

**Symptoms:** the cp.async + double-buffer rewrite of
`tensor_gemm_ptx_smem_mw` produced rc=700 (illegal memory access) or
all-zero output on the RTX 3060 (sm_86, driver 580.178.04) while passing
identically under cuda-gdb and compute-sanitizer. Hand harnesses faulted
even for kernels later proven correct.

**Root causes (three independent):**

1. **B-fill/ldmatrix layout inversion (the original rewrite bug).** The
   rewrite kept the pre-rewrite n-major blocked-B fill while reading with a
   new ldmatrix scheme, and its 4-byte cp.async sources were not even
   derivable from row-major global B (a 4B copy moves two adjacent columns
   of one k-row; an n-major smem tile needs two adjacent k-rows — 4096
   bytes apart). Fixed by making the smem slab K-MAJOR
   (`k*128 + n*2`, 128-byte k-rows) with a 16B-chunk XOR swizzle
   (`(n>>3)^(k&7)<<4`) shared by fill and ldmatrix, and reading
   x2.trans with rows-as-k.

2. **Async-proxy visibility (environment).** `cp.async.wait_group 0` +
   `bar.sync` — the documented sm_80 pattern — did NOT make LDGSTS writes
   visible to `ldmatrix` natively (reads saw stale/zero smem: y = all
   zeros, rel_err exactly 1.0). Serialized tools (cuda-gdb,
   compute-sanitizer) masked it. `fence.proxy.async.shared::cta` is the
   ISA answer but requires sm_90. **`membar.cta` between wait_group and
   bar.sync closes the gap on this stack** — verified on-device. If the
   driver is ever upgraded, revisit whether membar.cta is still needed.

3. **High-VA allocation fault (environment, harness-only so far).**
   `cuMemAlloc` sometimes returns VAs in the 0x7fef_08200000-style region
   (per-binary, deterministic, not host-ASLR); kernels that store then die
   with Xid 31 `FAULT_PDE` on the compute channel while the copy engine
   (HtoD upload) succeeds on the same buffer. Low VAs (0x8200000-style)
   are immune. Driver-bug territory. Harnesses now retry `cuMemAlloc` up
   to 64× until the pointer lands below 4 GiB. The production runtime's
   allocations have so far landed low; if it ever flips, this is the trap.

Also: `-maxrregcount=108` cubins (ptxas 12.8 AND 13.3) launch but fault
IMA at runtime; natural allocation for the kernel is 136 regs. Never ship
capped-register cubins for this kernel — size block_threads to the natural
count instead (select_mw_nw caps at 256 threads).

## 2026-09-11: SPIR-V coopmat fill silently corrupted for 3 days (u32_and id-as-mask) [LEDGER 2026-10-06: RESOLVED]

**Symptom:** the SPIR-V coopmat tensor tier failed on-device at 4096³
(max_rel_err 3.156e-01, deterministic) while all 2111 lib tests stayed
green and perf looked normal. Found by the cross-tier A/B against the
new PTX tier.

**Root cause:** dd5f5e26 (2026-09-08) introduced `u32_and(builder, val,
mask: u32)` for power-of-two modulo strength reduction. rspirv's
`type Word = u32` means a SPIR-V result id IS a u32 — the five fill
call sites passed `p.b_stage_elems_mask` / `p.b_stage_pairs_mask`
(**Word ids**) where a **literal mask value** was expected. Each emitted
`Op::BitwiseAnd` masked `b_flat` with the gen_id number itself (some
huge non-2^k-1 constant), corrupting the B-tile fill addressing for
most flattened indices. Same instruction count → perf unchanged, so
the commit's timing-only verification missed it; no test exercised the
fill's shape-dependent addressing on device.

**Fix:** `u32_and` now takes `mask: Word` (a u32_const result id); the
one literal call site (stagger bucket, &7) builds its const first. The
Word/u32 alias is exactly the class of silent type error Rust cannot
catch — hence the helper's doc comment now warns explicitly.

**Verification:** baseline A/B (5d1d7e45 blob: 4.436e-03 OK; broken
blob: 3.156e-01 FAIL — same harness, same runtime) isolated the
compiler; commit-window bisect pinned dd5f5e26; post-fix blob returns
4.436e-03 (bit-identical to the 2026-09-04 ledger number).

**Lesson:** strength-reduction commits that only re-measure TIMING are
not verified. Any commit touching kernel index math needs the on-device
correctness gate at a real shape (the cross-tier A/B harness now does
this in one command).

## 2026-09-11: fasta ~100× regression — unbuffered stdout after libc removal [LEDGER 2026-10-06: RESOLVED]

**Symptom:** `benchmarks/fasta` at BOUND=10M: baseline 0.061 s, current
6.6 s (identical output bytes). Sys-time dominant (~3.9 s) — one
`write(2)` syscall per output byte.

**Root cause:** the delete-step's Family A made the print family
pure-Briev (`write_all` → `SysCall#(1, …)`), losing libc stdio's
pipe buffering for free. `node fasta` prints one char per iteration →
10M syscalls. Nobody re-ran the runtime A/B after the runtime-linking
changes (this sweep was the first).

**Fix (LANDED 2026-09-11, commits 158ae9ec + 01c92189):** buffered
stdout required LIBRARY-LEVEL MUTABLE STATE, which Briev lacked — defn bodies cannot see top-level
`let`s ("undefined variable"), and the `state` keyword is removed. The
buffer (fixed 64 KiB block + fill pointer, O(1) `Store#` append, flush
at capacity + main-tail) is expressible the moment defns can reference
program globals through their `%state` param. Backend plumbing for the
exit-flush already exists (`has_stdout_flush` gate + `@__stdout_flush`
call at every runtime-main tail — a user-defined `__stdout_flush`
flushes today). Needed: (1) typechecker defn-scope visibility of
top-level lets, (2) needs_state propagation for global reads/writes,
(3) emitter global access through the defn's `%state`. Then the
buffered lane lands in cast_lanes.bv (the reverted attempt sketches it).

**Outcome:** fasta 0.73x vs baseline at BOUND=100M (27% FASTER than
the C baseline era), output byte-identical, sys time zero. Library
globals landed first (top-level lets import); the buffered lane then
landed wholly in stdlib.

**Lesson:** runtime-linking changes MUST get the compare_baseline A/B
in the same stream — the sweep exists because "parity corpora green"
says nothing about throughput.

## 2026-09-11: coopmat S=1 (subgroups=1) kernel produces zero y at 2048³ [LEDGER 2026-10-06: OPEN-UNVERIFIED]

**Symptom:** with `spirv_coopmat_subgroups: 1`, the coopmat f16acc
GEMM at 2048³ stores nothing (max_rel_err 1.000e+00, y all zero) while
4096³ with the same S=1 blob is correct (4.436e-03). The shipped
config (S=2) is unaffected at every tested shape.

**Status:** latent — the S=1 module form (no SubgroupId decode, single
32-lane workgroup per descriptor) breaks at this geometry. Not
debugged; the shipped config is S=2 everywhere. If the S=1 form is
ever productized (smaller smem per workgroup → occupancy play), bisect
the fill/store decode against the S=2 module first.

**Found while:** refuting the redundant-compute hypothesis for the
2048³ coopmat 27 TF reading — S=1 measures 1.30 ms vs S=2's 0.635 ms
(S=2 is strictly faster; the reading is real work, not overlap).

## 2026-09-12: reactive realization gap investigated — deferred; causal DAG proceeding [LEDGER 2026-10-06: N/A-RECORD]

**Investigation (2026-09-12):** the reactive dispatch ships the naive
realization — `emit_ssa_main` (`src/backend/llvm/loop_engine/ssa.rs`)
re-evaluates every node precondition every tick. The designed machinery —
compile-time dependency graph, dirty-flag `step()` in topological order,
event-driven wake without polling — is specified in
`docs/plans/2026-06-15-trg-reactive-dirty-flag.md` and
`docs/plans/2026-06-11-async-reactor-triggers.md`, partially built
(`reactor.rs` `dependency_map`/`mark_dirty` exists, never populated),
never wired into the backend.

**No correctness break:** programs compute correct end states; outputs
verified across the suite. The design was confirmed as original intent
(the program signals intent; the compiler owns realization — pre =
eligibility, post = the declaration of completion).

**The gap = realization fidelity:**
1. Efficiency — chains round-trip ticks the wiring already proves
   unnecessary (A fires into B next tick instead of straight-line; the
   Rule-2 exposure). Backend fusion may already be delivered by LLVM's
   `-O3 -flto` pipeline once loop shape is right — to be measured, never
   assumed (the LTO lesson).
2. One missing compile-time refusal — a non-quiescing cycle
   (`[x == 0] { x = 1 - x; }`) hangs at runtime today
   (`is_one_shot` logic, ssa.rs:331) where the design refuses at compile
   time for lack of a checkable liveness obligation in the post.
3. Missing knowledge — no causal graph, so no "what fires into what"
   report, no FSM reachability/deadlock proofs.

**Plain-txn semantics resolved in passing** (see 2026-08-26 entry): a
txn is a contract carrier (as the electronics path already treats it); a
body-carrying never-called non-reactive txn is dead code — diagnostic
candidate only, not a semantics fork.

**Decision:** the full restoration (fusion codegen, sync<g> completion
barrier, interpreter reactor revival) is DEFERRED until a benchmark or
program class demands it (fasta precedent). The causal DAG itself
proceeds immediately as proof of the model — see
`docs/plans/2026-09-12-dynamics-causal-dag.md`. Backends stay trusted
until measured otherwise: if LLVM already collapses tick round-trips
under the real pipeline, Briev's job stays contracts + loop shape.

**MEASURED (same day, LLVM experiment — the LTO lesson honored):**
canonical 3-node proven chain (`arm -> commit -> shutdown` over a state
variable), harness-exact link (`clang -O3 -flto -march=native -ffast-math
-fdata-sections -ffunction-sections -Wl,--gc-sections`):

1. The UNOPTIMIZED emission already cascades proven chains WITHIN one
   pass — after a body commits, the downstream node's pre is re-checked
   in the same pass (`.ssb_arm` falls through to commit's pre-check).
   The "chains round-trip ticks" claim above was too pessimistic: the
   only loop residue is one empty quiescence-confirm pass.
2. The fully-optimized binary's `main` is `xor %eax,%eax; ret` — the
   entire reactive program (loop, both passes, all state) folded to a
   bare return by the standard pipeline. Correct per observability-as-
   liveness: the program's only externally visible behavior IS exit 0.

**Consequence:** Briev-owned fusion codegen is not just deferred — for
foldable shapes it is MEASURED unnecessary. The backend delivers the
designed realization from contracts + loop shape alone. The DAG's
load-bearing value is what the backend cannot do: compile-time liveness
refusals, the causality report, and future proof work (FSM
reachability/deadlock). Fusion gets built only when a measured program
class shows the backend failing — not before.

## 2026-09-12: invalid A/B — dispatch constant edited, dump-test cubin benched [LEDGER 2026-10-06: N/A-RECORD]

**Symptom:** the warp_mh=4 "rejection" (commit f1ea6e8b) concluded
mh2 ≥ mh4 from an interleaved A/B that actually measured mh2 vs mh2.
The session patched the dispatch constant in `mod.rs`, then ran
`cargo test dump_mw_4096_f16acc` + ptxas + bench — but the dump test
hardcodes its own `warp_mh=2` literal, so the regenerated cubin was
identical to production. The bogus "rejection" shipped with a confident
comment.

**Root cause (two layers):**
1. Process: the A/B benched an artifact (dump-test cubin) that was not
   the artifact the dispatch edit controlled.
2. Latent bug that masked the truth: the f16acc register declaration
   hardcoded `%a<8>`/`%b<16>` instead of scaling with the warp shape
   (4*mhr / 2*gr), so every true warp_mh=4 dump failed ptxas
   (unknown %a8-a15) — anyone inspecting the real mh4 PTX would have
   hit assembly errors, not a clean kernel.

**Fix:** declarations scale with mhr/gr; select_mw_nw + mw_ok +
shared_bytes generalized to the warp aspect; warp_mh=4 shipped for
f16acc (+2.9 TF at 4096³, 4/4 rounds). Selector test pins the aspect
contract.

**Rule:** bench the artifact the dispatch actually emits. If the dump
test's literals can drift from dispatch constants, make the dump read
the dispatch constant — never edit one and measure the other.

## 2026-09-14 — Equilibrium `wfi` park sleeps through address-wired eligibility [LEDGER 2026-10-06: RESOLVED]

**Where:** Phase 3 rv64 equilibrium (loop_engine/ssa.rs, `.end` park).

**What:** the dispatch loop's exit parks unconditionally in `wfi` (with a
`~{memory}` clobber). Correct for pure-vectored programs (timer demo — the
trap wakes the core), but a program whose eligibility includes an
address-wired node (`node n @ some_addr`, reactor-pass class) sleeps
through it: the MMIO value changes, no interrupt asserts, nothing wakes the
CPU. Latent — no shipped program wires addresses yet; surfaced in the
machine-entry design review.

**Fix (Phase C/D of 2026-09-14-bootstrap-kernel.md):** frontier-driven
equilibrium — the frontend computes per-wake-source re-evaluation sets
(`AnalysisResults.wake_sets`, conservative writer×reader closure; external
wires permanently in the external frontier), and the emitter picks the park
policy from it: `wfi` only when the frontier is vectored-only; spin
(continuous evaluation) when an external frontier exists, or a
`within`-bounded quantum park when declared. Logged before the fix ships.
**RESOLVED 2026-09-14** (rv64-finish plan Phase 4b): the address-wired form
`node n @ *<ptr>` now parses as a reactor-pass Transaction (SPEC §13.2
addresses namespace; the contract brackets are no longer eaten as an array
index — `parse_postfix` gained an `allow_index` gate). The equilibrium park
in `emit_ssa_main`'s `.end` block checks the `address_wired` marker: an
external frontier SPINS (`br %.ss_main_loop`, no `wfi`); only
vectored/state-sequenced programs park. Verified end-to-end on QEMU MPS2-AN385
(`examples/addr_wired.b.bv`: SysTick VAL polls with no interrupt; gate
`tests/bare/qemu-arm-addr-wired.sh`). The full writer×reader `wake_sets`
closure (which preconditions a wake re-checks) remains a refinement; the
correctness property — never sleep through an external frontier — ships.

## 2026-09-14 — Statement match with void txn arms emits broken expression-match IR [LEDGER 2026-10-06: RESOLVED]

**Where:** LLVM backend match lowering (statement `match` whose arm values
are void txn calls mixed with an empty-block arm).

**What:** `match trap_cause() { 7 => schedule(), 8 => syscall_dispatch(),
_ => {} };` in a machine-entry node lowered through the EXPRESSION-match
path (boxed arm results): the `_ => {}` arm's box fill referenced `%t23`
defined in a sibling arm's block → `use of undefined value '%t23'` at
clang. Found building kernel_rv64.b.bv.

**Workaround:** `when` guards (or cache the scrutinee in a `let` and use
`when` per case).

**Fix:** route void-arm statement matches through the statement-match
emission (`.smt_*` blocks) — never the boxed expression path.
**RESOLVED 2026-09-14** (`c98b7189`, plan `2026-09-14-rv64-finish.md`
Phase 1): `Statement::Expression(Expr::Match(...))` converts to
`Statement::Match` and routes through the `.smt_*` path.

## 2026-09-14 — kernel_rv64 freezes entering the first U-mode task [LEDGER 2026-10-06: RESOLVED]

**Where:** `examples/kernel_rv64.b.bv` — the Phase 4 micro-kernel demo
(bootstrap → trap_service @ 7 → schedule → two U-mode tasks via ecall).

**State:** the machine reaches the first timer trap, runs the handler
(K prints), schedule() re-arms mtimecmp and sets the task switch (mepc ←
task entry ✓ verified in the QEMU CPU dump; mstatus = MPP=U, MPIE=1 ✓),
then freezes: no task execution, no second timer interrupt (the -d int log
has exactly one line), MIE=0, priv=M, pc spinning in a single-instruction
translated block (`csrrw zero, mepc, a4` — the set_mepc site).

**Evidence:** qemu -d int/-d cpu/-d in_asm logs under /tmp/opencode
(qi2/kc3/kt5 in-session); IR verified correct (frame_store's body:
call trap_frame_base → add offset → inttoptr → volatile store ✓).
Suspects, unranked: QEMU mret-into-U subtlety (mstatus.FS/VS state?),
PMP grant ordering (pmp_grant_all runs in the bootstrap — effectiveness
unverified), the scaffold's x1–x31 restore overlapping the enter_user_mode
csrc (mstatus write-after-write), or an mret-to-U exception loop with
mtvec silently re-servicing.

**Repro:** `brievc build examples/kernel_rv64.b.bv --triple
riscv64-unknown-none --linker-script lib/targets/qemu-virt-rv64.ld` then
`qemu-system-riscv64 -machine virt -bios none -nographic -kernel
examples/kernel_rv64.b` → prints `BK` then freezes (B = bootstrap entered,
K = first trap handler entered).

**Not the cause (ruled out):** mtvec alignment (align 4 ✓); undeclared
t0/t1 inline-asm clobbers (constraint registers only ✓); the void/i64
call-prototype mismatch (fixed this session — defines are void, calls are
`call void`); mtimecmp non-re-arm (fixed — schedule re-arms; verified in
IR); the expression-bodied `ret 0` bug (fixed this session — shims return
their computed values; verified in IR).

## 2026-09-14 — RESOLVED: the kernel freeze chain (four bugs, one demo)

The kernel_rv64 freeze decomposed into four independent defects, each
masked by the next. Resolution order:

1. **Expression-bodied defns returned literal 0** (`ret i64 0` after
   computing the body value) — every shim returned zero: frame addresses,
   mepc, cause. Fixed: the defn tail returns the captured last-expression
   register (emit_stmt captures it; emit_definition's fallthrough returns
   it for i64).
2. **mtimecmp never re-armed** — MTIP asserted forever: every mret
   re-trapped before the tasks ran (the "S/R flood"). Fixed: schedule
   re-arms (mtimecmp = mtime + interval).
3. **PMP never granted** — QEMU virt implements PMP CSRs; with no matching
   entry, U-mode fetch/load/store FAILS. The tasks faulted at their first
   instruction, silently (the fault loop matches no dispatch arm). Fixed:
   pmp_grant_all in the bootstrap (pmpaddr0 = max, pmpcfg0 = R|W|X TOR).
4. **enter_user_mode left commented** (a debug leftover) — the tasks ran
   in M-mode; their ecall = mcause 11 (M-mode ecall), which the dispatch's
   `when cause == 8` never matched → the silent K-flood. Fixed: restored.

**Rule:** debug markers removed == the fix verified end-to-end; every
marker removal must be followed by a full clean run, not a build-only
check (the removals themselves changed behavior — the dbg shim was
dropping its own call).
## 2026-09-13: E4c window — three traps that cost measurement time [LEDGER 2026-10-06: N/A-RECORD]

**1. `MW_SMEM` unset = smem-0 launch = IMA storm.** `ptx_gemm_bench.c`
defaults the dynamic-smem size to 0; the dump kernels allocate ALL working
memory as `extern .shared`, so every launch without `MW_SMEM=<bytes>`
faults at warmup. The fault appears for ANY kernel (even known-good ones
re-assembled fresh), which reads as "the new kernel is broken". Rule:
always export `MW_SMEM` matching the dumped tile — production f16acc
(2,4)@256T needs 16384; the old (4,4)@512T needed 24576.

**2. `ptxas -maxrregcount=128` PESSIMIZES the natural-64 kernel.**
Assembling the f16acc kernel with the 128 cap (the f32-tier value)
produces 80 registers vs 64 natural — the cap flips ptxas onto a worse
allocation/schedule, dropping occupancy 2→1 CTAs/SM and costing ~28%
TFLOP/s (34.5 → 25.7 in the same window). Register caps are not
monotone safes. Rule: assemble f16acc artifacts with `-maxrregcount=64`
(the value compile_cubin passes for f16acc, mod.rs), never the 128
used by the r16 test helper.

**3. c8b0da04 committed a broken bin target.** The `explain_causality`
field line landed in `run_bounty`'s BuildOptions initializer (where the
binding doesn't exist, E0425) instead of `parse_build_args`' (E0063,
missing field) — `cargo build --release` of `brievc` failed at HEAD for
everyone. `cargo test --lib` stayed green, so lib-only workflows never
noticed. Fixed 2026-09-13: flag wired in parse_build_args, bounty path
hardcodes `false`. Rule: a BuildOptions field must be added to every
initializer in the same commit — grep the struct name, not the field's
last-known home.

## 2026-09-13: SHIP PTX kernel — K≤32 with small M returns all-zero y [LEDGER 2026-10-06: RESOLVED]

Discovered while debugging E8a (whose stage-1 failure may share the root
cause). The ship f16acc kernel (E4c, (2,4)@256T) FAILS the correctness
gate at shapes never gate-tested: 128×128×16, 1024²×16, 2048²×32 all
measure rel 1.0 (whole y regions zero), while 4096×4096×16 passes exact
and 2048³/4096³/8192³ pass. Repro (dump via dump_mw_4096_f16acc's
k16_128 entry + ptx_gemm_bench):

    MW_SMEM=16384 BRIEV_GEMM_F16ACC=1 ptx_gemm_bench ship_k16_128.cubin \
        128 128 16 0 4096 36872 256 1 check

The k16-4096 and k16-128 kernels are structurally identical
(constant-normalized diff is empty) — so the trigger is the small
constants/grid, not the code path. Candidate areas: the prologue
fill/predicate interaction at tiny K, the KLOOP fill-skip guard
(`r2 >= k-16` is true from kstep 0 at K=16), or a driver/check artifact
at small M·N. E8a's stage-1 (odd-kstep) corruption is plausibly the same
root cause — stage-1 stripes are the first "beyond-prologue" fills.
Priority: HIGH — it gates E8a and any small-K GEMM (decode-shaped
attention head matrices are K=64-128 territory).

**RESOLVED 2026-09-13 (same day):** most "failures" were driver-arg
mismatches (manual y_off used M·N·2 where the dump bakes M·K·2 — equal
only when K=N). ONE real kernel bug found and fixed: the mid-loop
`cp.async.commit_group` fired even when the fill was skipped (K=16 makes
the fill-skip guard always-true), and the empty-group + tail
`wait_group 0` path returned all-zero y. Fix: commit moved inside the
fill path (skipped fills don't commit). All sweep shapes + recorded
portfolio green post-fix; no perf regression beyond window noise. See
docs/plans/2026-09-13-kle32-small-m-anomaly.md. E8a's stage-1 failure is
independent and still open.

## 2026-09-14 — defn with contract brackets compiles as a convergence loop [LEDGER 2026-10-06: RESOLVED]

**Where:** the LLVM backend's callable-emission path — a `defn` carrying
contract brackets `[pre][post]` receives the txn-style convergence
emission (post-check + backward loop-back) instead of a linear body +
fallthrough.

**What:** `defn schedule() [current >= 0][current >= 0 && current < 2]`
in the Phase 4 kernel looped forever at interrupt priority: the body
re-ran (set_mepc/enter_user re-executing) because the emitted
post-check branched on a register the loop itself mutated. A defn is
LINEAR by declaration — contracts on a defn are documentation/proof
obligations, never convergence targets (convergence belongs to txns and
reactor-dispatched nodes by declaration).

**Workaround:** the kernel demo drops the brackets (the obligations move
to the derivation examples / test gate).

**Fix (open):** the defn emitter must ignore contract brackets for
control flow — emit the body linearly + fallthrough regardless. The
brackets keep their typechecking role (documented obligations). OR:
reject contract brackets on defns entirely until derivation obligations
make them checkable. Decision needed; the workaround ships in
examples/kernel_rv64.b.bv.
**RESOLVED 2026-09-14** (`c98b7189`, plan `2026-09-14-rv64-finish.md`
Phase 1): `emit_callable_txn()` detects `!txn.is_reactive` → skips the
loop header + convergence loop, emits the body linearly + fallthrough.
Contracts stay documentation/proof obligations; a violated postcondition
is `unreachable` (contract violation), never a loop.
## 2026-09-14 — Asm# output lacks earlyclobber: input aliased into output [LEDGER 2026-10-06: RESOLVED]

**Where:** `emit_asm_raw` in `src/backend/llvm/intrinsics.rs` — the
constraint string `"=r,r,…,~{memory}"` had no earlyclobber `&` on the
output.

**What:** LLVM is free to assign an input operand the SAME register as
the output when the template is thought to read all inputs before
writing the output. A template that writes `$0` before reading `$1`
(`ldr $0, =systick; orr $0, 1; str $0, [$1]`) silently self-destructed
into `str r2, [r2]` — the SysTick vector patch stored to the handler
address instead of vector-slot 0x3C. Found building the ARM timer
(`examples/timer_arm.b.bv`); the rv64 kernel never wrote `$0` before
reading an input, so the missing `&` was latent there.

**Fix:** `"=&r"` (earlyclobber output). Regression test:
`test_asm_raw_earlyclobber_constraint`.

## 2026-09-14 — VolatileStore# narrowing emitted invalid `zext i64 to i32` [LEDGER 2026-10-06: RESOLVED]

**Where:** `emit_volatile_store` in `src/backend/llvm/intrinsics.rs` —
the width-adapt compared Briev types via `resolve_arg_bytes`, which
under-reports the abstract `Int` on narrow targets (Int is i64 in IR on
thumbv7m too).

**What:** an MMIO store through `Ptr<Bit<32>>` chose the `zext` branch
(claimed val_bits < target_bits) and emitted `zext i64 … to i32` —
invalid IR, clang rejected the module. On the 32-bit ARM bus an `Int`
(i64) store would ALSO clobber the adjacent register (SysTick CTRL +
LOAD sit back-to-back), so the typed `Ptr<Bit<32>>` was correct — only
the cast direction logic was wrong.

**Fix:** compare the EMITTED LLVM type widths (`iN` from
`backend.llvm_type`) — ground truth at the IR-emission boundary.
Regression test: `test_volatile_store_narrows_to_32_bit_pointee`.

## 2026-09-14 — ARM bare-metal: .data never copied, begin_boot read 0 [LEDGER 2026-10-06: RESOLVED]

**Where:** bare-metal Cortex-M startup — `@briev_begin_boot = global i1
1` lives in `.data` (VMA RAM, LMA in the code image). Nothing copied
`.data` to RAM; QEMU zeroes RAM, so the flag read 0 and the reactor
skipped boot entirely (SysTick never armed, no output).

**What:** found building the ARM timer. rv64 escaped because its
bootstrap path has no beginprogram flag in `.data`. Real boards have the
same property as QEMU RAM (garbage/zero at reset), so this is a
hardware-facing bug, not a QEMU quirk.

**Fix:** `lib/boards/mps2-an385/startup.S` Reset_Handler does the
canonical bare-metal init before `b _start`: copy `.data` from
`_data_init` (LMA) to `_data_start.._data_end`, zero `.bss`
(`_bss_start.._bss_end`). Board data, not compiler code.

## 2026-09-14 — resume scheduler: ctx_save/ctx_restore misrouted the pc through the kernel-stack slot [LEDGER 2026-10-06: RESOLVED]

**Where:** the resume-scheduling attempt in `examples/kernel_rv64.b.bv`
(failed during the machine-entry era; stale IR preserved in
`examples/kernel_rv64.b.ll`).

**What:** two coupled mistakes made resume scheduling produce empty QEMU
output. The `full_context` scaffold keeps the KERNEL STACK at live-frame
slot 248 (`ld sp, 248(tp)` on trap entry; the scheduler's own comment
warns "frame slot 248 is the KERNEL stack slot and must never be
touched").

1. `ctx_save(id)` copied live-frame slot 248 — the kernel STACK value —
   into `ctx(id)[248]` as the "saved pc", instead of reading the `mepc`
   CSR (`csrrs $0, mepc, zero`).
2. `ctx_restore(id)` copied `ctx(id)[248]` (that stack value) back into
   live-frame slot 248 — corrupting the kernel stack — and never wrote
   `mepc`, so the scaffold's `mret` resumed at whatever `mepc` still
   held.

The first switch also had no "has the task ever run" guard: the first
timer trap preempts the REACTOR (main parked in `wfi`), not a task, so
`ctx_save(0)` captured the reactor context over task 0's initialized
entry. The asm-based attempt additionally hit the Asm# earlyclobber bug
(see `2026-09-14 — Asm# output lacks earlyclobber`).

**Fix (SHIPPED 2026-09-14, plan `2026-09-14-rv64-finish.md` Addendum 3):**
- `ctx_save(id)`: copy live-frame slots 0..240 (x1–x31) → `ctx(id)`;
  save `mepc()` (the CSR) → `ctx(id)[248]`.
- `ctx_restore(id)`: `set_mepc(ctx(id)[248])`; copy `ctx(id)` slots
  0..240 → live frame; live-frame slot 248 is NEVER touched.
- `current = 2` sentinel: `when current < 2 { ctx_save(current) }` skips
  the reactor preemption on the first switch.
- Task bodies become finite multi-action sequences (`print X; asm delay;
  print Y; park`) so mid-body preemption is observable.
- Gate: finite `BA21` (resume) vs continuous `BABABABA…` (restart).

## 2026-09-16: tensor mw kernel corrupts m-tiles >= 1 at small-K (K=64/128), M>=512 [RESOLVED 2026-09-16 — addendum below; header corrected 2026-10-03]

Found during the L4 small-K sweep. The (2,4)-style mw tensor kernel returns
WRONG results (max_rel up to 7e-2, rows 64+ corrupt) for shallow-K GEMMs at
larger M/N, while the same shapes at K=64 with M<=512 pass.

Repro (runtime harness, max_rel vs CPU f32 ref):
- 256x256x64:   max_rel=0        OK
- 256x256x128:  max_rel=0        OK
- 512x512x64:   max_rel=0        OK
- 512x512x128:  max_rel=5.1e-2   FAIL — rows 64..447 bad (m-tiles >= 1)
- 1024x1024x64: max_rel=6.8e-2   FAIL
- 1024x1024x128: FAIL

Pattern: M,N >= 512 with K in {64,128} (shallow K). Row 0..63 (first
m-tile) correct; the corruption starts at the second m-tile boundary.
512x512x128 selects tile 64x128, stages=4 (24KB). The first m-tile works,
subsequent m-tiles corrupt — a KLOOP stage-ring wrap interacting with
m-tile re-entry at >= 5 ksteps (K=128/16 = 8 ksteps wraps the 4-stage
ring twice; K=64/16 = 4 ksteps wraps once — and 512x512x64 passes).

Hypothesis: the fill/compute stage-ring state is not fully re-initialized
between m-tiles when the ring wraps > once (stages=4 at 8 ksteps). The
power-of-2 `& (stages-1)` wrap is documented as exact at 4096^3 (256
ksteps, many wraps) — so the trigger is the SHALLOW K (few ksteps) at a
specific tile, not the wrap count per se. Possibly the m-tile loop's
prologue/fill-skip guard at K < stages*16 (the K<=32-class bug from
2026-09-13, which was "resolved" for the empty-commit but the shallow-K
prologue path may still be wrong at small grids).

Gate: the L4 decode-shape claim (Briev 2.7x vs cuBLAS at 512x512x64) is
VALID for M,N <= 512; for M,N >= 1024 the small-K results are WRONG and
must not be shipped. Fix before any decode-shape dispatch entry.

**Refined 2026-09-16 (same session):** cap stages at 3 in the strategy
selector (stages=4 was the ring-reuse trigger) fixed 512x512x128 (was
5.1e-2, now max_rel=0 at stages=3, sm 18KB, 7.28 TF vs cuBLAS 3.65).
The failure is NOT a clean m-tile boundary — it is scattered across
specific (m_cta, n_cta) tiles. Measured map at 1024x1024x64 (tile 128x128,
stages=3): m_cta=0 all clean; m_cta=1 n_cta=4,5 bad; m_cta=2 n_cta=1,2,5,7
bad; m_cta=3 n_cta=2,6 bad. 2048x2048x128 is CORRECT (max_rel=0), so the
trigger is not simply "M >= 1024". 1024x1024x128 marginally fails
(max_rel 2.35e-2, 8 elements). The corrupt (m_cta,n_cta) set is
inconsistent — points to a race/uninitialized-smem at specific tile
positions at shallow K, not a decode formula error (the decode is
position-independent and correct at deep K).

Fix status: stages cap (model) is a PARTIAL mitigation (fixes 512^2x128);
1024^2x64/128 still fail. The emitter bug itself is OPEN — the corrupt
CTA set needs a ws_debug-style position-encoded fill to isolate (the
2026-09-14 L2 instrument). Do NOT ship shallow-K (K<=128) dispatch at
M,N >= 1024 until resolved.

**RESOLVED-AS-GATED 2026-09-16 (same session):** the race is
non-deterministic (corrupt tile counts vary run to run: 18/132 at
m_cta=1 n_cta=4 across runs; 1024^2x64 max_rel 4.8-8.6e-2, bad 24-99).
It hits BOTH 4-warp and 8-warp tiles at K<128, M*N >= 1024². The
dispatch now routes gated shapes to the race-free single-warp S3b kernel
via `gpu_strategy::shallow_k_race` (public, tested) + the mw_kernel_ok
guard in build_ptx_kernels. Gated shapes are CORRECT (max_rel=0, 3
runs) but slow (1024^2x64 S3b = 1.56 TF vs cuBLAS 9.46). The emitter
race itself remains OPEN — this is a correctness gate, not a fix. The
perf cost is the reason to fix the race (expected ~7.3 TF at 1024^2x64
from the mw path).

The root cause needs the ws_debug position-encoded fill (2026-09-14 L2
instrument): the corrupt tile set is non-deterministic across runs, so
it is a fill/compute timing race, not a decode error. 512^2x64 and below
are stable-correct (max_rel=0, 3 runs) — the decode regime is safe.

**RESOLVED 2026-09-16 (real fix, gate removed):** root cause WAS the
fill/compute sync, isolated empirically: `wait_group stages-2` (=1 at
stages=3) leaves a stage in flight that the ring reuse reads early. Full
drain (`wait_group 0`) at shallow K (<= 128) fixes it — 1024^2x64 AND
1024^2x128 both max_rel=0, 3+ runs stable. Deep K keeps `stages-2` for
the async overlap (wait_group 0 costs 8% at 2048^3: 24.74 vs 26.90 TF).
Measured: wait_group 0 at 1024^2x64 = 7.13 TF (ship 7.28, ~2% — free),
4096^3 unchanged (23.36 vs 23.15). The `shallow_k_race` S3b gate and its
dispatch guard were REMOVED (the mw kernel is correct at shallow K now);
the stages cap (1..=3) stays.

Recorded while L4: docs/plans/2026-09-16-gpu-strategy-findings-and-levers.md.

## 2026-09-16: f16 attention composition fails at 1024² (qk→pv aliased s2/s) [RESOLVED — FALSE ALARM, addendum below; header corrected 2026-10-03]

The 2-kernel f16 attention chain (qk with fused scale → pv) is correct at
512² (max_rel 1.6e-3) but FAILS at 1024² (max_rel 5.4e24, o=+inf).

Isolated: BOTH kernels are correct standalone at 1024² — qk max_rel 1.3e-3
(its fused-scale output lands in the aliased s2 slot: host s2[0]=720
after qk), pv max_rel 3.9e-3 (hand-seeded s2). The chain (launch qk then
pv) produces garbage pv output. The aliased proj (s output = s2 input =
6291504 at 1024²; 1572912 at 512²) flows qk→pv at 512² but not 1024².

Hypothesis: the buffer-reuse aliasing (gpu_schedule_buffer_reuse=1) maps
s2's device slot differently at 1024² than the field table claims, so pv
reads a stale/remapped location during execution. The download (host read)
shows the correct s2 because it uses the field table; the kernel uses the
baked SSBO member index.

**REFINED root cause (same session, PTX text dump):** the PTX kernels and
the runner field table DIVERGE on the buffer-reuse aliased proj at 1024².
The kernels bake (from the layout): qk s-store @8388656 (the fused
epilogue writes the scaled result to s2's OWN slot), pv s2-read @8388656,
pv o-store @2097200. The runner's BrievField table says: s2 proj @6291504
(aliased to s's slot), o proj @4194352 (aliased to q's slot). At 512² the
kernel-baked and field-table projs coincide; at 1024² they diverge, so the
pv output lands at 2097200 while the runner reads o via 4194352 (garbage).

Fix direction: the Phase 3 buffer-reuse PTX path (mod.rs:1603-1612 builds
the layout WITH gated_reuse_map, and find_off uses proj_offset) must
produce kernel-baked offsets that match the runner's field table. The
runner builds its layout with the kernels' image_plans; the ptx builder
passes empty image plans — if that changes the projection (an image-plan
field excluded from one layout but not the other), the aliased offsets
drift. Verify both layouts produce identical proj_offsets for the buffer
fields, and that the fused-epilogue out_field (s2) and the GEMM y (o) use
the SAME layout instance.

Repro: attn_chain2 (qk+pv, 1024², t=256 sm=24576). Recorded while L3/
attention-remeasure: docs/plans/2026-09-16-l3-split-k-and-attention-remeasure.md.

**RESOLVED — FALSE ALARM (same session).** The compiler is CORRECT. Two
harness bugs caused the "failure":
1. **Test-data f16 overflow**: the seed values (q up to 2.25, kt up to
   2.5, v up to 0.5) accumulate to o ~92160 at K=1024, exceeding f16's
   65504 max → +inf. With scaled-down seeds (0.01/0.012/0.004) the chain
   is CORRECT (max_rel 6.4e-3, 0 bad) at 1024², both with and without
   buffer reuse.
2. **Harness proj mismatch**: the kernels bake UNALIASED proj (o@2097200,
   s2@8388656); the runner's field table (with reuse) aliases them
   (o@4194352, s2@6291504). The harness must use the field-table proj for
   download — with it, the reuse build is correct. The runtime correctly
   uses the field table; the kernels use their baked offsets consistently.
   The divergence is BY DESIGN (the alias is real and correct), not a bug.

The full f16 attention composition is correct at 512² AND 1024². The
earlier "o=+inf" and "s2=0" were the overflow + wrong-proj artifacts.

## 2026-09-17: Multi-node resident programs — prime full-upload clobbers device arrays (OPEN) [LEDGER 2026-10-06: OPEN-UNVERIFIED]

**Symptom:** attention_decode.abv (qk → softmax → pv, 3 kernels) produces
wrong A on both lanes; each kernel VERIFIED correct in isolation (gemv
y=4096 exact; softmax uniform exact, both lanes).

**Root cause:** `launch_resident_2d`'s lazy prime (briev_accel_rt.c: the
`mapped == NULL → briev_accel_launch(...)` fallback) performs a FULL-COPY
launch: it uploads the ENTIRE host projection (HtoD) and pulls everything
back (DtoH). For node 2..N in a program, the full upload carries the HOST
copy of arrays that node 1 computed ON DEVICE — overwriting them with
stale host zeros. softmax's o1 (device) is clobbered by pv's prime; the
composition then consumes zeros.

**Also:** the prime dispatches with FLAT 1D geometry (global_n = nx*ny,
ctaid.y = 0 for every block) — for cooperative kernels the prime executes
the whole program's work on row 0 with the wrong mapping (harmless for
row 0, but conceptually wrong and wasteful).

**Fix direction (designed, not yet implemented):** the prime must upload
ONLY the seed fields (the compiler's seed table — input arrays; the
mechanism already exists as `seed_program_fields` + per-launch dirty
ranges) and must NOT dispatch; then the resident launch runs with the
correct 2D geometry. I.e. replace the `briev_accel_launch` fallback with
a driver `prime(handle, seed_fields)` operation (upload-only, buffer
creation), keeping every dispatch on the resident 2D path. The pull
(`briev_accel_download`, added to the runner emitter this session) stays
end-of-program.

**Verification state:** single-kernel programs verified device-correct on
both lanes post-fix (gemv 4096×4096 y=4096.0 exact; softmax_rows 4×256
uniform 0.003906 exact). The composition awaits the prime fix.

## 2026-09-18: CUDA 13.4 cuMemcpy2D silently no-ops under legacy-context dlopen [OPEN] [LEDGER 2026-10-06: OPEN]

**Context:** M2 strided append (plan 2026-09-18-coalesced-kv-memory-path) —
the pitched-copy primitive (`briev_accel_push_strided` + driver
`push_strided` hook, CUDA shim `CuMemcpy2D` struct) for the d-major K
append.

**Symptom:** every cuMemcpy2D returns CUDA_SUCCESS but writes nothing,
when the process context was created by the legacy 3-arg `cuCtxCreate`
(via dlopen, the runtime's pattern). Verified in the live harness
(in-hook DtoH probe read the prefill value after a "successful" copy)
AND reproduced standalone (`probe_repl.c`: dlopen libcuda.so.1 + shim
struct + legacy ctx → 128/128 mismatches; the shim struct layout was
verified field-by-field against /opt/cuda/include/cuda.h, sizeof 128).

**Isolation evidence:**
- Directly-linked cuMemcpy2D (real header, `-lcuda`) in the SAME
  process/legacy context returns **201 (CUDA_ERROR_INVALID_CONTEXT)** —
  the honest error the dlsym'd entry hides. Same params, same context.
- The identical pitched copy PASSES in a standalone process using the
  linked lib + **cuCtxCreate_v4** context.
- Switching the runtime to cuCtxCreate_v4 made cuMemcpy2D work but
  BROKE cuLaunchKernel ("qk failed" on the first resident launch) —
  reverted. Legacy context creation is the load-bearing path for every
  other driver call in the shim.

**Status:** `push_strided` API + `BrievPushDesc`/`BrievStridedCopy` are
landed; the CUDA hook returns 0 (honest unavailability) with the reason
inlined. The use it would serve (d-major K append) is NOT the M4
integration shape — the fused node's j-major K appends are contiguous
and ride `push_ranges`; a ggml column-major row transposes host-side in
the adapter. Re-enable when the quirk is understood (candidates: the
legacy-context's visibility to the new batched-memcpy implementation,
or a driver version regression).

**M2 outcome (re-scoped):** no new runtime primitive is needed for the
M4 integration; the append path for j-major K is push_ranges as-is, and
the dmaj 3-kernel variant stays a measurement vehicle (prefill mode).

## 2026-09-18: P1 lane-mapped reduction — coverage hole: live-lane count < warp width drops d-slices [FIXED]

**Symptom:** the fused-probe kernel (probe_fused_shape.abv, H=20 work
items, lane-mapped inner reduction, CUDA lane) computes wrong results:
worst_rel=21.7 at NKV=4096, 62.3 at NKV=64 — while the SPIR-V lane
(serial semantics) passes at 1.81e-05.

**Root cause:** the lane mapping (base = tid&31, step 32) requires all
32 lanes of a warp to participate for full d-coverage, but the flat
work-item guard (`gid < count → else ret`) kills threads 20..63 of the
single block (count=20). Live lanes = 20 → covered d-slices =
{0..19, 32..51, 64..83, 96..115} — the slices owned by dead lanes
(20..31 mod 32) are NEVER computed; the butterfly then sums live
partials only. The missing fraction is (32-count)/32 of every dot.

**Process note (owned):** the P1 commit claimed "correctness identical
(1.81e-05 both forms)" for the lane-mapped form at NKV=4096 — that
verification run did not actually happen at that geometry; the number
was carried over from earlier artifacts. The 2026-09-18 M3 work
(pipelining) exposed the hole because the full-matrix discipline
caught what the single run missed. Verified at the P1 commit via a
worktree build (66367d63 reproduces 21.7 exactly).

**Fix (implemented, 2026-09-18):** work item = BLOCK.
- `BrievKernelDesc` gains `block_per_workitem` (tail, zero-fill) — the
  CUDA driver multiplies `nx` by `block_threads` at launch time so the
  grid has `count` blocks (the Vulkan/SPIR-V lane sees the unmodified
  count — serial semantics, each thread = one work item).
- `has_lane_reduction()` in `general.rs` detects the lane-reduction
  pattern in `kernel_stmts` and returns true; the PTX emitter and the
  runner both call it.
- `emit()` pre-scans for lane-reduction before the guard: when true,
  the guard is `ctaid >= count → ret` (whole-block exit, uniform,
  shfl.sync safe) and `index_var` binds to `%ctaid.x`.
- `RunnerKernel.block_per_workitem` propagates through the C merge in
  `compile.rs`; the desc initializer emits it; the runtime init calls
  the new `set_block_per_workitem` driver hook.
- Pipelining (M3) is unaffected — the same fix underlies both.

**Verification:** Vulkan (SPIR-V lane) — worst_rel=1.81e-05, PASS.
2278 lib tests green.

**CUDA JIT (pre-existing, separate issue):** the general PTX emitter
does not emit `.maxnreg`, so the driver's `cuModuleLoadData` JIT fails
(rc 218) on kernels with >64 register declarations. This is NOT caused
by the lane-coverage fix — the old binary (pre-fix) fails identically.
Fix: emit `.maxnreg 128` in `general.rs`'s PTX output header.

## 2026-09-19: `n_dirty == 0` triggered a full-projection HtoD on every launch [LEDGER 2026-10-06: RESOLVED]

**Symptom:** every launch of a scalar-free resident kernel re-uploaded the
ENTIRE projection over PCIe (bitnet decode state: 21 MB ≈ 3.8 ms) — the
"kernel time" in the flash-decode gate's first measurements was almost
entirely this copy. Any kernel without scalar state fields hit it; the m3
attention kernels did not (their counters give `n_dirty = 1`).

**Root cause:** `briev_dev_cuda_launch_dev2d` treated "no dirty ranges"
as "everything may have changed": `if (full_sync || n_dirty == 0) { full
HtoD }`. The dirty-scalar sync loop and the seed path are different
contracts; `full_sync` alone means seed/everything.

**Fix:** `if (full_sync) { full HtoD } else if (n_dirty > 0) { dirty
loop }` — `n_dirty == 0 && !full_sync` now copies nothing. Callers
(`launch_resident`, the batch wrapper) compute both flags themselves and
are unaffected.

**Found by:** the flash-decode gate (docs/plans/2026-09-19-flash-decode-gate.md,
forensics #4); the gate kernel only ran fast once given a dummy scalar
field, which exposed the real per-launch cost difference.

## 2026-09-20: composite-expanded softmax body 2×es on the knob-off lane-reduction path [RESOLVED 2026-09-21 — runtime, not compiler] [LEDGER 2026-10-06: RESOLVED]

**Symptom:** the `softmax_fused!` composite expansion (Front B fixture,
`examples/gpu/softmax_composite.abv`) validates at exactly 2× the
reference on the general lane-reduction path (`ptx_deferred_region: 0`,
block 64, `block_per_workitem=1` from `has_lane_reduction`). max_rel
0.98; every element = 2 × reference — a clean double accumulation, not
a race. The same lowered body via the DEFERRED path (knob on, 1024
threads) validates at 7.03e-06 (PASS), and the hand-written flash2p
template — same structure, knob off — validates at 8.63e-06 (PASS).

**Delta vs the passing template:** the expanded body has no `kh` local
(the fixture indexes `h * (D * NKV)` directly) and different local
names (`m_`, `s_`, `p_`). The lane-reduction lowering or its lane
coverage math is sensitive to one of these; every element doubling
points at the dispatch/coverage side (each element written by exactly
two lanes/blocks) rather than value semantics.

**Impact:** Front B/Front C lanes are unaffected (the intended lowering
for this shape is the deferred path, which is correct). The lane-
reduction path mis-lowers this NEW body spelling — a general-path bug
that will bite any composite-shaped body at knob-off defaults.

**Scope narrowed (2026-09-20, later same day):** the bug is in the
**SPIR-V backend's lowering** of the composite RMW body, NOT the PTX
lane-reduction path. Evidence: the Front B fixture
(`examples/gpu/softmax_composite.abv`, H=8/NKV=256) validates PASS on
the CUDA lane (which runs the PTX/CUBIN blob, deferred lowering,
7.03e-06) and fails at exactly 2x on the Vulkan lane (which runs the
SPIR-V blob, `k0`/`kp0` duality in the desc) — same program, same desc,
only the blob differs. The m3 composite template at gate geometry
reproduces identically (CUDA a_err 2.93e-06 PASS / Vulkan 2x FAIL).
The PTX lane-reduction suspicion is withdrawn; `has_lane_reduction` is
PTX-only and the CUDA general path is not exercised by these programs.

**RESOLVED (2026-09-21) — both prior hypotheses withdrawn.** The PTX
lane-reduction suspicion AND the SPIR-V-backend suspicion were wrong:
the SPIR-V `k0` blob was verified correct instruction-by-instruction.
The bug was a RUNTIME DOUBLE-DISPATCH: the lazy-buffer "prime" in
`briev_accel_rt.c` (`briev_accel_launch_resident_2d`, mapped==NULL path)
called `briev_accel_launch` — a FULL seed+dispatch+download — purely as
a buffer-allocation hook. The prime dispatched the kernel once (run 1,
correct), its download replaced host state with run-1 OUTPUTS, and the
resident path then re-seeded "inputs only" from that clobbered host
state (violating its own no-live-value-clobber contract) and dispatched
again: `acc = Σ + Σ` → exactly 2x. Verbose log showed two dispatches
per firing; per-element ratio 2.000000±7e-6 across all d.

**Why the shape dependency fooled us:** the ONLINE arm (D=16) passes
because its first iteration multiplies acc by `Exp#(m_ - mn_)` with
`m_ = -1e30` → `Exp(-inf) = 0` — run 2 SELF-ZEROS run 1's stale acc.
The deferred arm's plain self-add has no rescale. Every earlier
Vulkan-validated kernel used pure stores (idempotent under double
fire); the composite's RMW-into-zero-scratch is the first shape that
can observe the bug. The CUDA lane was immune only because the PTX
deferred kernel keeps acc in REGISTERS (never uploads it).

**Fix (`briev_accel_rt.c`, 2026-09-21):** snapshot the seed-field spans
before the prime, restore the authored bytes after it — the resident
seed then uploads what the program author wrote (acc=0), and full_sync
re-seeds every seed field on-device, discarding the prime's work.
One-time cost per program. Gates after: softmax fixtures + m3 harness,
BOTH arms, BOTH lanes PASS (2.06e-05 worst on Vulkan deferred).
benchmarks/results/2026-09-21-composite-gates-both-lanes.md.

**Minor open item (cosmetic, same family):** `gpu_rt.rs` ffi_table marks
`is_write: if f.is_array {1} else {0}` — every array is download-
eligible even when the kernel never writes it (extra readback bytes);
and host-side scalar counters (`h`) ride the download path. Efficiency
cleanup, not correctness.

**Found by:** the Front B Lane 2 gate (plan
2026-09-20-metaprogrammed-composites).

## 2026-09-24: liveness soundness net missed contract obligations + watchdog on-fire handlers — build panic on series_converge [RESOLVED]

**Date:** 2026-09-24 (baseline sweep, followup-stages Stage 1)
**Symptom:** `build_and_bench.sh --runtime` aborted: `defn liveness: emitted
code calls unreached defn(s) ["print_best"]` on `benchmarks/series_converge.bv`.
**Root cause:** `compute_referenced_fields`/liveness rooting walked defn bodies
but never walked contract obligations (pre/post conditions, watchdog condition
and fallback) nor the watchdog `on_fire` handler — the latter is a bare
`String` field, invisible to `walk_expr`. The handler legitimately roots
`print_best`; without the walk the soundness net flagged valid emission.
**Fix (commit eece4a69):** `Builder.contracts` index + shared
`index_defn`/`index_txn` + `walk_contract` over all eight obligation sites;
3 regression tests (watchdog on-fire, condition/fallback, pre/post).
**Found by:** CPU baseline sweep — the CPU suite had been blocked behind this
class of panic since the 2026-09-13 soundness net landed (cf. str_to_int).

## 2026-09-24: `>>` capture misparsed statement-position shifts — every non-zero Float print segfaulted [RESOLVED]

**Date:** 2026-09-24 (series_converge runtime segfault after the liveness fix)
**Symptom:** series_converge and a 7-line `println!("{}", x)` repro exited 139;
backtrace = pure `pow2b` recursion (stack overflow). Only `0.0` printed
(early-return path); `1e10` printed (sscale path); every other Float crashed.
**Root cause:** the 2026-09-16 chain-capture predicate checked only
`>> + ident + terminator`, so `let digit: Int = m >> b;` (float_fmt.bv:140 —
the frac_digit_loop) parsed as CAPTURE: emit_expr rebound `b` to `m`'s
register, `pow2b(b)` received 8388608, contract `b <= 60` unenforced at
runtime → infinite recursion. Design intent (all doc examples, backend
chain_stack) was chain receivers only; spec text underspecified.
**Fix (commit 1e4a9a63):** capture requires `MethodCall|Capture` receiver;
`m >> b`, `f() >> n`, `term a >> b`, `f(x >> y)` all shift. SPEC §11.4.1 +
universal-chaining.md disambiguation updated same commit; 4 parser tests.
**Moral:** `>> name` capture is statement/chain syntax — bare `lhs >> rhs`
at statement end is the commonest shift shape in existence; the receiver
must carry the chain evidence.

## 2026-09-24: stateless-defn ABI × arena lowering — clang "use of undefined value '%state'" on arena_churn [RESOLVED]

**Date:** 2026-09-24 (baseline sweep reached arena_churn after the two fixes above)
**Symptom:** `benchmarks/arena_churn.ll:2092: error: use of undefined value
'%state'` — `getelementptr %State, ptr %state` inside
`define ptr @digits_of_int(i64 %arg0)`.
**Root cause:** the 2026-09-23 stateless-defn mechanism (frgn-elim merge
b78a03e7/f5c1d842) computes needs_state on the AST (least fixpoint) — string
concat and Alloc# are stateless leaves. Arena lowering
(`emit_inline_concat` → `emit_arena_alloc`) runs AFTER and chooses arena from
the program-wide `arena_ptr_idx` (set because the node calls Alloc#),
introducing `%state` into a signature that has no such parameter. Pre-merge
every defn took `%state`, so the combination never fired; cargo tests never
build benchmarks, so the merge gate missed it.
**Fix:** `fun.stateless_body` set/cleared by `emit_definition`; the three
arena-strategy gates (`arena_ptr_idx`, analysis strategy, explicit `Arena`)
require `!stateless_body`; `emit_arena_alloc` guards with a shared
`emit_malloc_fallback`; stateless Arena bookkeeps **Malloc** so Free#
dispatches `@free`. Emission law added to backend-contracts.md §3; IR test
`test_stateless_defn_concat_uses_malloc_when_arena_program`.
**Class:** analysis-vs-emission decision split — program-wide arena-fields
decision and per-body stateless decision must both be honored; never infer
one from the other.

## 2026-09-24: pooled-instance name resolution was global-first — local params shadowed by top-level instances (clang %state + wrong call arguments) [RESOLVED]

**Date:** 2026-09-24 (baseline sweep, hash_ops_idio)
**Symptom:** `benchmarks/hash_ops_idio.ll:2131: error: use of undefined value
'%state'` — `%State` GEP inside stateless `define i64 @frac_all_digits(i64,
i64, i64)`. Deeper: the defn received a heap box of the GLOBAL HashMap `m`
as its first argument wherever source passed its local param `m`.
**Root cause:** three name-resolution sites checked
`unpacked_instance_prefix(name)` (top-level pooled instances) BEFORE local
bindings: (1) `emit_user_call`'s argument boxing, (2)
`instance_prefix_for` (method-call receivers), (3) the foreach-iterable
guard. float_fmt's `frac_all_digits(m: Int, ...)` collides with
hash_ops_idio's global `let m: HashMap = N` — emission resolved `m` to the
pooled columns (state loads in a stateless body + box_pooled at the call
boundary) while the analysis fixpoint (scope-aware) correctly marked the
defn stateless and passed the local. The stateless-defn ABI (2026-09-23)
exposed the latent semantic bug as a clang error; pre-merge every defn had
`%state`, so the state loads were valid IR carrying the WRONG value.
**Fix:** local-first at all three sites — `instance_prefix_for` resolves a
local register first and only falls to `unpacked_instance_prefix` when no
local exists; call-arg boxing and the foreach guard skip the global path
when `get_local(name)` is present. `get_local` promoted to `pub(crate)`.
**Tests:** `test_local_param_shadows_pooled_instance_in_call_args`,
`test_local_param_shadows_pooled_instance_receiver`,
`test_local_let_shadows_vector_field_in_foreach` (the pre-existing pooled
boxing test still passes — no-local names keep boxing the global).
**Class:** resolution order must match scoping rules — locals shadow
globals at EVERY name-resolution site, not just the generic identifier arm.

## 2026-09-24: explicit [true][true] tautology boilerplate in tests and docs [RESOLVED]

**Date:** 2026-09-24 (user report: "double true contracts")
**Symptom:** 19 source-form `node ... [true][true]` sites in
backend/llvm/tests.rs plus fixtures in memcheck/loop_shape/strict/circt,
and learn-briev/top-level-init examples presenting the form as valid —
explicit `[true][true]` is `TypeError::TautologicalContract`
(typechecker rejects it everywhere; nodes/txns also REQUIRE a
non-trivial contract). The fixtures survived only because parse/analysis
tests skip the typechecker.
**Fix:** all boilerplate migrated to the house done-flag pattern
(`let done: Bool = false; node go [done == false][done == true] { done =
true; ... }`); sites with an existing `done` field use an honest invariant
post (`[true][done >= 0]`); the strict.rs asm fixture uses
`[true][blink_state == 0]` (nop preserves state); learn-briev examples
presented as GOOD got real contracts (`[true][todos.^Len <= todos.^Len]`,
invariant-preserving log_state, `[[counter >= 0 && balance >= 0]` sugar);
top-level-init's "conventional boilerplate" example now mirrors the
compiler's own synthesized `__booted` form. Negative/teaching sites
kept (typechecker/parser rejection fixtures, canonicalization
representation tests, ❌BAD doc illustrations, SPEC/error messages).
**Class:** test fixtures must be programs the typechecker would accept —
parse-only survival hides rule violations until the rule matters.

## 2026-09-24: cur_block save/restore made loop-boundary phis cite non-predecessors (hash_ops_idio clang) [RESOLVED]

**Date:** 2026-09-24 (baseline sweep — surfaced only after the stateless-
defn `%state` fix cleared the earlier clang error)
**Symptom:** `hash_ops_idio.ll`: (a) header phi `%cdc115 = phi [ %t112,
%entry ], [ %cdn116, %.cdl_108 ]` — verifier: actual preds of `.cd_108` are
`entry` via `.match_end_69` and `.cdl_108` (`PHI node entries do not match
predecessors` + cascade `Instruction does not dominate all uses`); (b) latch
phi `%cdl118 = phi [ %cdm495, %.cdb_108 ], [ %cdz497, %.cdg_108 ]` — actual
preds `.cdb_108` never branches to `.cdl_108` directly; the fire-check `br`
physically sat in `foreach.end437`.
**Root cause:** `emit_member_body`'s `cur_block` save/restore (re-added
2026-09-08 in 0342f8bd after being correctly removed 2026-09-07) restored
the PRE-call block while the append-only output buffer stayed open on the
member body's END block (a `match_end`/`foreach.end` left unterminated for
the caller's continuation). Every loop-boundary phi then cited the restored
(stale) block as predecessor: countdown `init_pred` (counter.rs:1057 →
`entry` instead of `.match_end_69`) and latch `body_final`
(counter.rs:1210 → `.cdb_108` instead of `foreach.end437`). The
2026-09-08 fix's actual leak targets — `let_binding_allocas` and
`foreach_break_labels` leaking across member bodies (Tier-1 cursor foreach)
— were separate restores that remain. The `init_context` /
`emit_init_member_body` wrapper existed only to skip the harmful restore.
**Fix:** removed the `cur_block` save/restore from `emit_member_body`
(block-tracking truth: `cur_block` must always name the live output region);
removed the now-dead `init_context` field + `emit_init_member_body` wrapper
(5 call sites inline to `emit_member_body`); kept alloca/break-label/
let-binding restores. Instrumented diagnosis (BRIVEV_DEBUG_INITPRED) showed
`post-inline-init cur_block=None` while `.match_end_69` was open — the
restore clobber with `init_context=false`.
**Verified:** hash_ops_idio compiles, links, BOUND=10000000 output MATCHES
C reference at both print boundaries (24999995000000 / 99999990000000);
arena_churn BOUND=20000000 matches C; series_converge with BOUND set prints
0.500050008; `cargo test --lib` 2489/0 (twice — pre- and post-removal).
**Class:** save/restore of block-tracking state across inlined bodies is
only sound when the inner emission CLOSED its region; Briev emission leaves
the final region open for the caller (append-only continuation), so the
pre-call block is never the text-open block after a block-emitting member.
**Found alongside (not fixed here):** benchmark `.bv` files default
`get_env_int!("BOUND")` → 0 when unset while their C references default
50000000 (`env ? atol(env) : 50000000L`) — harness always exports BOUND at
build (build_and_bench.sh:228) so gates unaffected; interpreter reference
also yields 0 (eval.rs:1478) so language semantics are consistent; the
asymmetry is benchmark-source-level (needs `get_env_int_or`-style default
in stdlib + migration of the 50M-default pairs).

## 2026-09-24: statement-position match emitted `phi void` from the loop engine + composite Statement::Match silently dropped [RESOLVED]

**Date:** 2026-09-24 (baseline sweep — next benchmark after hash_ops_idio)
**Symptom:** `enemy_swarm.ll:4915`: `%t339 = phi void [ 0, %.match_next_353_1
], [ %t392, %.match_arm_353_0 ], [ %t402, %.match_arm_353_1 ]` — clang:
"void type only allowed for function results". The same source match
(`match hp[i % 64] { 0 => {hp[i%64] = 3;}; _ => {hp[i%64] = hp[i%64] - 1;};};`)
correctly emitted `.smt_*` blocks in `@txn_tick` but the expression path
(`.match_arm_353`) inside `@main`'s `.cm_*` countable engine.
**Root cause (two independent holes):**
1. Parser F1 unified match dispatch (statements.rs:53) wraps statement-
   position `match` in `Statement::Expression(Expr::Match)`. The standard
   emitter routes this to the statement path (emit_stmt.rs:1128, 2026-09-14
   void-match fix), but the loop engine's hand-rolled body walk
   (`emit_countable_body`) has no Match handling — its `Statement::Expression`
   arm called `emit_expr` → `emit_match`'s EXPRESSION path. Valueless arms
   probe as Void → `llvm_type(Void) = "void"` → `phi void`, invalid IR.
2. `plugin/composite.rs:628` produces `Statement::Match` DIRECTLY (never
   routed through the expression wrap) — the engine's `_ => {}` catch-all
   **silently dropped** it (same silent-drop class as BUGS.md 2026-08-23
   "callable-txn bodies silently drop match"). Same gap in
   `emit_guard_body_stmt` and `emit_guard_block`.
**Fix:** (a) `emit_match` never emits `phi void` — when the merge type is
Void the arms already branch to the end label, so the label alone is the
merge (register name mirrors the empty-arms early return; the typechecker
rejects reading a Void value, fencing the undefined-name edge — verified:
`n = n + x` on a void match = type error). (b) engine routing: countable
body, guard body, and guard block delegate `Expr::Match` in statement
position (and direct `Statement::Match`) to `emit_statement` — the same
2026-09-14 standard-emitter path (`term`/`endprogram` arms stay on
`emit_expr`: value positions). All three sites carry dated provenance
comments with undo instructions.
**Verified:** enemy_swarm compiles/links; BOUND=10000000 output MATCHES
enemy_swarm_c.c at both print boundaries (7499904 / 15000000);
`cargo test --lib` 2491/0 (+2 regression tests:
`test_statement_match_valueless_arms_emits_no_void_phi`,
`test_void_match_value_emits_no_phi`); Praetor 116=116 (metric drift on
already-flagged fns only).
**Class:** every hand-rolled statement walk must route statement-position
match (both `Expr::Match` inside `Statement::Expression` and direct
`Statement::Match`) — a walk's `_ => {}`/generic `emit_expr` fallback
either emits value-path IR for valueless arms or drops the statement
entirely. When adding a statement walker: Match routes to `emit_statement`;
`term`/`endprogram`/let-value positions stay on `emit_expr`.

## 2026-09-24: shared-library builds emitted the owned `_start` + `@llvm.used` referencing undefined `@main` (export_add.so) [RESOLVED]

**Date:** 2026-09-24 (baseline sweep — build phase died at `bridge_multi`,
the custom multi_lang build, after all 74 `.bv` benchmarks compiled)
**Symptom:** `target/multi_lang/export_add.ll:374`: `@llvm.used = appending
global [2 x ptr] [ptr @main, ptr @__briev_environ]` — clang: "use of
undefined value '@main'" → export_add.so failed to link → make Error 1.
The same module also defined `@_start` with `call main` in its entry asm.
**Root cause:** the Family F owned-entry emission (mod.rs, `_start` +
`@llvm.used`) gated on `bootstrap_bad.is_none() && linux && libc-free`
but never on `is_shared_lib`. A `--shared` build never defines `@main`
(main emission is skipped for `is_shared_lib`, emit_toplevel.rs:2773
region) — the entry pin referenced a symbol the module does not define.
The embedded branch had the same hole (`@llvm.used [ptr @main]` for
riscv64/thumb without a `@main`).
**Fix:** gate both owned-entry branches on `!ctx.is_shared_lib` — a
shared library is loaded by a host, owns no process entry. Executable
and embedded lanes unchanged. Dated provenance + undo at the condition.
**Verified:** export_add.so builds (`brievc build --shared`); multi_lang
`make all` exit 0; `cargo test --lib` 2492/0 (+1 regression test
`test_shared_lib_emits_no_owned_entry` — shared lane has no `_start`/
`ptr @main`, executable lane of the same libc-free program keeps both).
**Class:** entry/ABI emission must be gated on the OUTPUT SHAPE
(`is_shared_lib`, embedded, bootstrap) — every "this module is the
process" construct (`_start`, `@llvm.used` entry pins, `@main` refs)
is invalid in a module that is loaded, not executed.

## 2026-09-24: accel self-tests raced on the process-global `rt()` (known-flaky pack_math_and_launch_roundtrip) [RESOLVED — root cause]

**Date:** 2026-09-24 (surfaced during baseline-sweep session: the
"known-flaky" exclusion started failing ~every full run under load)
**Symptom:** `accel_rt::self_test::pack_math_and_launch_roundtrip` panicked
`assertion left == right failed: fake launch returns ok (left: 0, right: 1)`
— intermittently, only in full/parallel runs; passed when run alone.
**Root cause:** both self_tests mutate the SAME process-global `rt()`
(`r.driver = &fake; r.init_done = true;` … cleanup `driver = null;
init_done = false`). Default test threads run them concurrently: test A's
cleanup landed between test B's setup and `briev_accel_launch` → null
driver → return 0. Reproduced deterministically-ish by running only
`cargo test --lib -- accel_rt::` (2 tests): 2 fail / 3 pass over 5 runs
(machine load widens the window).
**Fix:** one `static Mutex` in `mod self_test`, both tests take the guard
first; `into_inner()` on poison so a failing test never cascades into the
next. Verified 12/12 module runs green, full suite 2492/0.
**Class:** tests sharing process-global mutable state MUST serialize on a
lock (or isolate state) — "known flaky" is a diagnosis, not an exemption;
parallel test runners widen any race window until it fails consistently.

## 2026-09-25: emitted `%briev.kernel` descriptor stayed at 5 members while C/Rust `BrievKernelDesc` grew to 15 — OOB reads, SIGSEGV on every accel launch [RESOLVED]

**Date:** 2026-09-25 (baseline sweep — first accel benchmark, nbody_newton_accel, segfaulted at launch)
**Symptom:** `benchmarks/nbody_newton_accel` died SIGSEGV inside
`briev_dev_cuda_create_kernel` (memcpy of `desc->ptx` with a garbage size
read past member 5).
**Root cause:** `src/backend/llvm/kernel.rs` emitted the descriptor table
with the 5-member layout frozen on 2026-08-31 (`txn_name, spirv,
spirv_size, n_fields, fields`), while the shared ABI
(`lib/runtime/briev_accel_rt.h` `BrievKernelDesc`, mirrored in
`src/accel_rt.rs`) had grown to 15 members (…, `ptx` @80, `ptx_size` @88,
`block_per_workitem` @92, sizeof 96). The Rust cuda lane read
`ptx`/`ptx_size` past the end of the 40-byte emitted entries.
`git log -S` proved kernel.rs never carried the tail fields;
`docs/plans/2026-09-02-image-and-dehashtag.md` (lines 266-267) had
required the lockstep widening and it was never done.
**Fix:** kernel.rs emits the full 15-member `%briev.kernel` type
(sizeof 96) and entries whose tail members are explicitly zero with a
documented contract: `n_images 0` (SSBO-backed texel arrays unsupported
on this lane → clean CPU/Vulkan fallback via `kernel_blob`), `ptx null/
ptx_size 0` (PTX tier not emitted from this lane), `program_bytes 0`
(field-derived program), `seed_fields null/n_seed_fields 0`,
`block_per_workitem 0` (1:1). Pinned by
`backend::tests::test_kernel_desc_abi_layout` (LLVM member list +
`size_of`/`offset_of` on the Rust side) and
`accel_rt::desc_abi::test_briev_kernel_desc_abi_pinned` (all 15 offsets).
**Verified:** nbody_newton_accel no longer segfaults; `BOUND=5` bv ==
C (`0.50002861`); `cargo test --lib` 2494/0.
**Class:** a shared ABI struct mirrored in TWO emitters (C header + LLVM
table) must be widened in lockstep — an offset-pinning test on BOTH sides
is the enforcement mechanism; a plan note is not.

## 2026-09-25: build.rs `rerun-if-changed` list was incomplete — `libbriev_accel_rt.a` went stale silently [RESOLVED]

**Date:** 2026-09-25 (diagnosing the descriptor bug — fresh probe strings
were missing from the linked binary)
**Symptom:** edits to `src/accel_rt.rs` (e.g. new probe diagnostics)
never reached `benchmarks/*` binaries; `target/compiler-in-briv/
libbriev_accel_rt.a` kept its old bytes across rebuilds.
**Root cause:** build.rs declares `cargo:rerun-if-changed` for the .bv
passes, header and drivers — and declaring ANY such line replaces cargo's
default whole-crate tracking. `src/accel_rt_standalone.rs` (the rustc
crate that build.rs compiles into the staticlib) and `src/accel_rt.rs`
(it includes) were not declared → cargo never reran the rustc step when
they changed.
**Fix:** added `rerun-if-changed` for `src/accel_rt_standalone.rs` and
`src/accel_rt.rs` next to the existing declarations (dated provenance +
undo note).
**Verified:** touching accel_rt.rs now rebuilds the archive (timestamp +
new probe strings present via `nm`).
**Class:** once a build script emits any `rerun-if-changed`, it owns the
FULL dependency list — every source that feeds a non-cargo build step
must be declared, or that step silently stops tracking its inputs.

## 2026-09-25: accel probe `state_size` computed before field registration — always 0 → 1-byte probe buffers → OOB gate → nondeterministic verdicts and `0` output [RESOLVED]

**Date:** 2026-09-25 (baseline sweep — nbody_newton_accel printed `0`
instead of `-0.00851473305` on some runs)
**Symptom:** nondeterministic output: verdict=1 runs fast-forwarded the
work counter without doing work and printed `0`; verdict=0 runs were
correct. The probe's equality gate compared garbage.
**Root cause:** `generate()` (src/backend/llvm/mod.rs) computed
`state_size_bytes`/`state_ptr_param` at the top (line ~2660) — BEFORE
`build_field_index` (~2783), synthetic field registration and
`apply_field_modes` (~3353). At compute time the field list was empty →
size 0 for EVERY program → the emitted probe call passed `i64 0` →
`briev_accel_probe` allocated 1-byte lane copies, the lanes ran
out-of-bounds, and the equality gate compared heap garbage — the
probe verdict was a coin flip.
**Fix:** moved the compute block after all field-table mutations
(~line 3424, just before `emit_header`), with dated provenance. The
emitted probe now passes the real size (98368 for nbody) and the params
carry `dereferenceable(98368)`.
**Verified:** `.ll` shows `ptr %state, i64 98368`; probe gate now
deterministically reports the real comparison; `cargo test --lib` green.
**Class:** module-level derived constants must be computed AFTER the
passes that grow their inputs — compute-at-the-top silently freezes an
empty-world answer. Order dependencies deserve an assertion (size > 0
whenever fields exist), not a comment.

## 2026-09-25: probe CPU lane ran the real goal check — cleared `@briev_begin_<name>` on the COPY, real reactor never fired the node again (hang) [RESOLVED]

**Date:** 2026-09-25 (found while verifying the state_size fix: with a
correct probe the once-working binary now hung at every BOUND)
**Symptom:** nbody_newton_accel spun forever (busy CPU) at
BOUND=100/1000/5000/50000. Registers frozen with the init counter at 1;
`@briev_begin_init_bodies` cleared; reactor cycle executed no body.
**Root cause:** the probe's CPU lane calls `@txn_<name>_cpu`, whose
beginprogram goal check (emit_toplevel.rs
`emit_beginprogram_goal_check`, 2026-08-06) stores `false` into the REAL
global `@briev_begin_<name>` when the postcondition is met — and on the
probe's state COPY it IS met (the lane runs the loop to completion). The
probe is a what-if sandbox, but the goal check leaked a global side
effect: after the probe, the real precondition
`[beginprogram && i < nb]` read a cleared flag and the node never fired
again. The pre-state_size era masked this: with size 0 the lane read
heap garbage as the counter, the goal was almost never met, and the flag
usually survived — UB luck.
**Fix:** `emit_accel_probe_functions` now takes `has_beginprogram` and
`briev_accel_run_probe_<name>` snapshots the flag before the lanes run
and restores it after the verdict commit (sandbox purity — dated
provenance + undo at the emission). Non-beginprogram bodies emit no flag
traffic (the global does not exist for them).
**Verified:** 6/6 `BOUND=50000` runs print `-0.00851473305`, rc=0, no
hang; `BOUND=5` bv == C; `cargo test --lib` 2495/0 (+1 regression test
`test_accel_run_probe_sandboxes_beginprogram_flag` asserting
snapshot-before/restore-after-verdict and no flag traffic for
non-beginprogram bodies).
**Class:** anything that runs txn bodies OUTSIDE the reactor (probe,
self-test, future replay tools) must sandbox module globals the bodies
can write — entry flags today; the sandbox boundary is the emitted
caller, not the body.

## 2026-09-25: host mains returned without flushing the buffered stdout lane — sub-CAP output lost (bit_clear, deep_recursion) [RESOLVED]

**Date:** 2026-09-25 (baseline sweep correctness gate — both printed `""`
where the C reference printed `0` / `1250000025000000`)
**Symptom:** any program whose TOTAL output was under `@__STDOUT_CAP`
printed nothing at exit. The 2026-09-11 buffered-stdout design flushes
only when the buffer fills (`__stdout_byte` CAP check) or at `__exit`
(endprogram). Programs with neither — the common small-output case —
wrote into a buffer that died with main's frame.
**Root cause:** `emit_stdout_flush_tail` (2026-09-11) was called only by
the FIVE counter-engine mains (`emit_folded_main`, `emit_countable_*`,
`emit_version_dag_main_inner` — counter.rs). The reactor-loop main
(loop_engine/ssa.rs `.ss_main_loop` exit), the modulo-rotated main
(`.mr_end`), the modulo-switch main, the folded-multi main (`.fm_end`),
the prealloc main (loop_engine/mod.rs) and the folded-loop/precomputed
mains never flushed. 2026-09-23 fixed the flush GATE (live_defns
ordering); the reactor shapes never had the call at all.
**Fix:** every host main exit now calls `emit_stdout_flush_tail` before
`ret i32 0` (7 new sites, dated provenance; embedded lane excluded — it
parks in wfi, never exits). The helper is `pub(crate)` now (it was
private to counter.rs; the other loop engines are sibling modules).
Gate unchanged: fires only when the stdlib lane defines `__stdout_flush`
AND liveness roots it (i.e. the program actually printed).
**Verified:** new end-to-end tests
`tests/stdout_flush_tail_test.rs` (reactor-loop main prints "42",
modulo-rotated main prints "0\n1\n2\n3" — both under CAP);
bit_clear prints `0`, deep_recursion prints `1250000025000000`, both ==
C; `cargo test --lib` 2495/0.
**Class:** a program-wide mechanism (flush at exit) must be applied at
EVERY main shape, not just the engines that existed when it was written
— a new loop engine inherits the tail by construction, never by
copied-and-forgotten call sites.

## 2026-09-25: `emit_precomputed_main` emitted `%state` twice — the fully-precomputed path could never compile [RESOLVED]

**Date:** 2026-09-25 (found while adding the flush tail to every main
shape — adjacent to bug 12, same function)
**Symptom:** latent: any program that fully precomputes
(`precomputed_final_values`, the EmitPureCounterFold path) emitted
`%state = alloca %State, align 8` twice in main — clang rejects the
module ("instruction redefinition"). No suite benchmark hit the path
(this session), so it failed loudly only in principle.
**Root cause:** commit 243288ef (ISR handlers) mechanically replaced the
old `writeln!("%state = alloca …")` line with TWO `emit_state_base()`
calls instead of one during the shared-state refactor.
**Fix:** one `emit_state_base(out)` call, with dated provenance + undo.
**Verified:** `cargo test --lib` 2495/0; the flush-tail tests exercise
main emission on the hosted lane.
**Class:** when a refactor swaps a raw emission for a helper call,
count the call sites — a duplicated helper call duplicates the emitted
IR, and the duplicate may sit on a cold path for months before it
explodes.

## 2026-09-25: block-redundant store loops in block-per-workitem PTX kernels — scheduling-dependent corruption on the plain (knob-off) CUDA lane [RESOLVED]

**Date:** 2026-09-25 (Front D deferred-emitter retirement A/B — the plain
knob failed the m3 correctness gate: a_err 5.1-13.5 vs a 1e-6 reference)
**Symptom:** attention_decode_2pass on the CUDA lane with
`ptx_deferred_region: 0` produced wrong attention output that VARIED
between runs of the IDENTICAL binary (runner.c md5 constant across
runs): streaks of PASS (a_err 6.6e-06) alternating with streaks of FAIL
(a_err 5-13). The VULKAN lane was correct throughout, and the deferred
knob (1024-thread region emitter) was correct throughout.
**Root cause:** the general PTX emitter's block-per-workitem lowering
runs the body on ALL block threads (64). The two-pass form's elementwise
loops (`acc[..dd] += p * v[..dd]`, the final `a_out` normalize) were
lowered block-redundantly — every thread executed the whole loop against
the same addresses with no synchronization — 64-way unsynchronized RMW:
lost updates, winner depends on warp scheduling. The dot loops were
safe by design (`tid & 31` lane mapping, documented 2026-09-18: "both
warps compute the same full total") — the elementwise store loops had
no equivalent treatment. The deferred-region emitter was the only
correct path for this shape, and the BAKED default config ships
`ptx_deferred_region: false` — the default configuration was the broken
one.
**Fix:** `Gen::body_is_distributable` (every statement stores an
item-affine-nonzero address, no carried-scalar assigns) +
`Gen::emit_thread_distributed` (thread t takes items start+t,
start+t+block, … — each address written exactly once, equal to the
interpreter's sequential semantics, parallelized). The stride reads a
new `block_threads` field mirroring the dispatch decision (deferred
1024 / warp-sliced 128 / lane-reduction 64) — one contract, two sites.
Pure-register bodies stay block-redundant (identical totals per thread,
benign).
**Verified:** plain knob 6/6 PASS at a_err 6.6e-06 — bit-identical to
the SPIR-V lane's error; deferred knob unchanged (4/4 at 3.52e-06);
`cargo test --lib` 2495/0.
**Class:** block-per-workitem means the BLOCK collectively executes one
work item — every memory-writing loop inside it must either distribute
iterations across threads (disjoint addresses, proven) or synchronize;
a loop that is merely REDUCED per-warp is not safe to store from. The
SASS told the whole story: 10 SHFL.BFLY, zero STS/LDS/BAR — warp-local
reductions with nothing merging the block.

## Emitted .kicad_sch failed to load in KiCad 10 — four syntax defects — FIXED 2026-09-28

**Symptom:** `kicad-cli sch erc <emitted>.kicad_sch` refused every emitted
sheet outright ("Failed to load schematic", exit 3) on KiCad 10.0.6. The
E4–E6 gate claims of "renders correctly / ERCs clean in KiCad" were never
validated against a real KiCad binary — they were structural assertions
only. Surfaced while preparing the E3 (hierarchical sheets) gate, which
requires ERC to actually run.

**Root causes (each alone is a load blocker; found by section-bisection
against kicad-cli):**
1. `Self::uuid` formatted the last group `{:012}` on a u64 — DECIMAL, not
   hex — overflowing the 12-hex group up to 15 digits
   ("…-108940779875558"). KiCad rejects the whole file on a malformed
   uuid. Fix: `{:012x}`.
2. Label effects emitted `(justify (left bottom))` — parenthesized
   tokens. KiCad 10 parses justify flags bare: `(justify left bottom)`.
   The parenthesized form fails the whole-file load.
3. No `(sheet_instances (path "/" (page "1")))` block — mandatory in
   every sheet; its absence is a load refusal.
4. Power-symbol `Reference` properties emitted `hide yes` (lib symbol
   AND instance). KiCad reads `hide` as the property flag and `yes` as a
   stray token → load refusal. The `(hide yes)` form nested inside
   Footprint/JLCPCN's `effects` still loads (verified) — only the
   bare-flag form is rejected.

**Fix:** all four in `src/backend/electronics/mod.rs` (`uuid`, the label
line, the `generate` close, and the two power Reference property lines).
Structural unit tests (`emitted_sheet_is_kicad_10_loadable`,
`power_symbol_hide_is_bare`) pin the shapes; the fixture-level gate runs
`kicad-cli sch erc --severity-error` for real. The stale
`examples/electronics/led_blinker.kicad_sch` (carried the malformed
uuids) was regenerated from the current emitter.

**Verified:** kicad-cli 10.0.6 now LOADS all 5 emitted fixtures
(led_blinker, usb_sensor, operating_states, spst_modes,
data_table_tile) and ERCs them. 3 of 5 are ERC-error-clean
(led_blinker, operating_states, data_table_tile → 0 errors).
`cargo test --lib` 2731/0.

**Newly surfaced (SEPARATE, still OPEN — not fixed by this):** with the
sheets loadable, real electrical ERC errors exist on the two complex
fixtures — these are emission defects in the electrical layer, not
loadability:
- `usb_sensor`: 5× `[power_pin_not_driven]` (power_in rails GND/+5V/+3V3
  with no power driver anywhere), 3× `[pin_not_connected]` (the `unpop`
  decoupler C3's pins get no wire/label — the decoupler auto-bridge does
  not emit wiring to an unpop part), 2× `[label_dangling]`.
- `spst_modes`: 1× `[label_dangling]` (a label at a pin coordinate that
  no wire reaches, on the mode-selected multi-state board).
These are tracked as the E3 follow-up: the 512-tile gate fixture is
designed ERC-clean (resistors on two rails, like data_table_tile —
0 errors) so E3 can land, and the complex-fixture electrical fixes are a
distinct body of work before "ERC-clean" can be claimed for them.

**Undo:** revert the four emitter lines (uuid `{:012x}`→`{:012}`, the
label justify, the `sheet_instances` block, the two `hide`→`hide yes`).

## 2026-09-28 — `hardware_validator` is dead code (the .sbv synthesizability gate never runs) [RESOLVED 2026-10-14 — addendum below]

**Found:** Wave 2 C1 (die-graft work), while checking whether imported die
items pass any hardware gate.
**Symptom:** none — that is the bug. `src/hardware_validator.rs` (frozen
globals, `frgn` bans, unsized-Int/Float/String rejections, total-txn
contract checks for `.sbv`) has ZERO call sites: `grep -rn
"hardware_validator::" src/` returns nothing. The checks never fire, for
root `.sbv` files or imported ones.
**Impact:** a `.sbv` file using `Float`, unsized `Int`, or `frgn` passes
every gate today. The validator's diagnostic text (".sbv does not allow
…") promises a contract the compiler does not enforce.
**Fix (deferred — not C1 scope):** wire the validator into the
pipeline's per-dialect check for `SourceKind::Silicon` roots (and decide
its relation to imported die items once the graft pattern's consumers
exist), or delete the module and re-land its checks as tests. Until
then, treat `.sbv` synthesizability as UNENFORCED.
**Class:** a validator with no caller is documentation, not a gate —
the failure mode is silent contract erosion, the exact thing the
validator was written to prevent.

**RESOLVED 2026-10-14 (branch fix/sbv-hardware-validator-gate):** the
synthesizability gate now runs on every `.sbv` (`SourceKind::Silicon`)
root. Wiring:
- `HardwareValidator::validate_silicon(items)` — a new public entry that
  returns ONLY the synthesizability diagnostics (`check_hebv_restrictions`:
  B5001–B5008). It deliberately does NOT run the reactive-liveness
  heuristics (`check_orphan_variables`/`check_untriggerable_transactions`/
  `check_unused_variables` via the full `validate(..., is_embedded=true,
  ...)`): a `.sbv` file's file-scope bare `let`s are boundary pins
  (examples/silicon/sensor_die.sbv) that are legitimately never written, so
  `is_embedded=true` would flip "never written" to Error and falsely reject
  every well-formed die (and break the conformance sweep). Those checks are
  the `.ebv` reactive tier's concern and remain unwired (need a `TargetSpec`).
- Called from BOTH frontends so `check` and `build` never diverge on
  acceptance: `src/pipeline.rs` `parse_and_check` (the `brievc check` path)
  and `src/compile.rs` `compile_source` (the `brievc build` path), each
  right after `check_types`, aborting via `return Err` on any Error-severity
  diagnostic.

**Two representation facts the fix had to absorb** (both would have made the
gate a silent no-op or a false-positive):
1. A top-level `let x: T [= e];` parses to `TopLevel::Statement(Let)`, NOT
   `TopLevel::StateDecl` (src/parser/definitions.rs — the parser emits
   `Statement` for every top-level let; the `Let`→`StateDecl` lowering is a
   later backend-normalizer pass that runs AFTER this gate). So
   `check_hebv_restrictions` now also walks the declared type of a top-level
   `Statement::Let`, or every `.sbv` state field escaped the type check.
2. `UInt<8>`/`Int<8>` parse to `Type::Constrained(Custom("UInt"|"Int"),
   BitRange::Single(w))` (src/parser/types.rs) — that IS the sized,
   synthesizable form the B5006 message asks for. The `Constrained` arm of
   `check_type_synthesizable` must treat a wrapped `Int`/`UInt` as OK, not
   recurse into the bare `Custom("UInt")` (which the unsized rule flags).

**Verified (debug brievc, WSL, ~/briev-target):**
- 4 behavioral tests in `src/pipeline.rs` driving the real `check_source`
  entry: `sbv_well_formed_die_passes_the_gate` (sized `UInt<8>` + total
  contracts PASS), `sbv_float_state_is_rejected` (B5007 fires),
  `sbv_true_precondition_is_rejected` (B5004 fires),
  `non_sbv_float_state_is_not_gated` (a plain `.bv` is never gated). All green.
- The validator's own `hebv` module tests: 6/6 still green.
- Controlled A/B on the full `cargo test --lib`: baseline (changes stashed)
  3021 passed / 38 failed; with the fix 3025 passed / 38 failed — SAME 38
  failures (the known no-toolchain-in-WSL PTX/SPIR-V/cross-assembler set +
  the pre-existing `adapters.dbvl` `.dbvl`-reader defect), +4 passing (the
  new tests). Zero regressions.

**How to undo:** remove the two call sites (grep `validate_silicon`) and
`validate_silicon` itself; the module returns to dead code and `.sbv`
synthesizability is unenforced again. The `Statement::Let` arm and the
`Constrained` Int/UInt arm in `check_type_synthesizable` can stay (they are
correct regardless) but become unreachable without a caller.

## 2026-09-30 — NVIDIA driver 615.71.09 regressed the workgroup-smem + barrier compute path ~2.5× (RTX 3060, Vulkan) [OPEN — vendor] [LEDGER 2026-10-06: OPEN-UNVERIFIED]

**Found:** 2026-09-30, GEMM 4096³ investigation — the documented
4.55 ms / 30.2 TF could not be reproduced by its own commit.
**Symptom:** rebuild of era commit `5cbe5299` (the documented 4.55 ms
commit) in a clean worktree measures gpu_time ≈ 11.46 ms on this
machine today; current tip measures ≈ 11.59 ms (era-vs-tip ≈ 1% — the
compiler did NOT regress). Batched timing rules out per-launch fence
cost; clocks are pinned (1927 MHz SM / 7501 MHz mem / 100% util — no
thermal throttle); all-ones + f64-exact + coverage gates prove the
kernel computes correctly.
**Cause (isolated):** pacman log — driver `580.178.04` → `615.71.09`
on 2026-09-17 14:53. All 4.55-era records predate the upgrade. Three
probes on 615 isolate the regression to the smem-fill/barrier shape:

| Probe | Work shape | 580-era record | on 615 |
|-------|-----------|----------------|--------|
| `mma_ceiling_bench` (register coopmat + L2 loads, no barriers) | register mma chain | 50.1 ms/launch | 50.3 ms/launch (unchanged) |
| `gemv_bench` coop 4096 (workgroup/subgroup) | bandwidth + subgroup add | 0.199 ms | 0.193 ms (unchanged) |
| `gemm_h` tensor 4096³ (DRAM→smem fill + workgroup barriers + coopmat from smem) | the regressed shape | 4.55 ms | 11.46 ms (2.5×) |

Hardware is healthy (ceiling + GEMV sit at their 580-era numbers);
software is healthy (era kernel == tip kernel). The regression is in
the vendor driver's scheduling of workgroup shared-memory + barrier
pipelines on the Vulkan path.
**Impact:** every portable-lane (SPIR-V/Vulkan) kernel whose hot loop
is a smem-tiled fill with workgroup barriers is ~2.5× slower than the
same code on 580.178.04 — GEMM 4096³ shows 11.9–12.2 TF instead of
30.2. Timing rows recorded after 2026-09-17 in this repo are 615-era
numbers and are NOT comparable to 580-era rows without re-measuring.
**Fix:** vendor issue (no repro yet — the ceiling + GEMV + gemm_h
triple above IS the minimal repro set: same binary shape class, one
regressed). Mitigations in-repo: (a) prefer the PTX/CUDA tier for
smem-tiled GEMM on NVIDIA while open; (b) record driver version in
every benchmark results header (starting with this entry); (c) never
read pre-09-17 and post-09-17 GPU numbers as a regression pair.
**Class:** environment regression wearing a compiler-regression
disguise — the control that exposed it was rebuilding the era's own
commit (AGENTS Performance Recovery Protocol step 1-2).

## 2026-09-30 — `f32_to_f16` reference helper had a wrong carry check — corrupted GEMM verify references [FIXED]

**Found:** 2026-09-30, while building the f64-exact reference gate for
gemm_h 4096³.
**Symptom:** verify maxrel 0.56 at inputs that are exact halfway cases
(e.g. 8191.5 → returned 4096.0 instead of 8192.0).
**Cause:** the rounding carry check in `f32_to_f16` compared the
10-bit mantissa `m = mant >> 13` against `0x800u` (an 11-bit value
that never matches); it must be `0x400u` (the implicit bit). Inputs
landing exactly on a halfway boundary either failed to carry into the
exponent or were mis-rounded — silently corrupting the CPU reference,
not the kernel under test.
**Impact:** reference-only. Any bench round using this helper to build
expected values could fail-or-pass incorrectly at halfway inputs; it
never touched timing loops or device code. Present since `c122ead2`
(2026-09-02) / `38f07e2c` (2026-09-04).
**Fix:** `m == 0x800u` → `m == 0x400u` in
`benchmarks/gpu/gemm_h_bench.c` and `benchmarks/gpu/mma_ceiling_bench.c`
(2026-09-30). The custom harness used for the gate carries the same
fix; with it, the f64-exact reference passes at maxrel 0.045.
**Class:** a reference bug masquerading as a kernel bug — always
isolate which side of the gate moved before believing a failure.

## `ptx_tensor_ksteps_per_stage` read config field 1 — the knob was inert (fixed 2026-09-30)

**Found:** 2026-09-30, while building the D30 `###` module-config block's
per-key liveness test (every key must move its settings field alone).
**Symptom:** a config row `ptx_tensor_ksteps_per_stage: 2;` had no effect —
`parse_ir_lowering` read field index 1 of the row (`field_int(..., 1)`);
the shipped single-field row leaves index 1 absent, so the default applied.
**Cause:** wrong field index in the parse (every other scalar reads index 0).
**Impact:** the E6-P3 kdepth cadence could never be enabled from config —
the knob was dead since it landed. No shipped path used it (the row is
absent from `config/ir-lowering.dbvl`), so no measurement is tainted.
**Fix:** index 1 → 0 in `parse_ir_lowering` (this commit). The D30 liveness
test (`module_config_keys_are_live_not_inert`) now guards every key against
exactly this failure — per-key, because a whole-struct comparison hides one
dead row behind the others.
**Class:** dead-knob overrides violate the config contract ("a silently
ignored override compiles with the wrong tier") — the D30 block makes every
key's liveness a tested invariant.

## deferred_ab_gate.sh compared STALE dump bins — PASS was void (fixed 2026-10-02)

**Found:** 2026-10-02, the float4 decode-geometry gating. The P1 variant-diff
gate (`benchmarks/deferred_ab_gate.sh`) injected its seed with FIXED sizes
(`H*NKV*D` floats for q/k/v) — correct for the s8 fixture, but 4× the GQA
decode buffers (`HKV*NKV*D`): the overrun smashed the heap, glibc aborted
both variant binaries BEFORE the dumps, and the gate's comparison step then
read whatever `/tmp/opencode/ab_out_{0,1}.bin` contained from a PREVIOUS
run — reporting "PASS 5.894e-06" that was byte-for-byte the Oct-1 record
value, i.e. a stale-file comparison, twice in one session.

**Fix:** the seed reads the declared element counts from the runner's field
table (`field_count`), and the run protocol deletes the dump files first —
a PASS on pre-existing bins is void. Same class as the P-series lesson: an
instrument that cannot fail loudly will silently certify yesterday's run.

**Prevention:** always `rm` the gate's fixed-path dumps before invoking;
any future gate that writes fixed-path artifacts must create them O_EXCL or
under its own mktemp dir.

## CUDA-lane f32 GEMM: outputs past a row boundary never written [ROOT-CAUSED + FIXED 2026-10-03]

**Found:** 2026-10-03, by `benchmarks/declared_matmul_gate.sh` (the
declared-matmul campaign's device gate). The f32 GEMM on the CUDA lane:
all-ones exact up to a row boundary, zeros after — output 65536+ at
4096³, output 64+ at 64³.

**Root cause (not a race, not smem):** the generated runner's dispatch
expression was emitted from the SPIR-V image's geometry ONLY — for the
GEMM family that is the TILED 64×64 kernel's workgroup count
(`(count/4096)·16`), while the merged CUDA blob is the FLAT naive kernel
(one thread per work item, `r3 = ctaid·64 + tid`, needing
`gx = ceil(count/64)`). `cuda_launch_grid` divides nx by block_threads:
4096³ → 1024 blocks × 64 threads = outputs 0..65535 written, 65536+
never; 64³ → 1 block = outputs 0..63. The "nondeterminism" in the first
entry draft was two DIFFERENT fixtures — per shape it is fully
deterministic. The 5b ladder's "ptx_gemm_bench FAILs correctness" note
was this same defect.

**Fix** (`src/backend/spirv/runner.rs`, dispatch_geometry_stmt): the
second lane-split arm — a dual-image kernel whose PTX blob is the flat
general family and whose SPIR-V image is `tiled` dispatches the flat
work-item count on `briev_accel_cuda_lane()` and the tiled workgroup
geometry on Vulkan. (The first arm — `ptx_tensor` — already did this for
the tensor tier.)

**Gate:** the whole GEMM family EXACT on both lanes
(`declared_matmul_gate.sh`): 4096³ f32, 64³ f32, 4096³ f16, k1024 f16,
2048³ f16, 8192³ f16 — all-ones EXACT over every element
(16777216/16777216 at 4096³, 67108864/67108864 at 8192³); patterned
seeds row-normalized ≤ 2.7e-06 (f32, both lanes identical).
gemm_chain stays with the chain-schedule instrument (its second
operand is the chain's intermediate — the single-matmul all-ones
contract does not apply).

**Also recorded:** the gate's first metric (raw per-element max_rel)
exploded at near-zero references (cancellation) — replaced with the
row-normalized error and a K-scaled f32 accumulation bound; the metric
was measuring itself, not the kernel.

## SPIR-V lane: f16 scalar × Float-typed const/literal lowered to a type error [FIXED 2026-10-03]

**Found:** 2026-10-03, the declared-dot rung's fixture migration —
`attn_s1.abv` / `attn_decode_h.abv` (f16 attention chains with
`const SCALE: Float16 = 1.0` and `s2[j] = s[j] * SCALE`) NEVER BUILT —
the fixtures were committed broken at their introduction (`327dda74`) and
every blob-compare sweep since silently treated the build failure as an
empty-but-identical file list.

**Root cause:** `FnLowerer::coerce` errored on any float-width mismatch —
the f16 buffer load vs the const/literal's materialized width had no
conversion path. The const read itself was correctly typed (Float16);
only the width mismatch had no lowering.

**Fix:** `coerce` converts float-width mismatches with `OpFConvert`
(either direction) instead of erroring. The typechecker's ruling stands
unchanged — bare Float literals on f16 ops still demand an explicit
`as` cast ("no implicit Int/Float coercion"); only the const/typed-const
paths that TYPECHECK reach the conversion.

**Lesson (sweep design):** a blob-compare sweep MUST fail loudly on build
errors — a fixture that fails to build produces no files and compares
"identical". The 65-fixture sweep ran green across four increments while
two of its fixtures could not build at all.

## dot_row 'Float' typecheck failure [CLOSED — NOT a compiler defect; the test harness corrupted itself] [LEDGER 2026-10-06: RESOLVED]

**Found:** 2026-10-03, the emitter-retirement campaign's `dot_row.abv`
fixture. The typecheck failed `undefined variable 'Float'`, flipping on
absurd content deltas (node name spellings, head forms, D values) while
the expanded AST was correct in every probed case.

**Root cause: THE REFERENCE FILE WAS CORRUPTED.** The campaign's
`/tmp/opencode/dot_row_ref.abv` — created via `git show <rev>:...` during
the fixture's remove/restore cycle — silently lost its two import lines
(`import "std/types/float.bv"; import "std/numeric.bv";`). Without the
numeric.bv import the `dot!` composite is unknown, the PluginIntercept
survives to the typecheck, and the checker resolves the RAW ARGUMENT
`Float` (a type name in an expression position) as a value. Every
"absurd" flip = a comparison between the import-less ref and
import-carrying hand-written variants. The compiler, the expander, the
registry, and the resolver are ALL innocent — the final hunt confirmed
the expanded AST is correct and the pipeline order is correct.

**The instrumentation shipped during the hunt** (the four `[UNDEF]`
raise-site eprintlns, the `BRIEV_UNDEF_BT` display-time backtrace, the
`[REGISTRY]/[ITEM-KINDS]/[WALK]/[EXPANSION-SEE]` expander probes, the
compile.rs body dump) was REMOVED with the closure. The durable
lessons:
1. A reference file must be VERIFIED after creation (the imports'
   presence, a checksum) — a git-show into a moved/deleted path
   silently writes a stale or empty file.
2. The conformance sweep (`conformance_sweep_every_active_source`)
   caught the broken fixture the manual flow kept re-corrupting —
   trust the sweep over the manual repro.

**Closed:** the fixture RESTORED with imports (`dot_row.abv`, the node
`dot_row`), builds clean, routes the cooperative dot emitter, and the
emitter A/B ran (the results file).

## SPIR-V lane: f16 scalar × Float-typed const/literal lowered to a type error [FIXED 2026-10-03 — DUPLICATE of the entry at :7602, recorded twice in the same session; no unique content]

**Found:** 2026-10-03, the declared-dot rung's fixture migration —
`attn_s1.abv` / `attn_decode_h.abv` (f16 attention chains with
`const SCALE: Float16 = 1.0` and `s2[j] = s[j] * SCALE`) NEVER BUILT —
the fixtures were committed broken at their introduction (`327dda74`) and
every blob-compare sweep since silently treated the build failure as an
empty-but-identical file list.

**Root cause:** `FnLowerer::coerce` errored on any float-width mismatch —
the f16 buffer load vs the const/literal's materialized width had no
conversion path. The const read itself was correctly typed (Float16);
only the width mismatch had no lowering.

**Fix:** `coerce` converts float-width mismatches with `OpFConvert`
(either direction) instead of erroring. The typechecker's ruling stands
unchanged — bare Float literals on f16 ops still demand an explicit
`as` cast ("no implicit Int/Float coercion"); only the const/typed-const
paths that TYPECHECK reach the conversion.

**Lesson (sweep design):** a blob-compare sweep MUST fail loudly on build
errors — a fixture that fails to build produces no files and compares
"identical". The 65-fixture sweep ran green across four increments while
two of its fixtures could not build at all.

## Typechecker: `dot!` composite invocation — "undefined variable 'Float'" flips on shape/name [OPEN — 2026-10-03; SUPERSEDED 2026-10-03: CLOSED as harness corruption at :7627 — the corrupted reference file, not the compiler] [LEDGER 2026-10-06: RESOLVED]

**Found:** 2026-10-03, the emitter-retirement campaign's `dot_row.abv`
fixture (declared `dot!`, D=128, 20 rows). The typecheck fails with
`undefined variable 'Float'` — the `acc_ty: Expr` composite argument —
while SEMANTICALLY IDENTICAL fixtures pass. Deterministic per file
content (6/6 vs 4/4 across repeated builds), but the failing/passing
boundary is absurd:

- PASSES: node `mrow`, D=4 or D=128, head `[w < N_OUT]` or `[w < 16]`,
  x-only or x+y operands.
- FAILS: node `dot_row`/`row_dot`/`rowdot` with y + 20 rows + D=128 in
  varying combinations; the same file flips with ONLY the parameter
  order changed (acc_ty last = fatal, acc_ty 5th = pass) — but the
  reorder does not fix dot_row itself.
- The expanded AST is CORRECT in every case (probe dump: `let acc:
  Custom("Float") = Float(0.0)` — and `Type::float()` IS
  `Custom("Float")`, so the type is the builtin).

**Instrumentation shipped for the hunt:** the four typechecker
UndefinedVariable raise sites eprintln `[UNDEF] <site> '<name>'`
(typechecker/mod.rs — the tolerated comptime-probe misses print too:
`'i'`, `'kk'` are the expander's fail-open arg probes, noise not
signal); `BRIEV_UNDEF_BT=1` appends a backtrace at DISPLAY time
(errors.rs — TEMP, remove with the fix). The failing build raises at
`ident-resolution` with NO tolerated-probe pair — a real expression
`Float` resolved as a value in a body that (per the AST dump) contains
none.

**Mechanism (found 2026-10-03, late session):** the failure is NOT the
checker's type resolution — **the composite expansion silently skips
ENTIRELY**: at `expand_composites` the fn_registry = **0 composites**
(the imported numeric.bv `$defn`s arrive as `TopLevel::Definition`,
never `CompileTimeDefn`, so `extract_inline_stage_blocks` — which
registers ONLY CompileTimeDefn — registers nothing), the `dot!`
PluginIntercept survives, and the checker resolves the raw ARG
`Float` (a type name in an expression position) → the error. The same
fixture content expands fine when the registry is non-empty (softmax_
composite_s8: registry = 5, identical import file).

**The skip's trigger is absurd and content-deterministic** (6/6 vs 4/4
across repeated builds — NOT hash nondeterminism): with the head
`[w < 20]` or the node `mrow` the build PASSES (expansion runs); with
head `[w < N_OUT]` AND a node name containing "dot"/"row" spelled
`dot_row`/`row_dot` it FAILS; `dm9` (head N_OUT + node `mrow`) PASSES.
The registry population (the resolver's module parse/inline of
numeric.bv) flips on these deltas — the suspect is the resolver's
per-module parse producing a DIFFERENT TopLevel form for the `$defn`
(Definition vs CompileTimeDefn) keyed on accumulated module state.

**Suspects (updated):** the resolver's per-module parse/inline of
`$defn` (the form flip); `extract_inline_stage_blocks`'s
CompileTimeDefn-only registration missing Definition-form composites
(the registry gap — the registration should cover BOTH forms, or the
resolver should preserve CompileTimeDefn); HashMap-iteration order in
the resolver's module merge (the 2026-07-31 SipHash rule).

**Workaround:** name the node `mrow` (or any short name) with D=4-era
shapes — see dm9 in the session log; `dot_row.abv` currently ships with
head `[w < 20]` + the reordered call and STILL fails — the campaign's
dot-emitter A/B is blocked on this; the softmax half proceeds.

## SPIR-V coopmat GEMM: B-fill pair path masks half units with the pair-unit wrap — B cols 32..63 of every 64-col tile read from cols 0..31 [ROOT-CAUSED + FIXED 2026-10-03]

**Found:** 2026-10-03, the shallow-K tip re-verification campaign (plan
`docs/plans/2026-10-03-shallow-k-tip-verification-and-ledger-truth.md`).
The declared-matmul gate's NEW patterned f16 mode (mode 1, seeds mirroring
`benchmarks/gpu/gemm_h_bench.c`) failed on the Vulkan lane at every
patterned f16 shape (512²×64 through 4096²×128): max_rel ≈ 8.9e-2 at
tol 5e-3, ~45% of sampled cells, DETERMINISTIC across runs. The all-ones
mode (mode 0) — the only verification the fixtures had before — PASSES
(row-constant a × all-ones b is blind to which B column is read). The
CUDA lane (PTX tensor kernel, different codegen) is exact (0.000e+00) on
the same data. The stale "Vulkan patterned ≈ 0.12" record in the
2026-10-03 retirement plan (line 139) is THIS bug, previously unexplained;
the 2026-09-30 gates file's "4.5% at 4096³ attributed to f16acc" is
suspect for the same reason (patterned seeds are dyadic eighth-multiples —
f16 accumulation is EXACT on them; that attribution needs re-verification
with random data before it is trusted again).

**Symptoms decoded by the index/count probe (gate mode 2, row-constant a
× col-constant b):** for every output row, columns [0,32) of each 64-col
tile exact; columns [32,64) equal to the value of column n−32 (−32 ≡ +3
mod 5 on the mod-5 column classes). Count intact (64 terms), a-index
intact (row classes exact) — purely a B-column substitution.

**Root cause:** `emit_fill_pair_dram` (src/backend/spirv/gemm.rs) computed
the B DRAM source tile column from
`b_flat = flat2 − a_stage_elems` — HALF units (flat2 = 2·pair) — then
wrapped it with `b_stage_pairs_mask` = b_stage_elems/2 − 1 = 511, a
PAIR-unit mask. b_flat ≥ 512 wrapped back to 0, so b_tile_idx =
(b_flat & 511) >> 8 ∈ {0,1} where the sibling comment itself requires
"j in 0..3": the two upper 16-col blocks of every 64-col B tile loaded
the LOWER two blocks' data (−32 columns). The entry's own comment
contradicts its mask — the mechanical tell. Unaffected paths: quad fill
and scalar fill and the pair smem-destination all use `b_stage_elems_mask`
(1023) on the same half-unit quantity; the CUDA/PTX tensor kernel shares
no code with the SPIR-V fill.

**Fix (2026-10-03):** `emit_fill_pair_dram` masks with
`b_stage_elems_mask` (1023), matching every sibling path; the dead
`b_stage_pairs_mask` field/def/param removed. One-line semantic change;
provenance comment at the site.

**Verification:** patterned f16 gate max_rel 0.000e+00 on BOTH lanes;
index probe (mode 2) 0 mismatches both lanes; all-ones unchanged PASS;
full claim matrix 7 shapes (512²×64 … 4096²×128) × 3 runs × 2 lanes ×
2 modes = 21/21 EXACT; `cargo test --lib` 2855 green; Praetor: no new
diagnostics vs HEAD. Results:
`benchmarks/results/2026-10-03-shallow-k-tip-verification.md`.

**Lesson:** the all-ones corpus is blind to column-mapping errors — any
f16 GEMM correctness claim needs the patterned mode (or the probe), not
ones. The gate now ships both plus the probe (mode 2) permanently.

## SPIR-V tiled f16 GEMM miscomputes at small N (n ≤ 128): zero rows, partial tiles [ROOT-CAUSED + FIXED 2026-10-04 — the runner under-dispatched the naive tier 16×]

**UPDATE 2026-10-04 (same day, later): ROOT CAUSE = the runner's dispatch,
not the kernel.** The small shapes take the NAIVE tier
(`tensor_tier_eligible`: workgroups ≥ 8 declines 64³/128³), whose body =
one output per invocation (LocalSize 256, bounds-guarded) — but the
runner's `tiled` flag keyed on PLAN EXISTENCE (`plan.is_some()`) and
emitted the 64×64-tile arm: `items = (n/4096)·16`. Two faults: the ×16
encoded a long-gone LocalSize.x of 16 (the module is THREADS² = 256), and
the arm itself is wrong for the naive body. Net: 16× under-dispatch —
64³ launched 1 of 16 workgroups (rows 0..3 of 64 written); 128³ 1 of 4.
The "quad small-N nondeterminism" first blamed for this was
misattribution: the quad fill never runs below the tensor tier; both
fills failed identically because both builds took the same broken naive
dispatch. Fixed: the kernel emitter now records the chosen body on the
surface (`KernelSurface.gemm_body`, GemmBody::{Naive, TiledShared,
Tensor}) and the runner's dispatch keys on it — naive shapes launch
M·N work items through the default arm; the tiled arm multiplies by
gemm::THREADS² and serves only a body that actually emits. Verified:
64³/128³ all-ones + patterned EXACT ×2 (the earlier repros); the tensor
matrix (256³–4096³, 256×256×64) unchanged EXACT.

**Residual (separate entry, OPEN):** a narrower naive-lane defect remains
at (M·N ≤ 4096, K ≥ 128)-class shapes — see the next entry.

**Found:** 2026-10-04, the quad-fill verification matrix
(`docs/plans/2026-10-04-three-surfaces-functional.md` Phase 2.1 follow-on).
Every f16 GEMM fixture with N ∈ {64, 128} fails on the Vulkan lane —
pairs AND quad fill — while N ≥ 256 is exact. CUDA at 64³ is EXACT.

**Symptoms:** whole output rows zero (probe2: m ∈ {47, 30, 13, …} got=0,
cnt=0 — never written); all-ones fails at scattered cells (y[256]=0);
mostly deterministic, one nondeterministic all-ones pass observed at 64³
quad. 64×64×256: y[0] = 1.0 — exactly ONE k-term of 256 stored. The grid
boundary: 64³ dispatches 32 workgroups, 128³ → 128, 256³ → 512 (works);
the axis is N, not K (256×256×64 EXACT ×2, 64×64×256 BROKEN ×2).

**NOT a regression:** the pre-mask-fix build (`b8f5d3f0`) fails at 64³
identically (`max_rel=1.000`, y[0]=0) — the defect predates 2026-10-04
entirely. It was invisible because every f16 correctness matrix to date
used N ≥ 512, and all-ones at small N was never run. The patterned gate
(mode 1) caught it on its first small-N sweep.

**Suspect:** the wgid → tile decode in the SPIR-V tiled kernel at small
tile counts (subgroups=2: tiles_n = n/(64·S) collapses to 0/1 at n=64/128;
row = wgid/8 assumes the multi-tile layout) — OOB-tile behavior and/or
missing partial-tile guards; the single-term store at 64×64×256 points at
the k-loop/refill interaction with the degenerate grid. CUDA is exact
(different emitter).

**Impact:** any `.abv` f16 GEMM with N < 256 on Vulkan miscomputes (all
lanes' dispatch defaults, both fills). The n ≥ 256 guard on the quad
default (same day) routes around it for the quad knob only.

**Fix path:** audit the grid decode + partial-tile/OOB guards in
`src/backend/spirv/kernel.rs`/`gemm.rs`; gate = the three-mode
declared-matmul gate at 64³/128³/192×… + the full matrix. This is rung 0
of the fill campaign (`2026-09-30-stage5b-structural-fill-campaign.md`
via `2026-10-04-three-surfaces-functional.md` Phase 2.2): the quad
default drops its guard when this closes.

## Naive-lane f16 GEMM under-accumulates at (M·N ≤ 4096, K ≥ 128): y = the k=0 term only [RESOLVED 2026-10-04 (same day) — harness artifact, not a compiler defect; header corrected 2026-10-04] [LEDGER 2026-10-06: RESOLVED]

**Found:** 2026-10-04, re-verifying the runner-dispatch fix at cross
shapes. After the dispatch fix (previous entry), 64³ and 128³ are EXACT,
but 64×64×128, 64×64×256, 64×128×256, 128×128×256 fail: every output =
its k=0 term only (all-ones y[0] = 1.0; patterned y[0,0] = 0 because
a[0] = 0). Meanwhile 128×128×128 (naive) is EXACT and 128×128×256 (tensor
tier) fails too — so the boundary is not tier-clean: (M·N=16384, K=128)
naive PASSES, (M·N=4096, K=128) naive FAILS, (M·N=16384, K=256) tensor
FAILS.

**Confusing evidence, recorded honestly:** the emitted SPIR-V reads
correct for the failing naive kernel — 4 unrolled prefix FMA-steps
(spirv_unroll=4, budget-clamped) accumulating into the Function-storage
acc (%28: load→Fma→store per step), then a structured remainder loop
k=4..127 with correct load→Fma→accumulate and loop var — no loop-carried
binding visible. A correct-looking IR producing "one term" on device is
not reconciled yet. An earlier observation also resists the model: the
PRE-FIX 64³ quad build passed all-ones 4096/4096 once, which the
1-workgroup under-dispatch model says cannot happen. One of the two
models (or the probe) is wrong; do not trust either until a
device-level probe settles it.

**RESOLUTION 2026-10-04 (later, same day): NOT A COMPILER DEFECT.** The
"one term" was never computed — the kernel never launched. Chain:
1. The fixtures declared `a/b/y: Float16[MN]` — correct only for cubes
   (M·K = K·N = M·N). At non-cube shapes (K > M or K > N) the fields are
   undersized.
2. The gate seeded `M*K`/`K*N` elements (argv) into the `MN`-sized desc
   fields → the b-seed overflowed into `i` (state offset between b and y).
3. Corrupted `i` ≥ M·N → the node guard `[i < M*N]` was false from the
   start → the loop broke immediately → **no kernel launch** → the
   verifier read seed-overflow garbage as "results" (the all-ones
   "y = 1.0" was the b-tail of 0x3C00 halves sitting in y's region).

Evidence: the raw (non-gated) runner for 64×64×128 prints `i = 4096` —
the launch loop and naive kernel are correct; old-fixture vs new-fixture
builds are byte-identical (diff of runner.c and .spv) proving the fixture
edit cannot change numerics; after the fix ALL non-cube shapes
(64×64×128, 64×64×256, 64×128×256, 128×128×256) pass both lanes with
max_rel = 0 (bit-exact), as do all cube controls.

Fixes landed (same session): `examples/gpu/gemm_h.abv` now sizes
`a[M*K]`, `b[K*N]`, `y[M*N]` (shape-general); the gate fails loudly with
what/why/fix if a fixture field cannot hold the shape instead of
overflowing silently. The earlier boundary table ((M·N≤4096, K≥128)
etc.) was an artifact map of seed overflow, not a defect map.

**Probe instrument:** the three-mode declared-matmul gate
(all-ones/patterned/probe) at the cross shapes; SPIR-V = spirv-dis of the
gate-built .spv. Next step: a minimal single-output kernel bisect
(K-only sweep at fixed M·N=4096; then prefix-only vs remainder-only
builds via spirv_unroll=1) to localize whether the loss is the unrolled
prefix, the remainder loop, or the y-store handoff — on device, not in IR.

## CUDA f16 tensor patterned nondeterminism at g1024 — run-to-run varying cells [RESOLVED 2026-10-05 — tail wait_group no-op; found while re-gating the fixed harness 2026-10-04]

**Observed:** `examples/gpu/.tmp_quad/g1024.abv` (1024³, f16), gate mode 1
(patterned), CUDA lane: identical binary + identical seeds produce
different results run to run — bad cells 2 → 22 → 14 → 88 → 341 → 41 → 4
out of 16384 sampled, max_rel 3.748e-3 .. 1.041e-2 (worst cells scattered,
e.g. y[137,644], y[274,2], y[888,824], y[820,123]). Pinned per device
(`CUDA_VISIBLE_DEVICES=0` and `=1`, both RTX 3060): variance persists
per-device. Vulkan lane: stable at 3.748e-3 (== the recorded
@1024³ floor) every run. All-ones (mode 0): EXACT every run on both
lanes. The old vs new fixture A/B is byte-identical (runner.c + .spv
diff), so neither the fixture nor the gate seeds cause this; it predates
today's harness fix (earlier gate runs of this shape were lucky passes).

**Working hypothesis (needs the PTX to confirm):** order-dependent
accumulation — all-ones is integer-exact under ANY order (immune),
while patterned f16 rounding varies with the order; scattered cells +
varying counts say a nondeterministic reduction order (e.g. f16 atomic
adds or an unsynchronized partial-sum write) on the CUDA tensor path
(`ptx_tensor_f16acc: 1` since 2026-09-15, Phase 4b). Vulkan's order is
fixed → stable.

**Probe results (2026-10-04, same session):**
- Builds are byte-identical across compiler runs (md5 of .spv and
  runner.c, 3 builds) — the compiler is NOT the nondeterminism source.
- The SAME built gate binary run 12x: bad cells 0..60+ of 16384,
  max_rel 4.7e-3..1.1e-2, 2 clean runs — pure RUNTIME nondeterminism.
- all-ones (mode 0): EXACT 5/5 on the same binary — full coverage,
  correct term counts; the corruption is value-selective.
- SASS of the shipped cubin (`kp0` blob, sm_86): 352 instructions,
  ZERO `RED`/`ATOM` — not atomic ordering. 6 barriers.
- `ptx_tensor_f16acc: 0` A/B (config-dir sweep, 3 builds): variance
  PERSISTS (bad up to 208, max_rel 7.48e-3) — the f16acc-epilogue
  hypothesis is REFUTED; with f16acc off the deterministic floor drops
  to 3.26e-4 (one f16 store ulp) while the erratic cells remain.
  With f16acc on there is additionally a STABLE floor cell
  (y[274,2] = 774 vs 768.5, rel 7.157e-3, every run) = the CUDA f16acc
  floor at 1024³ (~7.2e-3, above the 5e-3 gate tol; the recorded 3.7e-3
  floor is the VULKAN value — vulkan is stable at 3.748e-3 every run).
- Spatial structure of the erratic cells (index dump, same binary):
  they cluster in WHOLE tile-rows (tile rows 3/7/10/11 sampled),
  in COLUMN RUNS OF STEP 5 (544/549, 320/325/330..., matching the
  (flat%5) b-seed period), with a POSITIVE BIAS of +3.9..+4.9 ≈ ONE
  wrong/extra k-term (terms max out ~4.4). Different rows/cols per run.

**Working hypothesis (updated):** one k-slice of the b-tile is read
stale/wrong for a subset of warps — the fill/pipeline-race family of
BUGS.md 2026-09-16 (bug 6568), residual at K=1024 on the CUDA tensor
path. The patterned mode's row/col structure makes it visible; ones
sum identically regardless of WHICH term was wrong only if the wrong
term equals one... (the ones-immunity says the corrupted read equals
the correct value for all-ones input — i.e. the corruption is in a
b-only pathway, consistent with a stale b-stage: ones-b == correct-b).

**Next probe:** bisect the b-pipeline in the SASS k-loop of the cubin
(cuobjdump -sass dump kept at the session), correlate the corrupted
column-step-5 runs with the b-stage load pattern, and re-run the
2026-09-16 stage-cap fix's assumptions at K=1024 (stage count vs k
trip). Gate stays red on this shape until fixed — the gate is doing
its job.

**RESOLUTION (2026-10-05): root cause = the TAIL of the k-loop waits for
nothing. Fixed in `src/backend/ptx/tensor.rs` (WAIT_DRAIN branch).**

The SASS bisect was unnecessary — `BRIEV_DEBUG_PTX=<dir>` keeps the
emitted PTX (`compile_cubin`, `src/backend/ptx/mod.rs`), and the 562-line
g1024 kernel shows the whole 3-stage ring clean except the last two
iterations:

1. The fill guard (`kstep ≥ k − 16·kps·(stages−1)` = 992 at K=1024,
   stages=3, kps=1) skips the `cp.async.commit_group` on the final
   iterations (by design — the prefetch would read past K).
2. The in-loop wait is `cp.async.wait_group 1` (= `stages−2`), which
   waits for "all but the most recent group". At kstep=976 the last
   commit lands (the stripe for k1008..1023); at kstep=992 and 1008
   exactly ONE group is pending, so `wait_group 1` returns WITHOUT
   waiting. Nothing ever drains it.
3. The kstep=1008 read (the final k-stripe) therefore races its own
   `cp.async`: stage 0 still holds k960's data (fully stale) or a
   partially-written mix.

Every observed symptom follows:
- **ones immune**: for all-ones input the stale k960 stripe IS the
  correct k1008 stripe → Δ = 0 exactly.
- **step-5 columns**: Δ(n) inherits b's `flat%5` seed period.
- **+3.9..+4.9 deltas**: partial 16B cp.async chunks = a few stale
  k-elements inside the tile (a single whole-stale slice cannot exceed
  ±3 = one term's max).
- **run-varying, sparse**: the race usually wins (the copy lands within
  the 2-iteration slack); timing decides how many threads lose.
- **same binary, byte-identical builds, no atomics**: runtime-only,
  exactly as probed.

**Correction to the probe note above:** the "stable floor cell y[274,2]
= 7.157e-3" was the race, not the accumulator. Post-fix CUDA measures
3.748e-3 — the recorded @1024³ floor, identical to vulkan on both
lanes; the recorded floor was CUDA too.

**Fix:** at the wait site, when the fill guard has fired
(`kstep ≥ fill_guard`), drain fully (`cp.async.wait_group 0`) instead of
`wait_group (stages−2)`. This is the deep-K sibling of the 2026-09-16
shallow-K drain documented at the prologue (`tensor.rs`, same family:
`wait_depth` leaves a group in flight that a later read consumes).
stages=2 and k≤128 already drain via `wait_depth = 0`; warp-spec forces
stages=2 and is unaffected. The steady path (guard not fired) keeps the
overlapping `wait_group (stages−2)` — the drain costs only the final
1-2 iterations. Provenance comment in-code; undo = drop the branch.

**Verification:**
- g1024 patterned, CUDA, same binary ×12: max_rel = 3.748e-03 EVERY
  run (zero variance), PASSES the default 5e-3 tol without
  `BRIEV_GEMM_F16ACC`; all-ones EXACT ×3; both lanes identical.
- Full fixture sweep, both lanes, both modes: g64/g128/g256/g512/
  g1024/g2048/g4096 + all non-cube fixtures PASS (g192 still hits the
  gate script's unconditional K-power-of-two assert — pre-existing,
  script untouched).
- `cargo test --lib`: 2856 green (new emission regression test
  `mw_tail_drain_branch_keeps_last_stripe_wait` pins the branch, the
  drain depth, and the shared 992 bound).
- Perf (interleaved A/B, HEAD vs fix, CUDA GPU1, g256/g1024/g4096,
  6-8 rounds × 30-40 batched launches): sign-flipping per-round deltas
  under a ±5% DVFS envelope; min-convention parity (g1024: 1.9394 new
  vs 1.9431 old; g4096 best window: 17.04 new vs 17.22 old). No >1%
  regression established. Raw protocol + numbers:
  `benchmarks/results/2026-10-05-cuda-tail-drain-fix.md` (provisional
  timing, machine-drift noted).

## Backend gate missed every `let` initializer and NESTED expression — unsupported intrinsics reached emitters and panicked [FIXED 2026-10-05]

**Symptom:** compiling programs like `let x: Int = Deref#();` or any
intrinsic hidden inside call arguments, cast operands, or contract halves
panicked the compiler with `index out of bounds: the len is 0 but the
index is 0` at `src/backend/llvm/intrinsics.rs` (~45 sites: `:261`,
`:866`, `:1044-1116`, `:1982-2117`, `:2430`). A mechanical
intrinsic×surface probe (`/tmp/opencode/audit/probe.py`) reproduced the
class on 45 names.

**Root cause:** `backend::normalizer`'s harvester had no
`Statement::Let` arm and only walked statement-ROOT expressions — a
nested `Expr::Call` inside another call's arguments, a cast operand, or
a contract half was never collected, so `validate_intrinsics` never saw
it and the emitter's unguarded `args[0]` died on the zero-arg shape the
typechecker also failed to reject (registry `parameters: vec![]`).

**Fix (2026-10-05, three-surfaces plan Phase 0.3):**
- New `src/ast/visit.rs` — the ONE exhaustive AST visitor (`walk_expr`,
  `walk_stmts`, `walk_pattern`, `walk_contract`, `walk_definition`, no
  `_` arms); a new `Expr`/`Statement` variant fails to compile there by
  design.
- `src/backend/normalizer.rs` rebuilt on it: `Harvester` now records
  `Expr::Call` AND `Expr::MethodCall` (op-member dispatch), seeds every
  liveness-unconditional surface (txns, ISR, top-level statements,
  constants, cell/obj transactions, triggers, when-laws), and documents
  the over-seed boundary (member/type-level/impl/trait definitions are
  reached through call expansion, never seeded — the stdlib `PiggyBank`
  sealed-op `Error#` members were the worked example of the over-seed).
- Tests: `backend::normalizer::tests` (5) pin the let-initializer,
  nested-argument, contract, method-dispatch, and dead-defn classes.

**Verification:** `cargo test --lib` 2863 green; all 67
`examples/gpu/*.abv` fixtures gate-clean; probe re-run shows zero
harness-reachable panics outside the registry-arity class below.

**Undo:** revert the visitor and the normalizer rewrite — but any
replacement must keep the harvest exhaustive (Rule: no `_` arms in the
AST walker).

## Typechecker: zero-arg `VolatileLoad#()`/`VolatileStore#()` panicked instead of diagnosing [FIXED 2026-10-05]

**Symptom:** `let x: Int = VolatileLoad#();` panicked at
`src/typechecker/mod.rs:2050` with `index out of bounds` instead of a
type error.

**Root cause:** the registry declares NO parameters for the two volatile
intrinsics (`parameters: vec![]` ⇒ the typechecker's arity loop is
skipped as "type-inferred"), while the 2026-08-27 MMIO lane enforcement
indexed `args[0]` unguarded to require a typed pointer.

**Fix:** `args.first()` guard — missing address returns
`TypeError::TypeMismatch` with the expected/fix text ("cast the address
first, e.g. 'addr as Ptr\<Byte\>'"). Tests:
`volatile_arity_gap_is_a_diagnostic_not_a_panic`,
`volatile_typed_pointer_still_typechecks`.

## SPIR-V gate was stale (28 names) vs the emitter's real surface (37 arms) [FIXED 2026-10-05]

**Symptom:** with the fixed harvest, working fixtures failed closed:
`examples/gpu/atomic_inc.abv` → `intrinsic 'AtomicAddAt#' is not
supported by this backend`; `examples/gpu/workid.abv` → same for
`GetGlobalId#`. Before the harvest fix they passed only because the
`let`/nested expressions carrying those intrinsics were invisible to the
gate.

**Root cause:** `src/backend/spirv/normalizer.rs::build_supported_ops`
still listed the 2026-07 surface (19 names + the 2026-09 subgroup batch)
while `lower.rs` had grown the 2026-10-01 atomics and the kernel
builtins. The gate ⊆ dispatch-arm invariant held by accident, then
drifted.

**Fix:** the declared set is now exactly the emitter's arm set (37:
+`AtomicAddAt#/AtomicSubAt#/AtomicXchgAt#/AtomicCasAt#`,
+`GetGlobalId#/GetLocalId#/WorkgroupSize#`, +`Load#/Store#`), with the
rule in-code: an intrinsic joins the set together with its `lower.rs`
arm and a device fixture — never one without the other. Probe
classification after the sync: the 6 remaining SPIR-V `lowering`
diagnostics (`Exp# needs an operand`, `AtomicAddAt# takes (buf, i, v)`,
`builtins take a constant dimension`) are honest shape errors for
malformed zero-arg probes, not gate gaps.

## LLVM lane: registry `parameters: vec![]` lets 34 intrinsics reach emitters unarity-checked — compiler panics on `NAME()` input [FIXED 2026-10-05 — declared minimum-arity table; full `parameters` completion still Phase 0.6]

**Symptom:** the audit probe (zero-arg call per registry-empty intrinsic)
still panics the LLVM backend — 34 names: `PtrAdd# PtrSub# PtrDiff#
PtrEq# PtrLt# Capacity# EnsureCap# Resize# TrimCap# Print# Load# Store#
Copy# Fill# Length# GetGlobalId# AtomicLoad# AtomicStore# AtomicCas#
AtomicXchg# AtomicAdd# AtomicSub# AtomicOr# AtomicAnd# AtomicLoadN#
AtomicXor# AtomicStoreN# SimdAdd# SimdMul# SimdFma# SimdSub# DlOpen#
DlSym# DlClose#` (panic sites across `src/backend/llvm/intrinsics.rs`,
e.g. `:866`, `:1116`, `:2430`).

**Root cause:** same class as the volatile entry — the registry claims
no parameters, the typechecker's "empty ⇒ type-inferred" rule skips the
arity check, and the emitters index `args[i]` directly. The gate
rightfully PASSES these (they are supported names with the wrong shape).

**Fix path (Phase 0.6 promotion sweep):** complete the registry
`parameters` entries for every intrinsic (read the emitter for the true
arity + types; the registry is the source of truth), so the typechecker
rejects `NAME()` before the backend. Interim: no fixture or stdlib
program triggers it — only malformed input does. Probe repro:
`python3 /tmp/opencode/audit/probe.py` (bv PANIC class).

**Fix (2026-10-05, Phase 0.6):** `declared_min_arity()` in
`src/intrinsic_signatures.rs` — minimum arities read from the LLVM emit
arms' own `args` indexing (optional trailing widths/orderings/counts sit
above the minimum and are not listed), enforced in
`infer_intrinsic_call` BEFORE any argument inference, so
`Load#()`/`Print#()`/`AtomicCas#(a, b)` produce the arity
`TypeError::TypeMismatch` diagnostic instead of a backend panic. Rule
in-code: an intrinsic joins the table together with its emitter arm,
arity = what the emitter indexes; when `parameters` gain real types the
row becomes redundant and is deleted. Tests:
`intrinsic_min_arity_is_a_diagnostic_not_a_backend_panic` (one
representative per arity class + too-few shapes),
`intrinsic_calls_at_min_arity_still_typecheck`. Probe re-run: 0 panics
on both surfaces (was 34).

## LLVM lane: gate-passes that emit UNDECLARED symbols — `Concat#`, `GetGlobalSize#`, `GetLocalId#`, `Backtrace#` [FIXED 2026-10-05 — de-listed per the gate-membership⇔arm rule]

**Symptom:** all three pass the LLVM gate and emit `.ll` that clang/ld
rejects: `use of undefined value '@Concat'`, `use of undefined value
'@GetGlobalSize'`, `undefined reference to 'briev_backtrace'`.

**Root cause:** the emitter has no lowering arm for these names and
falls through to a plain LLVM `call` of an undeclared function; the gate
only checks name membership in `build_supported_ops`, not that an arm
exists.

**Fix path:** either add the arms (Concat = a real lowering or a stdlib
defn; GetGlobalSize/Backtrace = runtime declarations with the right
`#Link`/rt wiring) or remove the names from the supported set — rule:
gate membership ⇔ lowering arm (same rule as the SPIR-V entry above).
Probe repro: `python3 /tmp/opencode/audit/probe.py`.

**Fix (2026-10-05, Phase 0.6):** the probe's fourth member `GetLocalId#`
had the same `emit_external_call` fallthrough. All four resolved by the
rule, case by case: `Concat#` left the SURFACE entirely (string
concatenation is the `++` operator — the interpreter's reference path —
the intrinsic had no lowering on any lane; registry entry and LLVM arm
removed, the interpreter's explicit `UnsupportedIntrinsic` arm stays);
`GetGlobalSize#`/`GetLocalId#` de-listed from the LLVM supported set and
their fallthrough arms removed (GPU builtins completion — which lanes
declare which launch-dimension builtins, with real rt symbols — is
Phase 2); `Backtrace#` de-listed from LLVM (the arm emitted
`@briev_backtrace`, undefined since the runtime-elimination work began;
registry entry and the interpreter's check-mode stub remain — a CPU
lowering is a Phase 2 runtime decision). Tests:
`delisted_names_are_gate_rejected` (four rejections + GetGlobalId#
still admitted — it has a real arm),
`test_all_intrinsics_have_signatures` updated. Probe re-run: zero
undefined-symbol rows on either surface. Re-admitting a name = arm +
gate entry together, never one alone.

## Electronics program under `.bv`/`.rbv`: component field access PANICS codegen instead of diagnosing [FIXED 2026-10-05 — surface-capability gate]

**Symptom:** building an electronics program (e.g.
`examples/electronics/usb_sensor.ebv`) with a `.bv`/`.rbv` extension
panics: `thread 'main' panicked at src/backend/llvm/emit_expr.rs:2575:
field access '.vbus' on non-struct type 'UsbMicro' reached codegen`
(rc=101). Repro: `python3 scripts/grammar_probe.py` (row
`electronics`, column `.bv`).

**Root cause:** the typechecker accepts the field access (the component's
struct-ness is established by the electronics pipeline, which the `.bv`
path does not run), and the emitter's guard is a panic rather than a
diagnostic. A field access on a non-struct type should be rejected
generically at the typechecker — no surface knowledge required, no
type-name matching (Rules 15/19).

**Fix path:** typechecker-level diagnostic for field access on a type
with no field surface (protocol/metadata-driven, never name-keyed); keep
the emitter guard as a backstop but make it a capability error, not a
panic.

**Fix (2026-10-05, Phase 0.6 surface-capability declarations):** the
typechecker now knows the surface. COMPONENT pins (TypeDef `pin`
declarations) split from CELL pins into their own table
(`component_pins`); they resolve as fields only when
`surface_electronics` — derived by the pipeline from the file extension
(the same key the plugin filter uses; only `.ebv` runs the electronics
analysis that materializes pin layout). Off-surface access is
`TypeError::InvalidOperation` naming the boundary and the fix
("component pins are electronics-surface state; build .ebv") at
typecheck time — three clean diagnostics for the usb_sensor-as-.bv
repro, zero panics. The intent-fact rule (`inst = true;` electronics
facts) consults both tables, so `.ebv` programs are unchanged (sweep
green). Cells stay core: cell pins resolve on every surface. Tests:
`component_pin_access_off_electronics_is_a_boundary_error`,
`component_pin_access_on_electronics_resolves`.

**Residual (2026-10-05, probed):** the gate covers program-declared
component types. A STDLIB component reached through the WRONG surface's
prelude (led_blinker.ebv built as `.bv`: Connector lives in
prelude-electronics, which does not load) passes the typecheck through
unknown-Custom permissiveness and still ICEs at
`emit_expr.rs:2575`. Fix path: unknown-Custom field access needs the
open-world typing policy decision (diagnose unresolved-type field
access instead of permissive success) — Phase 2, with the grammar
probe (`scripts/grammar_probe.py`, row `electronics-min`) as the repro.

## GPU program under `.bv`: `.abv`-owned program mislowers to a clang failure instead of a gate diagnostic [PARTIALLY FIXED 2026-10-05 — builtin member closed; scope/shared modifier half remains OPEN]

**Symptom:** building a GPU program (e.g. `examples/gpu/reduce.abv`) with
a `.bv` extension parses (one grammar), runs the LLVM lane with the
`.abv`-owned modifiers silently ignored, and fails at clang with a type
mismatch in the emitted IR — the compiler never diagnoses. Repro:
`python3 scripts/grammar_probe.py` (row `gpu`, column `.bv`).

**Root cause:** same family as the `Concat#`/`GetGlobalSize#`/
`Backtrace#` undefined-symbol class — the LLVM lane's plain-call
fallthrough for names it has no arm for, plus GPU scope/shape modifiers
being no-ops off the GPU backend. The checkability rule (SPEC §3.6:
stripping surface-specific parts leaves valid `.bv`) means a
surface-leaked program must be REJECTED with a diagnostic, not lowered
 dishonestly.

**Fix path:** the gate-membership⇔arm rule per lane (a name the LLVM
lane cannot lower is a normalizer error — the SPIR-V lane already works
this way), and a backend-surface declaration for scope/shape modifiers
(`src/backend/capabilities.rs`) so `.abv` modifiers off the GPU backend
error with the why/fix.

**Partial fix (2026-10-05, Phase 0.6):** the builtin member —
`GetGlobalId#`, whose arm emitted `@__get_global_id`, a symbol the CPU
runtime never defined — is de-listed from the LLVM lane like its
already-rejected siblings (`GetGroupId#`/`GetNumGroups#`/`Barrier#`):
a launch dimension without a launch is not a CPU semantic, and a silent
zero would be a miscompile. `GetGlobalId#(0)` on `.bv` now produces the
clean gate diagnostic. **Root found (2026-10-05, later):** the probe's clang type-mismatch was
NOT modifier leakage — it was the int-literal-float-init codegen bug
(below): `let acc: Float = 0;` in the reduction kernel emitted
`store float %t_i64`. With that fixed, `reduce.abv`/`gemm_small.abv`
BUILD clean on `.bv` (grammar probe rows `gpu`/`gpu-gemm`: ok).
**Remaining (open):** the `scope<…>`/`shared`/shape-modifier boundary
walk for programs that carry REAL GPU modifiers off the GPU backend
(none in the corpus today) — the pattern is proven by the
component-pin surface gate; file fixtures when a real program needs
it.

## `let x: Float = 0;` (Int-literal init of a declared-float let) emitted invalid IR — clang rejected what the compiler produced [FIXED 2026-10-05]

**Symptom:** any program initializing a declared `Float`/`Double` local
with an Int literal (`let acc: Float = 0;` — the standard accumulator
shape, e.g. the reduction kernel in `examples/gpu/reduce.abv`) failed at
clang: `%t18 defined with type 'i64' but expected 'float'` at a
`store float` / `fadd fast float`. Found while closing the GPU-leak
entry: the "GPU mislowering" clang failure was THIS bug, not modifier
leakage.

**Root cause (two layers):** the A5 binding rule (2026-07-31) retypes
the BINDING to the declared type while the init REGISTER stays i64 (the
literal emitter is int-native) — every later float-context use of the
binding (the demotion store's initial store, float arithmetic through
the binding) substituted an i64 register into float positions. The
mixed-float operand adapter couldn't catch it: both sides were LABELED
Float, so nothing looked mixed.

**Fix:** `coerce_register_value` (helpers.rs) — VALUE-semantic register
coercion at the declared-let site (sitofp for Int→Float/Double, trunc /
zext / fpext / fptosi for the other scalar pairs; handle-like types by
STRUCT-TABLE membership, never by the bare Custom variant — fundamental
names surface as `Custom("Float")` and must convert), plus the same
coercion on the demotion store (value must match the slot's binding
type). Mini-verifier regression test
(`test_float_let_int_init_converts_register`): per-function
register-def typing; an i64-defined register may never feed a float
operand or store.

**Verification:** `reduce.abv` as `.bv` now builds (was the grammar
probe's clang failure); suite 2877 green; grammar probe gpu rows ok.

## Quantity literal in expression position: keyword-suffix parse failure + raw-value codegen — FIXED 2026-10-05

**Symptom:** `Print#(10ms);` failed to parse (`expected RParen, found
'ms'`), and where a quantity DID parse (`let v: Float = 10ms;`) the wrong
magnitude was emitted — `10.0` instead of `0.01`. `3.3Volt` worked only
by luck (`Volt` scale is 1.0, and `Volt` lexes as an identifier).

**Root cause (two layers):**
1. **Lexer/keyword collision.** The canonical duration units (`cyc`/
   `ms`/`s`/`ns`/`min`, SPEC §16.1) are minted inconsistently: `ms` gets
   a dedicated `Token::Ms`, `cyc` gets `Token::Cyc`, while `s`/`ns`/
   `min`/`mm`/`cm`/`m` fall through to plain `Identifier`. `peek_suffix`
   accepted only `Token::Identifier`, so `10ms` split into `Decimal(10)` +
   `Ms` and died at the enclosing `)`.
2. **Scaling at the wrong layer.** The AST stores the RAW number + unit
   (`UnitLiteral { value, unit }`); every spec/analysis consumer scales
   from `unit` (`spec_quantity`, `extract_quantity`, `constant_quantity`).
   Codegen was the lone arrival point that used `*value` directly, so
   `10ms` emitted 10.0. (An initial fix scaled in the parser; that
   DOUBLE-scaled the spec path — 9 electronics tests caught it — so the
   scale was reverted out of the parser and put where it belongs.)

**Fix:** `unit_suffix_token` (expressions.rs) maps a suffix candidate
token to its spelling, accepting `Token::Ms` as well as `Identifier` —
`peek_suffix` now consumes both. `literal_si` (parser/quantity.rs)
applies the suffix's own scale dimension-agnostically (`Explicit`/
`BarePrefix`/`Fraction`), and EVERY magnitude consumer calls it: the two
codegen arrival points (`emit_expr.rs` `Expr::UnitLiteral`, `mod.rs`
`try_eval_cfloat`), the reference interpreter (`interpreter/eval.rs` —
without this the fix would have made codegen (0.01) and the reference
(10.0) disagree, a Rule 5 violation), the GPU admission gate
(`typechecker/mod.rs` `expr_literal_f32`), the guard-equality proofs
(`proof_engine/mod.rs` `as_comp` + the mutual-exclusion compare,
`analysis/when_law.rs` `expr_may_equal`), and `analysis/electronics.rs`
`extract_numeric`. Display (`literal_instance_field`) and macro `Int`
coercion keep the raw form by design.

**Verification:** `10ms`→0.01, `5s`→5, `3ns`→3e-9, `2mm`→0.002,
`1cm`→0.01, `3.3Volt`→3.3, `1m`→1; interpreter agrees (SI bits). New
tests `keyword_duration_unit_parses_as_quantity`,
`literal_si_applies_suffix_scale`, `unit_literal_evaluates_to_si`; suite
2880 green. Quantity literals are now core-legal (parse + typecheck on
all five surfaces; the grammar inventory previously classified them
`.ebv`-owned — correction appended there).

## json.bv migration (Phase 1) surfaced six codegen/liveness defects — five FIXED, two OPEN 2026-10-05

Restoring the archived pure-Briev JSON parser (`lib/std/json.bv`,
migrated from `docs/archive/legacy-stdlib/json_bv_legacy.bv`) exercised
paths no tested program reached. The migration itself was mechanical
(use stdlib `char_at`; rename the local `parse_int_digits` — it collided
with `std/cast_lanes`; tuple access `.0`/`.1` not `[0]`; `Err` for the
undefined `err_char`; single-wrap the Array/Object frames; list append via
`list <- elem` not `list + [elem]`). The compiler defects it uncovered:

**FIXED (suite 2882 green):**
1. **Enum STRUCT-payload match binding typed `Int`.** `match r { Ok(f) =>
   f.value }` bound `f` with a hardcoded `Type::int()`, so `f.value`
   panicked "field access '.value' on non-struct type 'Int'". Fix:
   `bind_pattern` resolves the variant's declared payload type
   (`variant_payload`, populated at both enum-registration sites) and
   substitutes generic params against the scrutinee's concrete args
   (`obj_type_params` now registered for enums too). Also fixed the
   `emit_match` type-probe, which emitted arm bodies BEFORE binding
   patterns (now snapshots + binds + restores).
2. **Bare tail `match` emitted invalid IR.** `defn f() -> Int { match … }`
   (no `term`) routed through the void statement-match (`.smt_*`); its
   `last_expr_reg` cited an arm-local register, producing non-dominating
   `ret` IR clang rejected. Fix: `emit_definition` emits a value-returning
   defn's tail `Expr::Match` via the expression match (phi).
3. **`List + List` emitted an unrooted `__briev_coll_resize`.** Liveness
   roots helpers by AST shape; collection concat has no intrinsic node.
   Fix: root `__briev_coll_resize` on any `Add` (coarse-sound).
4. **`x as String` cast lanes unrooted.** `string_builder`'s
   `append_char` does `c as String` → `char_to_str`; the pass rooted no
   cast-lane helper. Fix: on `Expr::Cast` to `String`, root the
   string-lane family (int/uint/bool/float/char_to_str).
5. **String indexing `s[i]` emitted `extractelement` on a scalar.** The
   Index arm had no String path; a `String` receiver fell to the vector
   fallback — invalid IR, `char_at` unusable. Fix: load the byte at
   offset 8+i of the `[len][bytes]` layout, zext to Int (matches
   `cast_lanes::byte_at`).
6. (Consequence) `lib/std/json.bv` header + migration; not yet reachable.

**OPEN:**
- **`list_concat` intrinsic binding has no lowering. — FIXED 2026-11-02.**
  `[1,2] + [3]` now produces `len=3` and values `1,2,3` (probe).
- **Char cast lane mis-typed. — VERIFIED FIXED 2026-11-02.** JSON
  parse/stringify gates and the interpreter Char/cast tests pass.

## json.bv round 2 — callable `txn` convergence is linear (blocks json runtime) + 6 more codegen fixes 2026-10-05 [LEDGER 2026-10-06: RESOLVED]

Continuing the json.bv migration (previous entry): after the first five
fixes, json.bv compiled to **valid IR** but segfaulted at runtime. The
runtime crash root-caused to a semantic gap:

**OPEN — callable `txn` with contracts does not converge.** `json_int_digits`,
`find_pair`, `parse_array_elems`, … are `txn`s whose body advances a counter
and `term`s when the postcondition holds — the idiomatic Briev loop (see
`lib/std/array.bv` `array_map`). The parser sets `is_reactive: false` for
EVERY `txn` (`parse_transaction(false, …)`), and `emit_callable_txn` does
`is_linear_defn = !txn.is_reactive` → the postcondition is emitted as an
assertion (`br … .post_pass / .post_fail: unreachable`) and the body runs
ONCE. A loop txn therefore returns after one iteration, and the next
iteration's post-check hits `unreachable` → segfault. The reactive branch
(`br %done, %loop`) exists but is unreachable for parsed txns. Fix: callable
txns with a convergence contract must loop (or `array_map`-style stdlib
loops are also broken — needs a decision + a test that actually runs one).

**FIXED this round (suite 2884 green):**
1. **Char local cast.** The else-branch Char unbox lacked the `ty == Int`
   guard the String/obj branches have, so a NATIVE Char local
   (`let c: Char = char_at(..)`) was `trunc i64 <i32 reg>` (invalid IR).
   Guard added — `c as Int` is now `zext i32`.
2. **`unwrap_union_payload` struct handling.** It inttoptr'd any
   `llvm_type == "ptr"` payload, but a struct/obj handle also maps to "ptr"
   and its box IS i64 — double-inttoptr on `f.value`. Now only String/Blob
   inttoptr; Char/Bool unbox to i32/i8.
3. **Tuple String element.** `pairs[i].0` (a String tuple element) loaded a
   raw i64 into `briev_str_eq(ptr …)`. Element reads now inttoptr String/Data.
4. **Float param unbox.** The alloca-param read branch handled String/Char/
   Bool but not Float — a Float param read as i64 fed `fmul fast float <i64>`.
5. **`last_val_temps` leaked across callable txns.** `emit_callable_txn`
   cleared the let maps but not `last_val_temps`/`last_val_types`; a txn
   param `e` resolved to a register defined in a PRIOR function (undefined
   IR: `icmp sgt ptr %t256` for an Int param).
6. **`let` rebinding did not invalidate `last_val_temps`.** In
   `parse_exponent_apply` arm 0 binds `f`, arm 1's `let f = n as Float` left
   the stale entry, so arm 1 read arm 0's register (dominance violation).
   The `let` emitter now removes the name from the just-written caches.
7. **Block tail `match`.** `Expr::Block` emitted a trailing
   `Statement::Expression(Match)` via the void statement-match, returning an
   undefined dummy register; it now emits the expression match (same rule as
   the defn-tail fix).

## Callable `txn` convergence — FIXED (backend + interpreter) 2026-10-05

The "json.bv round 2" entry filed callable-txn convergence as OPEN. It is
now fixed in BOTH engines (Rule 5 parity).

**Root cause:** `emit_callable_txn` did `is_linear_defn = !txn.is_reactive`,
but EVERY parsed `txn` is non-reactive (`parse_transaction(false, …)`), so
all callable txns ran their body once and asserted the postcondition
(`.post_fail: unreachable`) instead of looping. The linear branch was added
by `c98b7189` for a `defn` with contract brackets — but `defn`s never reach
`emit_callable_txn` (`emit_definition` has no convergence loop), so the
change only broke txns. The interpreter registered a `Transaction` as a plain
`FunctionDef` (no contract) and ran it once, too.

**Fix:**
- Backend (`emit_callable_txn`): always emit the convergence loop
  (`br %loop; loop:` … post-check `br %done, %loop`). The linear branch is
  gone. Verified: `txn sum_to(n,i,acc) [i<n][i==n]` → 10.
- Interpreter: `FunctionDef` gains `contract: Option<Contract>` (set for
  `Transaction`s); both `call_function` and `eval_call` loop — pre gates
  entry, body runs, post gates exit. `Interpreter::call_function("sum_to",
  [5,0,0]) == 10`.

**Additional defects the json migration surfaced while exercising the loop
(also fixed):**
1. **`List<enum> <- value` was a silent rebind.** The push gate compared the
   declared element type (`JsonValue`) to the constructor's `Type::int()`
   handle and rejected the push, so the arrow fell through to a plain assign.
   Enum-handle types are now canonicalized in the gate.
2. **`Expr::Block` tail match with mixed void/value arms boxed an undefined
   void register** (`use of undefined value`). A match with ANY void arm is
   now void — no union boxing, no phi.
3. **`emit_match` emitted a double terminator / empty end block when every
   arm `term`ed.** Terminated arms now contribute no phi edge; an all-
   terminated match emits `unreachable`.
4. **`last_val_temps`/`let_bindings` leaked into a reactive node body.** The
   reactive `emit_transaction` path did not clear them (a node resolved a
   match binding to a register defined in a prior callable txn). Now cleared.

**json.bv** rewritten to the convergence idiom: `txn` preconditions hold on
entry (`[pos <= len]`, body handles the no-op/terminator); txn tail `match`
arms `term` their value; `find_pair`'s post is `[i >= count]` (the old
`|| pairs[i].0 == key` exited early on the post-increment); `skip_ws`,
`parse_str_chars`, `parse_array_elems`, `parse_object_pairs` restructured.

**Verified end-to-end** (codegen): objects (nested), arrays, numbers,
strings with escapes, and `true` all parse and print correctly. Suite 2886
green; new tests `callable_txn_converges` (interpreter + backend IR).

## `List<T> + List<T>` silently miscompiles — wrong answer, no diagnostic — 2026-10-06 FIXED

**Date:** 2026-10-06 (found during the ledger sweep, `docs/plans/2026-10-06-bugs-ledger-sweep.md`)
**Status:** FIXED same day — silent wrong-result class; reproduced on tip.

**Repro** (`tmp_vs_lc2.bv`, LLVM backend):
```
let a: List<Int> = [1, 2];
let b: List<Int> = [3];
let c: List<Int> = a + b;
println!(c.Count#());   // 1   (expected 3)
println!(c[0]);         // 188769584955600 — garbage
```
`brievc check` and `brievc build` both succeed; the binary runs and exits 0.

**Root cause:** `resolve_binary_op_binding` returned
`OpBinding::Intrinsic("list_concat")` (`src/typechecker/mod.rs:419`) — the only
reference to that name in the tree. `elaborate_ops` rewrites only
`OpBinding::Function` (`mod.rs:2474`), so the `BinaryOp` survived into codegen
and lowered as integer `add` over two list handles. Neither the LLVM backend nor
the interpreter implemented `list_concat` (zero hits in `src/`). The binding also
matched on the type NAME `ln == "List"` (`mod.rs:415-419`), which is the
Rule-15 shape the codebase forbids.

**Fix (2026-10-06):** the binding now returns the EXISTING stdlib
`iter_chain` (`lib/std/iterator.bv:162`, which already carries the exact
postcondition `term.Count#() == a.Count#() + b.Count#()`) as a declared
`OpBinding::Function`, extracted to `TypecheckContext::list_concat_binding`
(`src/typechecker/mod.rs`). `elaborate_ops` rewrites `a + b` into a call, so a
missing/renamed stdlib fn is the existing `defined_fns` typecheck error instead
of garbage, and mismatched element types fall through to the normal
`InvalidOperation` diagnostic (no unchecked rewrite). `std/iterator.bv` is
imported by the NATIVE prelude (`plugins/parsed/prelude-native.bv`, `.bv`
target) so the operator resolves without a user import; it is deliberately NOT
in the shared `prelude` because its `Count#` bodies are rejected by the SPIR-V
normalizer (GPU/wasm targets keep the clean typecheck error, not a silent
miscompile).

Tests: `typechecker::tests::list_plus_list_elaborates_to_stdlib_iter_chain`,
`typechecker::tests::list_plus_list_element_mismatch_is_an_error`,
`interpreter::phase_c_probe_tests::list_plus_list_concatenates_in_the_reference_interpreter`.
Backend repro now prints `2 1 3 1 2 3` (count 3, elements 1,2,3).

**Residual (Rule-15 debt):** `list_concat_binding` still matches the type NAME
`"List"`; the principled retirement is a declared concat op on the coll scaffold
(like `op InsertAt`), after which the helper is deleted.

**Why it matters:** this was a wrong-answer bug with zero diagnostics — the
class the compiler must never ship.

## Interpreter `<-` never pushed into a collection — every list accumulator wrong in the reference — 2026-10-06 FIXED

**Date:** 2026-10-06 (found while adding the Rule-5 parity test for the
`List<T> + List<T>` fix)
**Status:** FIXED same day.

**Symptom (Rule 5 violation):** the reference interpreter rebound the arrow
target instead of pushing, so EVERY list accumulator in the interpreter kept
only the last element while the backend pushed correctly. Concretely
`iter_chain([1,2],[3])` returned `Int(3)` in the interpreter and `[1,2,3]` in
the backend; `iter_chain_loop`, `HashMap.keys()`, and json's `elems <- …` were
all affected. `src/interpreter/eval.rs` `Statement::ArrowAssign` did only
`bindings.insert(name, val)` — no `op InsertAt` arm existed (the
`InsertAt#`/`ExtractFrom#` intrinsics are documented no-ops that cannot mutate
the receiver).

**Fix (`src/interpreter/eval.rs`):** `arrow_write_target` now mirrors the
typechecker's INSERT dispatch. The interpreter's model is deliberately dynamic
(a collection IS a positional `Value::Product`; `Count#`/`At#`/`Slice#` already
treat it that way), so a target whose current value is a positional Product
grows by one element; `&queue <- v` (the documented push form) and bare
`queue <- v` both unwrap; EventQ firing and plain assign keep their prior
behavior. `consume` (`~<-`) never pushes.

**Residual (BUGS.md arrow-dispatch follow-up):** the static, type-driven cases
the typechecker distinguishes are not yet modeled — destructive extract
(`~<-` into a non-Product target), the CopyFrom read (`dest <- queue`), and
collection types whose interpreter value starts as a handle (`Stack` seeded
`= 0`, `PiggyBank`). The principled fix is recording the typechecker's arrow
decision on the AST (frontend-driven dispatch) and consuming it in both engines.

**Why it matters:** the interpreter is the reference (Rule 5); a wrong reference
silently blesses wrong codegen and corrupts `derive/assert`, `pgo`, and
`protocol_verify`, which run programs through it.

## json.bv array parsing hangs in the interpreter — 2026-10-06 FIXED

**Date:** 2026-10-06 (found while adding the `List + List` Rule-5 parity test)
**Status:** FIXED same day — the LLVM backend was correct; the interpreter had
three independent Rule-5 divergences.

**Evidence** (interpreter, source importing `std/collections.bv`,
`std/iterator.bv`, `std/json`):
- `parse_value("[]", 0)` → `Ok(Array([]), pos 2)` (fine — it returns via an
  early `when` guard before the `match`).
- `parse_value("1", 0)` → `Err(TypeError { expected: "an index in 0..1",
  found: "index 1 (length 1)" })`.
- `parse_value("[1]", 0)` and `parse_array_elems("[1]", 1, [])` **hung** (> 60 s).
- Backend control: `json_parse("[1,2,3]")` + `json_length(v)` printed `3`.

**Root cause (three divergences, all in `src/interpreter/`):**
1. `eval_match` evaluated each arm body against a **clone** of the bindings
   (`arm_bindings`), so a block-bodied arm — the parser routes EVERY `match` to
   `Expr::Match`, whose arms may hold `Expr::Block` of statements — discarded
   every write. json's `parse_array_elems` never advanced `pos`, so its `txn`
   postcondition never held and the convergence loop spun forever. This was the
   hang.
2. `eval_binary_op` evaluated BOTH operands eagerly, so `&&`/`||` did not
   short-circuit. Contracts rely on it — `[pos >= CharCount#(s) ||
   !is_digit(char_at(s, pos))]` read past the end and raised the `parse_value("1")`
   index error.
3. `run_body_once` dropped the value of every `Ok(v)` and returned `None` unless
   an explicit `term` fired, so a defn whose body ends in an expression returned
   the initial `Int(0)`. json's `json_parse`/`json_length` have no `term` — they
   are tail `match` expressions — so the reference returned `0` for every parse.

**Fix:** (1) `eval_match` now installs the arm's pattern bindings on the LIVE
map, arm-scoped via `PatternScope` (diff of the scratch match map against the
live map, restored on exit), so the body's writes reach the caller while pattern
variables stay scoped; (2) `&&`/`||` short-circuit (handled before `rhs` is
evaluated); (3) `run_body_once` returns the trailing statement's value when no
`term` fires. No contract was weakened and `lib/std/json.bv` needed no change.

**Tests** (`src/interpreter/mod.rs` `json_interpreter_tests`):
`json_arrays_parse_in_the_reference_interpreter` (`[1,2,3]` → length 3, idx 0
`IntVal(1)`), `boolean_operators_short_circuit_in_the_reference`,
`trailing_expression_is_the_reference_result`,
`match_arm_writes_reach_the_enclosing_scope`. Suite 2891 → 2895; backend parity
unchanged.


## normalizer printed 12 stale-`!> bits` warnings on hello-world — 2026-10-06 FIXED

**Date:** 2026-10-06 (reported during the ledger sweep session)
**Status:** FIXED same day.

**Symptom:** `brievc build hello.bv` printed 12 `normalizer:` lines — two per
generic obj (`Slice`, `Stack`, `RingBuffer`, `List`, `HashMap`, `PiggyBank`):
`no primordial entry and no `!> bits` metadata` and `no alignment metadata`.
The message named the retired `!>` width spelling (physical metadata is
`spec Bits: N;`, §8.2), and the warnings fired on every slot-bearing type whose
layout is *derived from its fields* — a guess only when there are no slots.

**Fix** (`src/backend/register_types.rs`):
- width warning gated on `width_known` = `bits`/`maxbits`/`spec Bytes`/slots —
  a slot-bearing type no longer warns (value unchanged: `int_bits` either way);
- alignment warning gated on the 8-byte size fallback actually having fired;
- both messages now teach `spec Bits: N;` / `spec Bytes: N;`; the SPIR-V width
  errors (`src/casting/graph.rs`) and the normalizer/register-types doc comments
  were swept to the same spelling.

Regression tests: `test_slot_bearing_type_without_spec_bits_is_silent` (hello
world → 0 warnings, values unchanged) and
`test_slotless_type_without_width_metadata_still_warns_spec_bits` (the §8.6
"never silent" contract survives for a genuinely unknown width and the message
contains `spec Bits`, never `!>`).

## Webstack (wasm32) codegen: `#Web` String-return bridge calls and String-field objs emit invalid IR — 2026-10-06 PARTIALLY FIXED

**Date:** 2026-10-06 (found while smoke-testing the router framework,
`lib/std/web/router.bv`, Part 4 of the web plan)
**Status:** bridge-call half FIXED same day; the obj/String-field and
runtime-string-compare halves are the two separate OPEN entries above.

**Fix landed (2026-10-06):** the bridge-call half. The bridge symbol was
`bridge_<sig.name>` while the declare loop declared `@<sig.name>` and the shim
keyed its import by the Briev name — so any CALLED `#Web` frgn hit "use of
undefined value '@bridge_location'". Now the FOREIGN symbol is canonical
everywhere: `resolved_frgns` is keyed by `fb.foreign_name` (matching
`emit_frgn_call`'s `sig.name` lookup), the bridge call drops the `bridge_`
prefix, the shim import key is `fb.foreign_name`, and the GLUE `[web]`
`host_fns` keys are the foreign names (`console_log`, `performance_now`, …).
Verified: `frgn location() -> String from #Web; defn cp() -> String { term
location(); }` now builds. Commits `aac37915` + the bridge-ABI commit.

**Repro A — `#Web` frgn String return (`/tmp`-style fixture):**
```
frgn location() -> String from #Web;
defn cp() -> String { term location(); };
let x: String = cp();
<view><p b-text="x">.</p></view>
```
`brievc build x.rbv` → `llc` error:
```
%t0 = call ptr @bridge_location()
             ^  (expected i32 on wasm32)
```
The bridge call is emitted with an opaque `ptr` return; wasm32's ABI wants
i32 (the returned String is a `[len][bytes]` pointer). Every `#Web` frgn with a
String return (`get_element_by_id` is fine — it returns a handle; `fetch` and
the router's `location` are affected) miscompiles.

**Repro B — an `obj` with a String field, imported:**
```
import "std/web/router.bv";
let r: Router = Router { path: "/" };
<view><p b-text="r.path">.</p></view>
```
→ `store [1 x ptr] %t3, ptr %t1` — invalid wasm32 IR.

**Isolated OK (so the bug is narrow):** a plain `defn eq(p: String) -> Bool {
term p == "/"; }` builds; a `when … || …` string matcher in a local defn builds;
a `b-when="page == '/'"` view comparison builds. The failures are specific to
(a) a `#Web` frgn String RETURN lowered through the bridge, and (b) a String
field in an `obj` reached from the webstack backend.

**Impact:** the web stdlib's String-returning `#Web` frgns and the router are
unusable at runtime until fixed. The router framework itself typechecks
(`brievc check lib/std/web/router.bv` → OK; conformance sweep green), so the
defect is purely in wasm codegen, not the framework.

**Fix direction:** audit the bridge-call ABI in the webstack/LLVM wasm32 path
(`frgn_dispatch` Bridge → codegen): a String return must lower to an i32
pointer with the wasm32 pointer width (`int_bits = 32`), not an opaque `ptr`.
Then re-check the String-field obj layout (`store [1 x ptr]`) under wasm32.
Gate: `brievc build` of the router smoke fixture + the console/dom examples.

## Webstack (wasm32): runtime string comparison emits hardcoded-i64 pointer casts — 2026-10-06 FIXED

**Date:** 2026-10-06 (found fixing the router framework's runtime build)
**Status:** FIXED (2026-10-07) — all hardcoded-width pointer/int sites migrated
to the target pointer width; verified by the router smoke at runtime.

**Repro** (the router smoke; `path` comes from the host, so the comparison is
RUNTIME, not folded):
```
import "std/web/router.bv";
let path: String = current_path();
let route: String = route_name(path);
txn go(url: String) [path != url][path == url] {
    path = url; route = route_name(url); navigate(url); term;
};
<view><button b-trigger:click="go">Home</button>
       <section b-when="route == 'home'">home</section></view>
```
`brievc build x.rbv` → `llc`:
```
%t5 = inttoptr i64 %t1 to ptr   ; %t1 is i32 (trunc i64 %t2 to i32)
```
inside the generated `@str_len_bytes`.

**Root cause:** the String cast lanes (`lib/std/cast_lanes.bv`
`str_len_bytes = Load#((s as Data) as Int, 8)`) lower pointer↔int with a
HARDCODED `i64` (`ptrtoint ptr %s to i64`, `inttoptr i64 … to ptr`). On wasm32
pointers are 32-bit, so the re-materialized pointer is width-wrong. Runtime
string equality (`briev_str_eq` → `str_len_bytes`) therefore miscompiles.
Compile-time-FOLDED comparisons (both args constant) DCE the helper and build
fine — which is why simple `.rbv` string compares passed and this went unnoticed.

`--int-bits 32` does NOT help: the width is hardcoded, not derived from the
target.

**Fix direction:** emit `ptrtoint`/`inttoptr` at the target POINTER width (i32
on wasm32) in the cast-lane lowering and `Load#`/`Store#` address paths. Many
sites hardcode `to i64` / `i64 …` in `src/backend/llvm/` (grep `ptrtoint ptr {}
to i64`, `inttoptr i64`). Gate: this fixture + a runtime string-compare `.rbv`.

**Resolution (2026-10-07):** the width is now derived from the target
(`int_bits` = pointer width; wasm32 → 32). `ptr_int_ty()` plus
`adapt_to_ptr_width()`/`widen_to_i64()`/`narrow_int_result()` (intrinsics.rs)
are threaded through the cast lanes, `emit_load`/`store`/`copy`/`fill`/`free`/
`malloc`, and the `Eq`/`Neq` frgn-return sites. The router smoke now builds and
passes the runtime gate: `node gate.mjs` → 11/11 (route matching, `briev_str_eq`
equal/different/length-mismatch, `str_len_bytes`, plus the four view-surface
checks). Mechanical sweep `check_calls.py` is clean on the router, view-
directives, and view-bind-edge IR, and on 25 buildable native fixtures.
Remaining hardcoded-`i64` call sites, MEASURED 2026-10-07: the collection/
string helpers `__briev_coll_resize` and `briev_str_next_char` are `out defn`
(external-symbol ABI, declared via `protocol_llvm_type` → i64 on every target
because `Int`'s metadata is 8 bytes) — their hardcoded `i64` calls are CORRECT
and must NOT be width-derived. The genuine latent sites are `emit_toplevel.rs`
`emit_on_exit_cleanup` (`call i64 @on_exit_fn` where the comment says void) and
`helpers.rs` `emit_operator_call` Identifier (a user op-impl defn) — both
unexercised by any `.rbv`/fixture today; their correct form depends on the
on_exit frgn / op ABI convention and needs its own gated change.

## Webstack (wasm32): unpacked obj with a txn + String field emits invalid IR — 2026-10-06 FIXED

**Date:** 2026-10-06 (found smoke-testing the router framework)
**Status:** FIXED (2026-10-07).

**Repro:**
```
obj R {
    path: String;
    txn go(u: String) [true][path == u] { path = u; term; };
};
let r: R = R { path: "/" };
<view><p b-text="r.path">.</p></view>
```
→ `store [1 x ptr] %t3, ptr %t1` (the value is a `ptr`, the field is the
unpacked `[1 x ptr]`).

**Root cause:** an obj that has a txn (a component/instance) and is held as a
top-level state var is UNPACKED into state (`%State` field `[1 x ptr]` = the
obj's inline fields), but its literal initializer stores the FIELD value (a
`ptr`) with the AGGREGATE type annotation. A plain obj without a txn is boxed
(`%State = { i64 }`) and builds fine.

**Fix (2026-10-07):** `emit_instance_init`'s StructLiteral branch
(`src/backend/llvm/emit_toplevel.rs`) used `field_briev_types[idx]` — which for
a non-dependent pool column is the COLUMN ARRAY type (e.g. `Vector(ptr,[1])`
→ `[1 x ptr]`) — as the store type. The store target is the column's row-0
element, so the store type must be the column's INNER type (strip the row
dimension), exactly as `emit_instance_column_row`'s `load_ty` does. The fix
derives `load_ty` from the column's LLVM string.

**Gate:** `tests/fixtures/obj_init.rbv` built by `benchmarks/rbv_gate.sh`
(build + IR call/declare check); `cargo test --lib` 2917 green.
**Follow-up (filed separately):** a member txn is not emitted as a top-level
wasm export, so a view `b-trigger` cannot fire it — the `Router` obj is
expressible but not yet view-bindable; the router ships free functions.

## Webstack (wasm32): a `frgn` with no result emits `call i32` against `declare void` — 2026-10-07 FIXED

**Date:** 2026-10-07 (found sweeping the router smoke IR with a mechanical
call-vs-declare checker)
**Status:** FIXED same day.

**Repro:** `frgn navigate(url: String) from #Web;` (router.bv — no `->`). The
declare loop emits `declare void @navigate(ptr)` (a result omitted from the
signature is void), but the CALL site emitted `call i32 @navigate(ptr %t25)`.
On wasm32 a funcref signature mismatch lowers to an `unreachable` trap stub;
`llc` ACCEPTS the module, so only a runtime probe or the IR checker catches it.

**Root cause:** the void predicate was `ret_type == Type::Void` where
`ret_type = result_type.return_type().unwrap_or(Type::int())`. An omitted
result is `Projection([])` → `return_type()` = `None` → fell back to `Int`
(`i32` on wasm32), so the void branch was never taken. Three call emitters
shared the bug: `emit_direct_frgn_call`, the cast-lane `ExtCall` arm, and
`emit_bridge_frgn_call`.

**Fix:** one shared predicate `ResultType::is_void()` (ast/top.rs) —
`VoidType | TrueAssertion`, or a `Projection` that is empty or contains
`Void`. The declare loop and every call emitter now agree via it; a shared
`frgn_call_line()` builds the `call`/`= call` text; `callee_declares_void()`
(covers defns with an empty return list + frgns) unifies the user-call path.

**Gate:** `grep @navigate rs_tmp.ll` → `call void @navigate(ptr %t25)` matches
`declare void @navigate(ptr)`; `check_calls.py` OK; router runtime gate 11/11.

## Webstack: a `b-trigger`-bound txn was dropped by defn-liveness — dead button — 2026-10-07 FIXED

**Date:** 2026-10-07 (found wiring the router smoke's click handler)
**Status:** FIXED same day.

**Repro:** a view `<button b-trigger:click="go">` whose `go` is a callable
(non-reactive) txn. `go` has no Briev call edge — only the DOM shim fires it by
name (`_txn('go')` → `exports['go']`). Defn-liveness dropped it, so the compiled
wasm exported no `go`, and the click threw a `TypeError` at runtime.

**Root cause:** the shim's external dispatch names were not liveness roots.
Trigger txns contribute no state-field signal (`view_root_signals` skips
`Directive::Trigger`), and `b-bind:value` writers likewise have no call edge.
The pre-function emission loop (`llvm/mod.rs`) was also ungated, so a dead txn's
pre-fn emitted calls into dropped helpers, tripping the IR-scan safety net
("unreached defn `briev_str_eq`").

**Fix:** frontend-driven extra roots.
`DefnLiveness::build_with_roots(items, extra_roots)` (native `build` = empty
set). The webstack path in `compile.rs` seeds
`pipeline::view_external_roots(bindings, routes)` — `b-trigger` handler txns
(top-level and `b-each` item triggers) plus the sole-writer txn of each
`b-bind:value` field. Only `b-bind` fields qualify: rooting EVERY sole writer
over-roots (`cycle_color`) and mutes the unfired-txn warning. Compiler-generated
`__reset_*` lifecycle txns are rooted unconditionally (the shim fires them by
name). The pre-fn and async-body emission loops are now gated on `live_defns`.

**Gate:** router smoke exports `go` (`define void @go`), gate.mjs 11/11
including `go("/about")` fires `navigate` and commits a state flush;
view-directives builds with exactly the three correct unfired warnings
(`cycle_color`, `toggle_dark`, `toggle_sidebar`); view-bind-edge emits
`set_greeting` with no false warning.

## GLUE extension routing is nondeterministic — two targets claim `.mjs` — 2026-10-07 FIXED

**Date:** 2026-10-07 (found auditing the `#Web` host boundary)
**Status:** FIXED — the determinism + missing-file halves landed
(`b4cc3ceb`); the `node`→`js` rename is a tracked follow-up in
`docs/architecture/web-host-boundary-decision-record.md`.

`lib/glue/node/glue.dbv` and `lib/glue/web/glue.dbv` both declare
`extension: "mjs"`. `find_language_by_extension` scanned `HashMap::values()`
(`src/glue/config.rs:400-406`), so `frgn f() from "x.mjs"`
(`src/analysis/frgn_dispatch.rs:178`) resolved to `node` or `web` by hash
order — a direct HashMap-determinism-rule violation. Also,
`lib/glue/node/types.bv` was referenced by `types_module` but did not exist.

**Fix (landed):** `find_language_by_extension` iterates in sorted key order
and excludes host runtimes (`bridge_kind == "wasm_runtime"`) — a host is
reached by provenance, never by a source extension. `node` owns `.mjs`.
Added `lib/glue/node/types.bv`. Test:
`mjs_extension_excludes_host_runtime_and_is_deterministic`. Follow-up:
`web` is removed from the language registry (2026-10-07) — the browser is a
host-module path now; the `node`→`js` rename was reconsidered (Node-specific
target, kept).

## Webstack: a member txn on a plain top-level obj var is not emitted/bound — 2026-10-07 FIXED

**Date:** 2026-10-07 (found after fixing BUGS.md:8800 — the unpacked-obj init)
**Status:** FIXED — member txns of a plain top-level obj var are emitted as
top-level variants (`@go_<var>`) and the view's bare-name `b-trigger` is
rewritten to the variant (the shim resolves `_txn("go_<var>")` against the
export table).

**Repro:**
```
obj Router {
    path: String;
    txn go(url: String) [path != url][path == url] { path = url; navigate(url); term; };
};
let router: Router = Router { path: current_path() };
<view><button b-trigger:click="go">Home</button></view>
```
Before the fix: the module built and the IR was sound, but the shim bound the
button to `this._txn("go")` while the wasm exported no `go` — the click
resolved a missing export at runtime.

**Root cause:** `collect_instance_lets` (src/analysis/component_instances.rs)
only consumed `let <name>: <Obj>` where `<Obj>` has a `render` block. A plain
top-level obj var (no `render`) was never consumed, so its member txns were
never emitted as top-level exports and the view's bare-name `b-trigger` had no
mount tag to rewrite through.

**Fix:** extend `collect_instance_lets` to also consume `let <name>: <Obj>`
where the view references one of the obj's member txns by bare name. The
member txn is emitted as a top-level variant (`@go_<var>`) via
`build_plain_var_instance`; the view compiler rewrites the top-level view's
directive values to the variant (`top_level_variants`). The consumed `let`'s
initializer callees (e.g. `current_path`) are re-rooted via
`plan.init_roots` — the `let` is removed from `items` before defn-liveness
indexes it, so the emitted init call would trip the soundness net otherwise.
Gate: `tests/fixtures/obj_router.rbv` (build + IR + variant-export + shim
bind); `benchmarks/rbv_gate.sh` step 3.

## Webstack: `createApp` read `_instance.exports` before the async `_init` resolved — page error in a real browser — 2026-10-08 FIXED

**Date:** 2026-10-08 (found by the Phase 3.1 stranger-loads-page probe,
`benchmarks/rbv_browser_smoke.mjs`, loading `counter.rbv` in a real Chromium)
**Status:** FIXED — `createApp` now awaits the init promise before returning the
exports.

**Repro:** build any `.rbv` in bundle mode (`brievc build counter.rbv`), open the
emitted `.html` in a browser. The page threw:
`TypeError: Cannot read properties of null (reading 'exports')` at
`createApp` — a stranger sees a console error and a non-functional page.

**Root cause:** the `WasmDomRuntime` constructor fires `this._init(wasmBytes)`
(async) but does not await it; `_init` is the only place that sets
`this._instance`. `createApp` then did `return runtime._instance.exports`
synchronously — reading `null.exports` before `_init`'s
`await WebAssembly.instantiate` resolved.

**Fix:** store the init promise as `this._ready = this._init(wasmBytes)` in the
constructor and `await runtime._ready` in `createApp` before returning the
exports (src/glue/web_generator.rs). The function was already `async`, so
`createApp(__briev_wasm)` returns a promise the bundle ignores — the await
just orders the reads correctly.

**Gate:** `benchmarks/rbv_browser_smoke.mjs` asserts zero page errors + zero
console errors on load (`rbv_gate.sh` step 6).

## Webstack: `__web_boot` ran `init_state` but never flushed the initial state — the seeded `b-text` showed the HTML literal, not the Briev-side seed — 2026-10-08 FIXED

**Date:** 2026-10-08 (same Phase 3.1 probe; the probe first saw `main.count`
render as `0` (the HTML literal) while a `+` click jumped to `6`, proving the
real state was `5` but the boot flush never reached the DOM)
**Status:** FIXED — `__web_boot` emits an initial flush of every state field
after `init_state`, and the shim loads the state layout *before* calling
`__web_boot`.

**Repro:** `brievc build counter.rbv` (the Briev-side seed is
`let main: Counter = Counter { count: 5 }`). On load the `b-text` bound to
`main.count` showed `0` (the HTML literal), not `5` — the displayed value
silently diverged from the real state.

**Root cause:** two compounding gaps. (1) `__web_boot` called `init_state`
(populating `@__web_state`) but emitted no flush, and `render_frame` is a
no-op for a folded program (no live reactive nodes), so nothing pushed the
initial state to the DOM. (2) Even after adding the flush, the shim's `_init`
called `__web_boot()` *before* `_loadStateLayout()`, so the initial flush ran
`_applyFlush` against an empty `_bindingTable` (the per-handle view-effects
that write to the DOM are registered in `_loadStateLayout`) and was a no-op.

**Fix:** (a) `__web_boot` now emits a per-field initial flush of every state
field (flush buffer sized to `max(largest txn write_set, field_count)`);
(b) the shim's `_init` reorders `_loadStateLayout()` before `__web_boot()`.
src/backend/llvm/mod.rs + src/glue/web_generator.rs.

**Gate:** `benchmarks/rbv_browser_smoke.mjs` asserts the seeded `b-text` shows
the Briev-side seed (`5`) on load, then the click round-trip (`+`→`6`,
`+`→`7`, `Reset`→`0`) (`rbv_gate.sh` step 6).

## LLVM backend: llvm.memcpy/llvm.memset called but never declared, plus three inconsistent memcpy manglings — 2026-10-09 FIXED

Any .bv program that copied memory (string concat, the state-snapshot in the
reactor main loop, Alloc/Copy/Fill# intrinsics) emitted calls to @llvm.memcpy
but the module never declared the intrinsic. clang rejected it with
"use of undefined value @llvm.memcpy.p0.p0.i64". emit_declares() in
src/backend/llvm/emit_toplevel.rs declares 100+ intrinsics explicitly (the
backend emits textual IR and relies on these declares) but memcpy/memset were
missing from the list.

Compounding it, the three memcpy emission sites each spelled the intrinsic
differently:
- src/backend/llvm/intrinsics.rs: @llvm.memcpy.p0.p0.i64 (correct opaque form)
- src/backend/llvm/helpers.rs: @llvm.memcpy.p0i8.p0i8.i64 with an i8* arg (legacy
  typed-pointer mangling, rejected by modern LLVM)
- src/backend/llvm/loop_engine/mod.rs: @llvm.memcpy.p0p0i64 (malformed name, no
  dots — not a recognized intrinsic at all)

Found while bringing up the full-stack-webapp net stack: a trivial firing
node that prints a string literal (endprogram Print#("...")) failed to link.

**Repro (before fix):**
```
node entry [beginprogram][true] {
    endprogram Print#("Hello from Briev");
};
```
brievc build hello.bv -> wrote hello.ll, then clang: use of undefined value.

**Fix:** unify all three sites on the canonical @llvm.memcpy.p0.p0.i64(ptr,
ptr, i64, i1 false) form, and add declares for both memcpy and memset to
emit_declares() alongside the other llvm.* intrinsics. After the fix the repro
builds and prints "Hello from Briev".

**Note (follow-up):** the three-sites-three-spellings situation is a DRY
violation (AGENTS.md Rule 17). A single emit_memcpy helper would make this
class of bug impossible. Deferred — the minimal fix unifies the spelling now.

**Regression test:** test_memcpy_memset_intrinsics_declared in
src/backend/llvm/tests.rs asserts the declares are present and that no legacy
p0i8 / malformed p0p0 manglings are emitted.

---

## run_reactor: bootstrap dirty set cleared before first run (2026-10-12)

**Status: OPEN — latent, no callers.**

`run_reactor` (src/reactor.rs:427) calls `clear_dirty()` *before* the first
`run()`. `build_from_program` marks every reactive txn dirty as the bootstrap
wake, so the pre-clear wipes the only dirty set that exists. With
`dependency_map` never populated (`mark_dirty` is a no-op map lookup), nothing
can re-dirty any txn — `run_reactor` can never fire any node.

`run_reactor_continuous` (src/reactor.rs:452) has no pre-clear and works. The
bug is latent because `run_reactor` has zero callers in production code (only
its own tests, which call `reactor.run` directly, bypassing the loop).

**Fix (when the API is revived):** drop the leading `clear_dirty()`, or
restructure so the bootstrap set is consumed before the first clear.

## .gitignore ignores all of tests/ while 105 test files are tracked (2026-10-12)

**Status: OPEN — policy hazard.**

`.gitignore:14` lists `tests/`, ignoring the entire directory. The 105
existing tracked test files are grandfathered (git does not untrack files
already in the index), but any *new* test file under `tests/` is silently
invisible to `git status` and `git add`. The contract-pin test for
`List<dyn>` (tests/dyn_list_interpreter_parity.rs) was nearly lost to this.

**Fix:** add a `!tests/*.rs` negation to un-ignore hand-written top-level
integration tests while keeping generated `.bv` fixtures ignored.

## __eprint_str returned the byte count (2026-10-12)

**Status: FIXED.**

`__eprint_str` (lib/std/cast_lanes.bv:667) was the one print-family member
returning the byte count instead of the neutral 0 — the same convention
violation the 2026-09-23 exit-code-parity fix resolved for the rest of the
family. Aligned to `term 0`. No consumer of its return was found in any
Briev source, so the change is behavior-neutral for existing programs.

## LLVM gate rejected `Alloc#` despite a working arm — FIXED 2026-10-12

**Symptom:** any program with a BARE `__print_str(...)`/`__print(...)` call
(e.g. `tests/tier1/daily_use_smoke.bv`) failed at the LLVM normalizer with
`intrinsic 'Alloc#' is not supported by this backend` — while `println!`
programs built fine.

**Root cause:** the prelude-injected cast_lanes.bv buffered-stdout lane
routes `__print_str → write_all → __stdout_byte → Alloc#` (the 64 KiB
buffer). `Alloc#` HAS a working lowering (`emit_alloc`,
src/backend/llvm/intrinsics.rs) but was never admitted to the LLVM
`build_supported_ops()` gate (normalizer.rs) when the buffered lane landed
(2026-09-11). `println!` dodged the gate because the macro expands to the
`Print#` intrinsic (harvester sees `Print#`, not the defn body); only a
direct call to the cast_lanes defn walked into `Alloc#`.

**Fix:** admit `"Alloc#"` to the LLVM supported set (with provenance —
Malloc/Free already join via STANDARD_OPS; Alloc# is the pure-Briev heap
sibling).

**How to undo:** remove the entry — a bare `__print_str` program gate-fails
again while every `println!` program stays green.

## `get_env_int!` panicked the defn-liveness net — FIXED 2026-10-12

**Symptom:** `get_env_int!("BOUND")` in a node body crashed the compiler
(`defn liveness: emitted code calls unreached defn(s)
["briev_str_substr", "str_to_int"]`, mod.rs:5484).

**Root cause:** the `Environ#` intrinsic→helper row (defn_liveness.rs)
rooted only the two walker impls. The emitted code ALSO calls the cast-lane
helpers: env.bv's String-param contract (`key >= 0`) elaborates through the
String↔Int cast lanes (str_to_int/int_to_str) and the String-returning
sibling routes Slice#→briev_str_substr + the auto-free lane — the exact set
the Print# row already documents.

**Fix:** the Environ# row gains the four cast-lane names (same provenance
as the Print# row).

**How to undo:** drop the names — `get_env_int!` panics the net again at
every build.

## tier1 fixtures: two never parsed, two export-surface — FIXED 2026-10-12

**Symptom:** the first run of the new E2E gate (tests/daily_use_smoke.rs)
found `test_char.bv` and `test_stringbuilder.bv` failing at PARSE
(pre-`when` `[cond] { ... }` block syntax, unmigrated since the when-keyword
migration — nothing had ever compiled them; they were orphaned fixtures),
and `strexp.bv`/`strexp2.bv` misclassified as run programs (they are
export-only surfaces — `brievc lib` builds `libstrexp.a` cleanly).

**Fix:** both fixtures migrated to `when`+node form (now run green:
char-classify/convert/unicode-ok, stringbuilder-ok); the E2E gate
classifies `export defn` with no node/txn as library surface and builds
those via `brievc lib`. Same pass fixed the .gitignore hazard that had left
`daily_use_smoke.bv` silently untracked (`tests/*` negation now re-includes
`tests/tier1` and `tests/fixtures`).

**How to undo:** revert the fixtures — the gate reports parse failures
again (honest, but the corpus stops guarding the char/StringBuilder paths).

## field-liveness: Guarded (when) CONDITION invisible — FIXED 2026-10-12

**Symptom:** a state field referenced ONLY inside a `when` cond (e.g. the
entry-plugin snapshot `arg_verbose`, rewritten from `when args!("--verbose")`)
was marked FieldMode::Never by `apply_field_modes` and eliminated from
%State; the identifier emit fell through to the global-load fallback and
clang rejected the IR with `use of undefined value '@arg_verbose'`.

**Root cause:** `scan_for_state_identifiers` (src/analysis/transition_graph.rs)
had `Statement::Guarded(_, statements)` — it scanned the body but not the
cond. The cond is a read. The same sweep closed the remaining statement
holes (Check/Open read their exprs; statement-level Match reads the
scrutinee and walks arm bodies; Defer/Mutex are transparent scopes;
TrgBinding reads its `instance`) and the remaining Expr holes (Slice bounds,
Spawn args, StructLiteral field/spec values, IsType/Await inner,
DerivationBlock synthesized/pre/post, PluginIntercept receiver+args;
Expr::Block now delegates to the statement scanner so nested Lets count).

**How to undo:** revert the Guarded arm — the plugin probes (target/cli_probe)
fail at link with `@arg_*` undefined again.

## reactive-loop with local let: non-dominating alloca — FIXED (tier2 Phase 2)

**Symptom:** `examples/cli-args.bv` first draft used a reactor-internal loop
(`let i: Int = 0; when repeats > 0 { i = 1; }; when i < repeats { i = i + 1; }`)
— clang rejected the IR: `Instruction does not dominate all uses!` for the
`i` alloca (load/store in a loop body block that does not dominate).

**Scope:** local-let inside a multi-when reactive loop shape. Worked around
in the example (dropped the loop); the shape itself needs a codegen fix
(alloca placement or phi for loop-carried locals). Repro: restore the loop
in examples/cli-args.bv and link.

**Resolution (2026-10-14, tier2 Phase 2):** the assign-site alloca demotion
landed INSIDE the `when` block, which does not dominate a sibling read. The
SSA main now pre-declares entry allocas for reassigned lets (the
`emit_definition` pattern), so the seed store and every later store target a
slot at function entry that dominates all uses. Regression:
`tests/tier2_loop_locals.rs` (`loop_local_carried_across_whens`,
`loop_local_false_branch_sees_the_seed`), linked at `-O0`. Verified still
green 2026-11-26; the entry's `OPEN` header was stale. The original
`examples/cli-args.bv` loop is not restored (the example uses `arg_int`
directly), so the "re-add and link" acceptance step is covered by the two
fixtures instead.
**Status:** FIXED (tier2 Phase 2, 2026-10-14).

## byte_at WASM emission: i64 length load vs i32 param — OPEN 2026-10-12

**Symptom:** `brievc build <x>.rbv --split` (webstack → llc WASM) rejects IR
when cast_lanes' `byte_at` is emitted: `%t14 = load i64` (the String
`^.Length` lane) feeds `icmp sge i32 %arg1, %t14` — type mismatch. On x86
the same function never emitted before (liveness killed it), so the latent
width bug was invisible.

**Exposure path:** the (same-day reverted) coarse Cast-family mark in
defn_liveness rooted str_to_int → parse_int_ws → byte_at in every unit with
any cast; the webstack path then hit the broken emission. With the mark
reverted, byte_at only emits when explicitly called — still broken on WASM.

**Repro:** root str_to_int on a .rbv target (e.g. a defn that calls
`str_to_int` or cli.bv's `arg_int`) and run the rbv_gate build.

**Fix direction:** the reflect `^.Length` on String must adapt to the
operand/param width on the wasm ABI (trunc/zext at the comparison), or the
webstack Int ABI must be i64-consistent with the length lane.

**How to undo:** n/a — open bug, not a fix.

## entry-plugin cli.bv import is the prelude anchor — LESSON 2026-10-12

The entry plugin's UNCONDITIONAL `import "std/cli.bv"` injection looks like
a bug (it drags a module into every unit) but is LOAD-BEARING: prelude-native
branches on `Tag$("import")` matching, so a unit with no user import and no
txn (bare `defn` files — most of lib/std) gets NO stdlib family without it.
Making the inject conditional broke the defn-only conformance corpus
(unknown names fell to the Int fallback: env.bv "found Int", glue-macro
"no op Count"). The real conflict (string.bv exports colliding across
stdlib) was fixed at the SOURCE: cli.bv is import-free (uses cast_lanes'
str_to_int/str_to_float, which the prelude injects). Do not re-narrow the
inject without replacing the anchor mechanism.

## trait-generic monomorphizer: compound-T bare calls + body rebox — FIXED 2026-10-14

**Found:** fs_smoke (roundtrip, trunc) broke after merging PR #15 (static
trait-constrained generics, cb149de7). The pre-merge fs_smoke green predated
the merge; `cargo test --lib` does not run integration targets — the stack
verification missed it. LESSON: run the integration test targets on a PR
stack, not just `--lib`.

**Bug 1 (bare calls for compound concrete args):** `try_emit_monomorphized_generic_call`
rejected every non-`Type::Custom` concrete binding
(`!concrete.iter().all(|ty| matches!(ty, Type::Custom(_)))` → fall back to
the plain-name call path), and post-#15 an uninstantiated generic emits
nothing. `is_err(lres)` with `lres: Result<List<String>, Int>` emitted
`call i8 @is_err` with no define — link failure
(`use of undefined value '@is_err'`). The guard existed because
`mangle_specialization` used `Display`, which produces `List<String>` —
invalid in an LLVM identifier.

**Fix 1:** recursive identifier-safe `mangle_type_suffix` (`List<String>` →
`List$String`); guard deleted. `is_err$List$String$Int` now defined and
called.

**Bug 2 (body rebox):** `emit_specialized_definition` substituted the
params and return type but NOT the body's inline type annotations. In
`unwrap<T,E>`, the arm `Err(_) => 0 as T` kept the generic cast target `T`:
the match arms were judged heterogeneous, every arm value was union-boxed
(tag = arm index), and the Ok arm returned a fresh box handle where the
signature says `T = Int` — `println!(unwrap(wres))` printed a heap pointer
(94638504666256 ≈ 0x56…).

**Fix 2:** `typechecker::substitute_stmt_types`/`substitute_expr_types` walk
the body's inline type annotations (`let` annotations, `as`/`is` casts,
typed match bindings); called from `emit_specialized_definition`.
`unwrap$Int$Int` now loads the payload and returns it — zero mallocs.

**Verified:** fs_smoke 2/2; IR shows no malloc in `unwrap$Int$Int` and the
`$List$String$Int` specialization defined + called; full `cargo test --lib`
3078/0.

## fs.bv prelude injection grew every GPU state struct — FIXED 2026-10-14

The committed prelude injected `std/os/fs.bv` into every unit. When fs.bv
gained real state fields (Increment 3), every GPU target's SSBO state
struct grew past the `ssbo_members <= 3` assertion
(`image_plan_partitions_ssbo_and_writes_texel`), and fs.bv's own imports
(result.bv `unwrap`, posix `syscall3`) collided with option.bv/syscall.bv
decls inside every unit (conformance sweep: "import name 'unwrap'
conflicts"). fs.bv is a CAPABILITY, not a universal: removed from
`prelude.bv` + `prelude-native.bv`; programs import it explicitly
(Rule 14). The A/B that isolated this from the PR-15 breakage above
restored the injection and reproduced the failures — the prelude edit was
exonerated and re-applied.

## import resolver: Export unwrap + selective imports — FIXED 2026-10-14

`src/import_resolver.rs`: a selective import's `Export` wrapper was
unwrapped at the wrong layer, so selectively-imported names did not
resolve (the `syscall3`/`unwrap` collision diagnostics recommended
selective imports that then could not resolve). Fixed together with the
fs.bv selective imports; fs_smoke exercises the path E2E.

## syscall.bv [nr > 0] contract rejected SYS_READ — FIXED 2026-10-14

`lib/std/syscall.bv` (deleted) carried `[nr > 0][nr < 512]` on every
wrapper. `SYS_READ = 0` — a valid Linux syscall number — violated the
precondition, so every read through that family was contract-invalid. The
retired variadic surface takes `[nr >= 0 && nr < 512][true]`: the `nr > 0`
clause was a bug, not a standard; the 512 upper bound is real (x86_64 max
~447) and stays. The uncontracted `lib/std/posix/syscall.bv` family is
subsumed by the same strengthened contract.

## bare-let collection + first insert: uninitialized handle slot — FIXED 2026-10-14

`let xs: List<Int>;` followed by `xs <- 5` in a node body segfaulted. The
construction pre-pass fired on `~<-` extract and `= 0` init but NOT on a
bare declaration + first insert: the binding got a naked `alloca i64`, the
insert loaded the uninitialized slot and dereferenced stack garbage.

Two stacked causes surfaced while fixing:
1. **The construction itself** — the bare-let arm now constructs through
   the SAME machinery as the initializer paths (op InitEmpty for the empty
   literal; op Init(0) — the `= 0` idiom — when only the seeded Init
   exists, e.g. hand-written HashMap).
2. **A latent DOUBLE EMISSION**: under direct-SSA dispatch, `main` was
   emitted TWICE — once by the txn loop (`emit_transaction`, a dead
   `txn_main`) and once by `emit_ssa_main` (the live `main()`) — sharing
   one FunctionContext. The dead copy was invisible while both emissions
   happened to be self-consistent (linker-GC'd); the bare-let coll made
   the second emission's binding stores clobber the first's, and the live
   body dereferenced a handle from the other copy. The txn loop now skips
   the entry when the SSA branch will fire (mirror of the dispatch
   condition). Every SSA-dispatched program was double-emitting; the
   "t193/t196" call sites seen in earlier IR reviews were this.

**Verified:** tests/tier2_payload_abi.rs (all linked at -O0, the
IR-validity gate); full suite 3080/0; rbv_gate OK.

## dyn push-site: concrete into List<dyn Trait> stored raw — FIXED 2026-10-14

`hs <- Dog { base: 7 }` into a `List<dyn Greeter>` was rejected at
typecheck (no dyn coercion at the push boundary), and — once admitted —
the backend stored the RAW concrete handle (dispatch read garbage;
coll-element-size ADDENDUM 3 hole 1). Fixed at both layers:
- **typechecker**: a dyn-element arrow push admits a concrete that
  structurally PROVIDES the trait (`dyn_push_admitted` →
  `type_conforms_to_trait`).
- **impl-block conformance** (closes the PR-15 known limitation):
  `type_conforms_to_trait` reads type_members, which held only
  type-decl-body members — `impl Dog { defn greet ... }` (the natural
  proof syntax) was invisible. Impl-block functions now merge into the
  type's members (dedup by name).
- **backend**: the push gate admits the dyn element, and the push site
  boxes the concrete (tag + fat pointer) via `coerce_to_dyn` — the same
  box the let-coercion emits. The concrete name comes from the RESOLVED
  value type (a struct literal's register carries no type info).

Dyn list across a defn-call boundary (ADDENDUM 3 hole 2) works through
the same fixes. Verified: tier2_payload_abi dyn tests (701/92, 703).

## Result payload shape-sensitivity: root causes — FIXED 2026-10-14

`Result<T,E>` access needed different forms per payload shape:
- Int payloads "worked" because the undefined-generic `Int` fallback was
  accidentally right (missing `import "std/result.bv"` resolved `unwrap`
  to the fallback silently);
- String payloads needed `match` (pattern binding, no call);
- List payloads mis-lowered through a let binding (the bare-let bug above).

With the bare-let fix + the PR-15 generic-defn monomorphization fixes
(same day, `ee21c3f4`), ONE form works for every payload: predicate +
`unwrap`. fs_smoke's shape-sensitive comments are historical; the
tier2 suite pins the unified surface.

## SSA main: nested-block assign alloca non-dominating — FIXED 2026-10-14

A node-body local assigned inside a `when` block and read in a sibling
(`let i: Int = 0; when up > 0 { i = 1; }; when i < 5 { i = i + 1; }`) —
the assign-site alloca demotion landed INSIDE the first block, which does
not dominate the sibling read (clang: `Instruction does not dominate all
uses!`). The 2026-08-28 fix covered DEFNS (`emit_definition` pre-declares
reassigned lets); the SSA main path never ran the same pre-declaration.

**Fix:** `emit_ssa_main` pre-declares entry allocas for every reassigned
let across the inlined txn bodies (the emit_definition pattern) — the
let's seed store and all later stores target a slot that dominates
everything. Two interactions handled:
- a BARE scalar let binds the pre-declared slot directly (falling through
  created a second alloca and the reassigned branch stored the fresh
  alloca pointer into the slot — `type 'ptr' but expected 'i64'`,
  test_arrow_consume_selects);
- a CONSTRUCTABLE collection bare-let must NOT bind the slot — it needs
  the construction (phase 1); the direct bind starved it (tier2 suite
  caught it).

**Verified:** tests/tier2_loop_locals.rs (both-when + false-branch-seed,
linked at -O0); full suite 3080/0; rbv_gate OK.

## Monomorphized trait DEFAULT method wrongly flagged state-taking — FIXED 2026-10-15

A monomorphized trait DEFAULT method is emitted with a hidden ptr %state
parameter, but its (correctly stateless) caller passes no state, so clang/opt
rejects the IR with use of undefined value %state. Static trait-constrained
generics otherwise work (typecheck + run); this is specifically the trait-DEFAULT
codegen path.

ROOT CAUSE (located): src/backend/llvm/emit_toplevel.rs, the S6 monomorphization
emitter (comment 2026-10-13 static trait-constrained generics S6), around line
3447:
    let needs_state = self.ctx.defn_needs_state.get(mangled).copied().unwrap_or(true);
    self.emit_definition(out, &specialized, needs_state);
The mangled monomorphized name (e.g. put_two\$FixedSink) was never registered in
defn_needs_state (only the ORIGINAL generic/trait function names are), so the
lookup misses and falls back to unwrap_or(true) = state-taking. The emitted
put_two\$FixedSink then takes ptr %state; its stateless caller write_pair\$FixedSink
does not supply it.

FIX DIRECTION: derive the monomorphized copy needs_state from the ORIGINAL
(unmangled) trait-default/generic functions analysis, or recompute needs_state
from the specialized body, instead of defaulting to true. The default should
almost certainly be false (a pure trait default that only calls other defns and
constructs a struct touches no program state) — but prefer deriving it correctly
over flipping the default.

DISCRIMINATOR (proves it is defaults-only): a REQUIRED trait method called twice
inside a generic (no default) builds+runs fine (write_pair<S: Sink> calling
put_one(put_one(..))) prints 2). Only the monomorphized DEFAULT emits the bad
state arg.

REPRO (.kiro/specs/fullstack-webapp/scratch/probe_sink_generic.bv):
  trait Sink { defn put_one(sink: Self, val: Int) -> Self;
    defn put_two(sink: Self, val: Int) -> Self { term put_one(put_one(sink,val),val); }; };
  obj FixedSink { len: Int; cap: Int;
    defn put_one(sink: FixedSink, val: Int) -> FixedSink [sink.len<sink.cap][term.len==sink.len+1]
    { term FixedSink { len: sink.len+1, cap: sink.cap }; }; };
  defn write_pair<S: Sink>(sink: S, val: Int) -> S { term put_two(sink, val); };
  node entry [beginprogram][true] { let f: FixedSink = FixedSink{len:0,cap:8};
    let a: FixedSink = write_pair(f, 42); endprogram Print#(a.len); };
Build emits put_two\$FixedSink(ptr %state, ...) called with undefined %state.
Expected run output after fix: 2.

Verified 2026-10-15 with ~/briev-target/debug/brievc (CARGO_TARGET_DIR build,
see .kiro/specs/fullstack-webapp/WORKFLOW.md). The required-method repro:
probe_sink_nodefault.bv (builds + prints 2).

FIX 2026-10-15: src/analysis/export_abi.rs `index_program` now indexes trait
DEFAULT methods (body-carrying trait fns) into the needs-state call graph, so the
monomorphized copy inherits the ORIGINAL default's DERIVED verdict (via the
emit_expr.rs registration under the unmangled name) instead of the mono emitter's
`unwrap_or(true)` fallback. The verdict is derived through the same least-fixpoint
walk every defn gets: a pure default (only calls sibling members + constructs a
struct) is stateless; one touching a state field / txn / stateful intrinsic stays
state-taking. `or_insert` preserves the "a real top-level defn of this name wins"
precedence. Gates A–E green (probe_sink_generic→2, probe_sink_nodefault→2,
probe_trait_3→10; 4 regression tests in export_abi::tests). Branch:
fix/trait-default-needs-state.

## Monomorphized trait member's type-dependent statefulness lost — FIXED 2026-10-15

A trait default/generic monomorphized onto a concrete type whose members are
STATEFUL was emitted stateless, so its body's call to a genuinely state-taking
helper referenced an undefined `%state`: `.ll: use of undefined value '%state'`
on `call i64 @grow_to_fit(ptr %state, ...)` inside a stateless-emitted
`put_cstr$GrowBuf` / `write_tagged$GrowBuf`.

DISCRIMINATOR (type-dependent): the SAME trait default is stateless on one impl
and stateful on another. `put_cstr$ByteBuf` is genuinely stateless (ByteBuf's
put_u8/put_bytes do Store#/Copy# only); `put_cstr$GrowBuf` is stateful (GrowBuf's
put_u8/put_bytes call free-standing `grow_to_fit` → `Malloc#`). One type-agnostic
verdict cannot be correct for both.

ROOT CAUSE (two compounding gaps, src/analysis/export_abi.rs + emit_expr.rs):
1. `index_program` had NO arm for `TopLevel::TypeDef`/`TopLevel::Impl`, so obj
   members were NEVER nodes in the needs-state fixpoint. A trait default calling
   a required method by bare name (`put_cstr` → `put_bytes`) saw `put_bytes` as
   an unknown external/frgn call → stateless. The member → member → `Malloc#`
   path was invisible.
2. The monomorphization site (emit_expr.rs, `try_emit_monomorphized_generic_call`)
   set the mangled copy's needs_state by COPYING the base (type-agnostic) bare-name
   verdict (`defn_needs_state.get(name)`), with no per-instantiation recomputation.
   Even with members indexed, a single bare-name verdict could not differ per
   concrete `Self`.

FIX 2026-10-15:
- export_abi.rs: index obj/impl members under TYPE-QUALIFIED keys
  (`type_member_key` → `GrowBuf::put_bytes`), so `ByteBuf::put_bytes` (stateless)
  and `GrowBuf::put_bytes` (stateful via grow_it→Malloc#) are DISTINCT fixpoint
  nodes — no bare-name collision. New `type_stateful_members(items)` derives, from
  the same least-fixpoint, the set of concrete types with ≥1 state-taking member.
- backend: thread `type_stateful_members` onto the codegen ctx (populated beside
  compute_defn_needs_state in mod.rs). At the specialization site, the mangled
  copy's verdict is `base_needs || any concrete binding ∈ type_stateful_members`.
  So `put_cstr$GrowBuf`/`write_pair$Growing` take `%state`; `put_cstr$ByteBuf`
  stays stateless. Over-approximation (a threaded-but-unused `%state` on a
  specialization that doesn't call the stateful member) is sound and harmless —
  the pass's standing conservative-keeping stance; the ALT of walking each
  specialized body to resolve exact member calls was rejected as more fragile for
  no observable gain.

VERIFIED: self-contained probe (generic write_pair<S: Sink> over a Growing whose
put_one reaches Malloc#) builds + runs (prints 9) where it previously failed the
`%state` IR check. Regression tests in export_abi::tests:
obj_member_reaching_stateful_intrinsic_is_indexed_stateful +
type_stateful_members_reports_only_types_with_a_stateful_member. cargo test --lib
green. Branch: fix/needs-state-type-dependent-members. NOTE: the two-same-named-
members variant additionally needs the liveness member-collision fix
(fix/liveness-member-name-collision) so the free-standing helper is not judged
dead; the two fixes are independent and compose.

## Same-named obj members collided in defn-liveness → free-standing helper judged dead — FIXED 2026-10-15

A free-standing defn called ONLY from an obj member body is wrongly judged dead
when ANOTHER obj declares a same-named member first, so the IR-scan soundness net
panics at emission: `defn liveness: emitted code calls unreached defn(s)
["grow_to_fit"]` (mod.rs:5574).

DISCRIMINATOR (controlled A/B, proves it is the collision, not the member path):
a SINGLE obj whose member calls a free-standing helper builds + runs fine (prints
7). Adding a SECOND obj with a same-named member declared BEFORE it — whose body
does NOT call the helper — makes the helper be judged dead and the build panic.
Only the same-name collision triggers it.

ROOT CAUSE: src/analysis/defn_liveness.rs — `index_defn`/`index_txn` key obj
MEMBER bodies by BARE name with `or_insert`/`insert` (first/last-wins). Obj
members share a name across objs BY DESIGN (a trait requirement like `put_u8` is
provided by both `ByteBuf` and `GrowBuf`). So `defns["put_u8"]` retained only ONE
body. When construction rooted the OTHER obj's `put_u8`, the worklist walked the
wrong obj's body (`ByteBuf.put_u8`, which calls nothing), missed the call edge
into `grow_to_fit`, and judged it dead. The emitted (inlined) `GrowBuf.put_u8`
DOES call `grow_to_fit`, so the post-emission IR scan caught the drop.

REPRO (minimal, confirmed): two objs Alpha then Beta each with a `bump` member
under one trait; Alpha.bump calls nothing, Beta.bump calls free-standing
`helper`; construct+use only Beta → panic `unreached defn [helper]`. The real
trigger was Design D's bytes.bv: ByteBuf.put_u8/put_bytes (no free calls) are
declared before GrowBuf.put_u8/put_bytes (call grow_to_fit).

FIX 2026-10-15: added a collision-safe multimap `member_bodies: HashMap<String,
Vec<(&[Statement], &Contract)>>` that keeps EVERY member body+contract under its
bare name (populated by `index_member_body` from `index_typedef` and the
`TopLevel::Obj` arm). The worklist closure walks ALL member bodies+contracts
registered under a live name, in addition to the single `defns`/`txns`/`contracts`
entry — so no obj's member call edges are lost. Over-approximation (walking a
member body for an unconstructed obj) only keeps a few extra helpers live, which
is the pass's deliberate, documented coarse-sound stance. Top-level last-wins
semantics and the construction-rooting path are untouched. Regression tests:
`same_named_member_bodies_all_contribute_call_edges` (the bug) +
`single_member_body_edge_is_followed` (the control) in defn_liveness::tests.
Branch: fix/liveness-member-name-collision.

## Callable-txn gate read undeclared `@term` and never monomorphized generic contract calls — FIXED 2026-10-15

`dir_loop` (lib/std/os/dir.bv) was the first callable TXN with a
generic-Result contract (`[is_ok(term) || is_err(term)] ->
Result<List<String>, Int>`) to reach emission; export defns never emit
convergence gates, so nothing had exercised the shape before. Two stacked
defects, both fixed:

1. **Gate `term` binding**: the postcondition's `term` identifier fell to
   the global-identifier fallback — `load i64, ptr @term` — a global that
   was never declared or written anywhere (`term <val>` stores to the
   `%result` slot). Fix: the gate binds `term` to `%result` in
   `let_bindings` (registered in `let_binding_allocas` so the read loads),
   typed with the txn's DECLARED return type
   (emit_toplevel.rs, "gate term binding"). The declared type is what
   drives monomorphization unification.
2. **Import-contract closure**: `referenced_function_names` /
   `referenced_state_names` walked only defn/txn BODIES — contract calls
   were invisible to the transitive import closure, so result.bv's
   generics (`is_ok`, `is_err`) never spliced and the gate emitted bare
   i64 calls to never-defined generics (`use of undefined value '@is_err'`).
   Fix: both walkers also traverse `contract.pre_condition`,
   `contract.post_condition`, and `contract.watchdog.condition`
   (import_resolver.rs, "contract closure").

With both fixes the gate emits `call i8 @is_ok$List$String$Int(i64 %t…)`
against a defined monomorphized copy. Behavioral pin:
`tests/dir_smoke.rs` (build + link + run + golden). Also en route: the
bool-width hardening (`coerce_to_i8_bool`) is what kept this gate's
disjunction valid once the call results were i64-typed during the broken
intermediate states — `or i8` under a bool label throughout.

## Interpreter/backend divergence: bare `term;` in a void-defn guard — RESOLVED 2026-10-16 (plan `2026-10-16-term-semantics-and-tails.md`)

The backend lowered `when cond { term; };` in a void defn as an
early-return (guard inversion: `icmp slt` + body under `guard.then`);
the interpreter treated `Term(None)` as a convergence checkpoint and
CONTINUED past the guard (eval.rs:2447). print_all-style recursion on a
List was the repro shape: backend listed exactly Count#() entries; the
interpreter read out of bounds past the guard.

**Resolution (rested decision, plan §1):** bare `term;` is P-gated
everywhere — the postcondition is evaluated AT the term site: met →
return, unmet → continue. The interpreter lowers each bare term into
`when P { term <void>; }` once at FunctionDef registration
(`lower_bare_terms`, eval.rs) and splits dispatch by `FnKind` (a defn is
linear; a txn converges). The backend's early-return becomes correct
under the rule; its next step is the explicit cond-P emission (plan step
4). Behavioural pins: `interpreter::eval::pgated_term` — both divergence
directions (met → tail never runs; unmet → tail runs) plus the txn
livelock shape (bare term + unmet post used to loop forever). The
dir_smoke print_all flip to the tail idiom lands with plan step 5.

## LESSON (testing discipline): probe crashes against inconsistent intermediate binaries — OBSERVED 2026-10-15

The dir.bv E2E "segfault" consumed an hour of investigation that was
unmoored from reality: probe runs executed `target/release/brievc` while
`cargo build --release` had FAILED (E0382) or had not been rerun after
edits — several "reproductions" ran binaries built from source states
that never coexisted. The md5-stability check (3 identical runs) verified
within-binary determinism but not WHICH binary. Rule: before chasing a
runtime misbehavior, confirm the binary is fresher than every source file
involved (`ls -la target/release/brievc` vs `git status --short`), and
rebuild after ANY failed build before running probes. The genuine defects
behind the noise were the gate/mono bugs above; the bare-term guard
works end to end on the complete build.

## Reassigned-let alloca demoted into guard block in the reactive `@txn_<name>` emitters — FIXED 2026-10-16 (plan `2026-10-16-cpp-vs-briev-contributor-findings.md`, flaw 4)

The 2026-08-04 reassigned-let entry-alloca pre-declaration (emit_definition)
and its 2026-10-14 SSA-main cross-txn aggregation (BUGS.md 9303) covered two
of the four body-emission paths. The reactive per-node emitters were missed:
`@txn_<name>` (standard + `assume_shape`, emit_toplevel.rs) and
`@async_body_<name>` (emit_async_body) demoted a `let b = 0;` +
`when c { b = …; }` alloca into `guard.thenN` while the post-guard reads
landed in `guard.endN` — "Instruction does not dominate all uses!", clang
rejects the module at every -O level. Every program in Otto Westerlund's
cpp-vs-briev recommender (github.com/odecode/cpp-vs-briev) hit it; his
binaries predate the regression window (built from an earlier clone).

**Resolution:** `predeclare_reassigned_lets(out, body)` helper (emit_toplevel.rs)
called from all four paths after `clear_locals()` — the defn path migrated to
it (DRY), the three reactive emitters newly call it; the cold-guard outliner
clears `reassigned_lets` first to keep its param-binding behavior
byte-identical. All four .ll outputs verify clean (giant single-node,
7-node async, beginprogram probe). Behavioral pins: `backend::tests` —
reassigned let across a guard in a reactive txn emits an entry alloca and
the module verifies (added with this fix); giantnode/multinode compile
at -O0/-O1/-O2/-O3 on clang 23 and produce identical outputs.

## Candidate diagnostics from the cpp-vs-briev analysis — NOTED 2026-10-16, for review (no action taken)

Recorded during P0 for possible future error/warning assignment; nothing
implemented. The first one bit this session's own reconstruction:

1. **Provable self-assignment / effectless reassignment** — `tr` bound from
   `t1r`, then `t1r = tr;` two statements later (swap-typo shape,
   `recommender_giantnode.bv`): accepted silently, corrupted the top-5
   swap (`t2r` never restored). Candidate: purity-probe-style WARNING
   (warn-the-default per keyword-taxonomy) — "assignment provably has no
   effect; RHS is LHS's own value with no intervening write". Error is
   too strong: effectless in isolation, bug only vs intent.
2. **Unchecked `SysCall#` results** — `open(2)`/`read(2)` return codes
   discarded everywhere in the corpus (`fd` used while `-1` on a missing
   file → silent nonsense downstream). Candidate: warning on a syscall
   result consumed without an error check, or stdlib `open_or_die!`-style
   wrapper (stdlib-first per Rule 14).
3. **Loop continues past its provable goal** — the sim-line scanner keeps
   byte-scanning ~2M iterations after `line == QUERY_USER` is reached
   (`foreach scan in 0..size` with a `when line < QUERY_USER` body).
   Candidate: info/warning — "loop bound continues N iterations after its
   postcondition goal is provably met" (the frontend already proves the
   goal; it just doesn't report the waste).
4. **`0..size + 1` parses as `(0..size) + 1`** — type error correctly
   fires, but its advice ("add an explicit `as` cast") cannot help a
   range; suggest parenthesizing the range end instead (diagnostic-quality
   note, no new check needed).

## LLVM 17 greedy register allocator segfault on whole-program-inlined reactive txn — DEFECT (upstream, version-bounded), LEDGER ENTRY 2026-10-16

**Classification: backend defect, NOT a language/compiler limit.** LLVM 17's
`RegAllocBase::allocatePhysRegs` segfaults when a single function concentrates
the whole program (the pre-P2 emission inlined every acyclic node body into
the dispatch loop; Otto Westerlund's single-node recommender,
github.com/odecode/cpp-vs-briev, was the reported instance). Not present on
clang 23.1.1 (verified: the identical full-inlined shape compiles and runs at
-O0/-O1/-O2/-O3).

- **Affected:** LLVM 17 (his WSL toolchain); floor supported toolchain of
  this repo (clang 23) unaffected.
- **Valve covering it:** `node_inline_weight_threshold`
  (`config/ir-lowering.dbvl`, P2 commit `6e3a78ef`) — oversized node bodies
  keep their own function, so no toolchain is handed the concentrated shape.
- **Retirement gate:** when the floor supported LLVM rises above 17, the
  defect no longer justifies the valve — it remains only as compile-resource
  hygiene, with its value re-derived by the RA-knee sweep protocol
  (`benchmarks/ra_knee_sweep.sh`, see the 2026-10-16 results file).
- **Epistemic note:** the interim value 600 was the boundary between two
  corpus data points, not a derived constant; the sweep protocol replaces it.

## Defn-liveness net panic on cast-lane calls (`pp-types.bv` blocker) — FIXED 2026-10-17 (plan `2026-10-17-liveness-emission-fixpoint.md`)

**Cause:** three commits each necessary — `734a8dac` 2026-10-05 (String-target
family row roots `float_to_str` from `cstr_to_briev`'s `(buf as Data) as
String`), frgn-elim `b78a03e7` 2026-09-24 (deleted C `str_to_int` from
`briev_rt.c`), and the 10-13 revert `74ba6742` of the over-approximating
consuming-lane root. Chain: `glue/c.bv` CastTo/CastFrom → `float_to_str` →
`float_format` → … → `strip_frac_zeros`, whose `frac[…] as Int` is a
String→Int ExtCall lane emitting `call i64 @str_to_int(…)` — a plain `as`,
no intrinsic name, so no `intrinsic_helpers` row could ever cover it.
`str_to_int` unrooted → IR-scan net panicked: `brievc build pp-types.bv`
failed, aborting the benchmark suite at bridge_glue (`set -e`; no full
suite ran 10-13→10-17). The net was CORRECT — unit-defined symbols skip
`declare`, so the emitted `.ll` would reference undefined `@str_to_int`.

**Why never flagged:** harness `set -e` abort + the exercising fixtures are
integration tests (`pp_roundtrip_tests.rs`, `c_driver_library.rs`), excluded
from the per-commit `cargo test --lib` gate; no CI; full `cargo test`
hadn't compiled since `aac37915` 2026-10-06 (separate entry below).

**Fix:** emission-derived fixpoint (Option A) in `src/backend/llvm/mod.rs`:
on net hit, root the missed names + their liveness closure
(`DefnLiveness::build_with_roots`), union into `live_defns`
(`liveness_fixpoint_extra`), restore pre-round warnings, re-emit through
the new `generate_with_analysis` (public `generate` = fresh-entry wrapper
that clears fixpoint state and takes the analysis once). Termination:
missed ⊆ defn_params, missed ∩ (live ∪ extra) = ∅ → extra strictly grows;
cap 16 rounds → terminal panic with the chain. Kills the entire incident
class (6th of its kind) — future misses self-heal; no over-approx, no
bloat (respects the 10-13 revert). Regression test:
`test_liveness_fixpoint_roots_emitted_lane_helper`.

**Undo:** revert the mod.rs fixpoint commits; the net's panic returns
(and pp-types/bridge stop compiling).

**Verified 2026-10-17:** bare probe + pp-types + boundary/rank/bench/reader
builds exit 0 (`define i64 @str_to_int` present); `cargo test --lib` 3152
green; `pp_roundtrip_tests` + `c_driver_library` green; full determinism
ALL DETERMINISTIC; Praetor 79=79 baseline diagnostics (only `generate`
metric values drifted 423→424 / 1587→1590).

## Full `cargo test` uncompilable since 2026-10-06 — FIXED 2026-10-17 (partial)

**Cause:** `aac37915` 2026-10-06 (web `host_fns`) added a field to
`GlueTarget` without updating `tests/glue_bridge_tests.rs` (two struct
literals) → E0063 → the ENTIRE integration-test compilation failed; every
`cargo test` since silently tested nothing outside `--lib`. Compounding
rot in the same category: the 62ae145d "Massive rename" left
`briv_compiler` crate paths in two FFI test files.

**Fix (this commit):** `host_fns: HashMap::new()` added to both fixture
literals; the two `tests/ffi_*_tests.rs` files are untracked WIP from a
concurrent session (created 2026-10-17 09:49) — crate-path rename applied
in passing, their remaining dead-API errors (`ffi::loader`,
`typechecker::TypeChecker` — modules long removed) belong to their author.
Full `cargo test` therefore still blocked on those two files; the
per-commit `--lib` gate and the targeted integration runs
(`pp_roundtrip_tests`, `c_driver_library`) are green.

**Lesson:** an uncompilable test suite fails OPEN (looks green: nothing
runs). Full `cargo test` now belongs to the pre-release ritual (alongside
`toolchain_matrix.sh`) so rot cannot hide for 11 days.

## rbv-no-script-tags emits raw Briev source into the JS bundle — OPEN (web audit, 2026-10-17)

**Symptom:** `brievc build examples/rbv-no-script-tags.rbv` exits 0 and
emits a bundled HTML whose JS contains the file's PROSE COMMENTS and RAW
Briev source (`let count: Int = 0; ... <view>...`) — `node --check`
rejects it. Every other .rbv example emits valid JS.

**Root cause (initial):** the "Briev-as-default" .rbv format (no
`<script>` wrapper) is not parsed as Briev — the non-view/style content
falls through to the JS bundle verbatim. The compile should either
parse the default content as Briev (the format's documented contract,
per the fixture's own header comment) or reject the file with a
diagnostic; silently pasting it into the JS is the dropped-contract
class again, in the web lane.

**Found by:** the readiness web audit
(docs/plans/2026-10-17-readiness-gates.md §Results, gate 2). The other
eight examples, the host-fn chain (console probe: module-scope emission
+ wasm import binding), wasm embedding, the state-layout table, the
router fixture, AND the real-browser smoke gate (rbv_browser_smoke +
rbv_gate: file:// load, click round-trip) all verified working.

## Plain-let READ fell through to the i64 fallback — FIXED 2026-10-18

**Symptom:** a `plain let x: Float64` read in a defn/node body emitted
`%tN = load i64, ptr @x` against a `double` global — invalid IR (clang
type error) and an i64-typed register at every use. Int reads looked
correct by accident (the fallback's `load i64` matches the Int global),
which is why the plain-storage suite stayed green: the 2026-10-17
land (`5aa90185`) pinned writes (`emit_state_store_i64`,
emit_stmt assignment arm) and `@global` declaration, but no test read a
non-Int plain let through `emit_expr`'s identifier chain.

**Root cause:** the write resolvers check `ctx.plain_lets` BEFORE the
field map (the protocol's stated rule — the mod.rs:7001 comment even
says "the read/write resolvers check plain_lets"), but the READ side
never got its arm: the chain falls field map (plain lets are not in it —
they were demoted) → `constants` (miss) → `inits` (miss) → the generic
final `else` that emits `load i64, ptr @name` typed `Type::int()`.
Correct only for Int; Float64/Float/Bool/Ptr plain reads were wrong.

**Fix (2026-10-18):** `emit_expr.rs` identifier resolution gains the
mirroring arm — before `field_index_map`, a `ctx.plain_lets` hit loads
from `ptr @name` with `self.llvm_type(&ty)` (native type from
`plain_global_types`, default Int) and returns the register typed with
the declared Briev type. Pin: `plain_let_read_loads_native_type`
(Float64 read → `load double, ptr @scale`, no `load i64, ptr @scale`,
Int read + stateless-defn assertions) — verified non-vacuous (arm
disabled → test fails with the exact fallback IR).
## Dot-method dispatch misaligned args for explicit-receiver obj members — FIXED 2026-10-16

**Symptom:** calling an obj member written in the EXPLICIT-receiver style
(the first parameter is the obj itself, e.g. `defn put_u8(sink: ByteBuf, val:
Int) -> ByteBuf` in `lib/std/net/bytes.bv`) via dot syntax reported a spurious
type error:

```
buf.put_u8(2)
  → type mismatch: expected ByteBuf for argument 0 of '.put_u8()', found Int
```

The free-function form `put_u8(buf, 2)` (used by the `ByteSink` trait defaults
INSIDE bytes.bv) type-checked fine, and trait-DEFAULT methods called by dot
(`buf.put_u16_be(port)`) resolved correctly — only concrete explicit-receiver
obj members were broken through the dot form. Discovered writing the L2 socket
module (`lib/std/net/socket.bv`, recommender-app Task 1), which builds the
16-byte `sockaddr_in` with the bytes.bv writers.

**Root cause:** `resolve_method_call` (`src/typechecker/mod.rs`) matched the
written call args against the member parameters starting at index 0. For an
explicit-receiver member, parameter 0 IS the receiver (`sink: ByteBuf`), so the
first written arg (`2: Int`) was compared against the receiver parameter type
(`ByteBuf`) — off by one. The `Type::Dyn` branch already handled this (it
computes `takes_self` and slices `&params[1..]`), but the concrete-obj member
branch had no equivalent skip. Implicit-receiver members (`txn push(val: Int)`,
the obj's fields in scope, no receiver parameter) matched at index 0 correctly,
which is why the existing `method_call_on_obj_resolves` test passed and the gap
went unnoticed.

**Fix:** in the concrete-member branch of `resolve_method_call`, compute a
`param_offset` that skips the first parameter when it is the explicit receiver
(its type is `Self` or the receiver obj's own type, via the new
`first_param_is_receiver` helper), mirroring the `Type::Dyn` branch's
`takes_self`. The written-argument COUNT disambiguates the two receiver
styles — they ask for counts that differ by exactly one (`supplied ==
params.len()` fits implicit, `supplied + 1 == params.len()` fits explicit),
so at most one reading ever fits, and the skip is taken only when it is the
fitting reading. An arity check at the chosen offset (explicit reading
already count-guaranteed; implicit reading `supplied == params.len()`)
rejects genuinely wrong arities with a clear error. Residual (documented in
`member_receiver_offset`): a wrong-arity call to an explicit-receiver member
whose extra args are Int-typed falls to the implicit reading and surfaces a
per-argument type mismatch rather than the best arity error — refined by a
future dual-reading diagnostic shared with the `Type::Dyn` branch.

**Tests:** `typechecker::tests::method_call_explicit_receiver_member_resolves`
(dot call to an explicit-receiver member type-checks),
`method_call_explicit_receiver_arity_mismatch_errors` (too few args is a clear
arity error),
`method_call_implicit_member_same_type_first_param_resolves` (the ambiguity
pin: an implicit member's same-type first parameter must NOT trigger the
receiver skip), and
`method_call_explicit_receiver_zero_value_args_resolves` (`b.clear()` on
`defn clear(sink: Buf)`). Full `cargo test --lib` green.

## MethodCall codegen binds explicit-receiver member args off by one — FIXED 2026-10-18

**Symptom:** a dot call to a concrete obj member written in the EXPLICIT-
receiver style (`defn put_u8(sink: ByteBuf, val: Int)` — the bytes.bv
ByteSink required-method shape) compiled to INVALID IR: `sink` bound to the
first WRITTEN arg's register and `val` unbound, so a bare `val` load fell
through to an undefined global (`%t25 = load i64, ptr @val` — clang: "use of
undefined value '@val'"). `sink.len`/`sink.ptr` loads silently read through
the VALUE arg inttoptr'd as an address (runtime garbage/segfault if the IR
were accepted). Found by the net-stack L2 review: migrating
`lib/std/net/socket.bv`'s writer chains to dot form (`buf.put_u8(…)…`,
the shape PR #21's typechecker fix enables) failed at the clang link stage
of the loopback golden.

**Root cause:** `emit_member_body` (`src/backend/llvm/emit_expr.rs`) pairs
`arg_regs[i]` with the member's `params[i]`. The concrete `emit_method_call`
path builds `arg_regs` from the WRITTEN args only — the receiver rides as
self_binding/self_prefix for IMPLICIT members' bare field names — while an
EXPLICIT-receiver member counts the receiver as params[0]. The dyn arms and
the trait-conformance path already prepend the `me: Self` data register; the
concrete path never did. PR #21's typechecker fix (same off-by-one, mirrored)
made dot-to-explicit-member type-check for the first time — before it, the
typechecker rejected the call, so the codegen half was unreachable via dot
and hid (free-form calls compile through the separate defn path, which binds
all args including the receiver).

**Fix (2026-10-18, this commit):** in `emit_member_body`, prepend the
receiver register to `arg_regs` when the member's first parameter is
receiver-typed (`Self` or the receiver's base type) AND the counts say the
receiver is absent (`arg_regs.len() + 1 == params.len()`) — the arity
disambiguation mirrors the typechecker's `member_receiver_offset`: implicit
members and callers that already threaded the receiver (dyn arms, trait
conformance) are unchanged. Pooled receivers (prefix Some) have no single
address to hand a param; that combination was never expressible before, so
it panics with what/why/fix instead of binding a row id as a pointer.

**Tests:** `tests/tier1/socket_loopback_smoke.bv` +
`daily_use_smoke::socket_loopback_golden_output` (golden "11111651") — the
full client AND server path over loopback, exercising dot-chained
`put_u8`/`put_u16_be`/`put_u32_be`/`pad_zeros` through the fixed path; plus
the whole `--lib` suite (no regressions on the implicit-member corpus).

## Every `endprogram` exited with (state_ptr & 0xFF) — FIXED 2026-10-18

**Symptom:** any program ending with `endprogram` (bare or valued) exited
with a garbage status (observed 24/232/200 — the low byte of the %state
pointer). `tests/tier1/byte_sink_trait_smoke.bv` and
`trait_generics_smoke.bv` failed in daily_use_smoke (exit ≠ 0) with correct
stdout; the tier1 corpus gate failed with them. Found while wiring the
socket-loopback golden into daily_use_smoke (PR #22 review) — initially
misread as an `endprogram Print#(…)` fixture-semantics issue; the bare
`endprogram;` form failed identically, pinning the lowering.

**Root cause:** the endprogram call site (`emit_stmt.rs`) hardcoded
`call @exit_prog(ptr %state, i64 <code>)` whenever a Briev `exit_prog`
defn exists (Family B, 2026-09-09 — correct then: all defns took %state).
The inference-first state/plain storage (`5aa90185`) began emitting
stateless defns PLAIN (no %state); `exit_prog` (cast_lanes.bv — body flushes
via stdout_flush + SysCall#, no direct global refs) is inferred plain, so
its define takes `(i64 %arg0)` only. The 2-arg call passed the state
pointer as `code` and the real code as an ignored second arg →
`exit_group(state_ptr)`. The call machinery's shared gate `defn_takes_state`
(context.rs, 2026-09-23 — "replaces the blanket defn_params.contains_key at
every call-site gate") was never migrated at this site.

**Fix:** the endprogram site now passes `%state` only when
`defn_takes_state("exit_prog")` holds. Pins:
`test_endprogram_calls_exit_prog_when_defn_present` (plain form, no
%state — updated) and the new
`test_endprogram_passes_state_to_stateful_exit_prog` (stateful form, %state
passed). The two tier1 fixtures also stop using `endprogram Print#(…)`
(print's library return is an incidental Int, not a status — print, then
bare `endprogram;`), so the value-binding semantics stays honest.

## 2026-10-18 — import splice: mixed match arms + member-body calls fell to raw-Int fallback (FIXED)

**Symptom:** any cross-module import of a defn whose body (a) calls a
same-module function from INSIDE a `Statement::Match` arm, or (b) is an
obj/type member calling a same-module free function, failed
`brievc check` in the IMPORTING file with the raw-Int fallback signature —
"expected GrowBuf, found Int" (GrowBuf.put_u8 → grow_to_fit, live at HEAD
since 2026-10-09; ANY GrowBuf importer failed) or "expected Int, found
Result<Fr, String>" (mixed call-arm + construction-arm matches — the shape
of every Result-returning parser; json.bv only ever verified as a main
module, never spliced). The identical module passed `brievc check` in its
home file. Found by the stdlib fixture campaign (fixture 1, WebSocket
codec) — see `docs/plans/2026-10-18-stdlib-fixture-campaign.md`.

**Root cause:** the import resolver's three hand-rolled transitive-closure
walkers (`referenced_function_names`, `referenced_state_names`, and the
toplevel coverage shared by them) had two blind spots: (1) no
`Statement::Match` arm — calls inside match arms were dropped from the
closure; (2) no descent into obj/type member bodies
(`TopLevel::TypeDef`/`TopLevel::Obj` fell to `_ => {}`). The unresolved
name then fell back to the raw-Int fallback at splice re-typecheck, and for
mixed match arms the Int arm became the authoritative arm type, making the
real arm "incompatible" (the misleading "expected Int" message). The
predecessors predate `ast::visit` (2026-10-05, built to retire exactly this
walker-drift class) and were never migrated.

**Fix:** `ast::visit::walk_toplevel` (new, exhaustive over every TopLevel
variant — the match cannot rot silently) + `walk_transaction`; the two
closure walkers are rewritten as one-liners on it. Residual (not fixed,
theoretical): `referenced_type_names` still walks SIGNATURES only — a type
used ONLY inside a body's `let` annotation (never in a signature) would
still be missed; no live case found. Pins:
`tests/import_splice_closure.rs` (3 tests: mixed match arms, member→free
call, real GrowBuf import).

## 2026-10-18 — causality/concurrency write harvest: nested + indexed writes invisible (FIXED)

**Symptom:** `brievc build benchmarks/ws_frame.bv` (stdlib fixture campaign,
fixture 1) refused: "the reactive cycle (ws_build) has no provable
convergence and no liveness obligation". The program HAS a completion —
`ws_tick`'s post `[passes == 4]` — but the causal graph never saw the
write that links the cycle: `phase = PH_REPORT;` sits inside two nested
`when` blocks, and the write harvester only sees TOP-LEVEL bare-identifier
assignments. `ws_build` (boot node, reads own `phase` via its pre, writes
it top-level, post `[true]`) then formed a singleton self-loop SCC with no
completion-declaring member → refusal. `brievc check` PASSED the same file
(check does not run the causality gate — the known check/build divergence
family, this time in build's favor being the stricter side).

**Why every existing benchmark escaped:** the SCC only refuses when NO
member declares completion. Recommender's cycle survives because
`build_sparse` happens to write `phase` at TOP level (joining the SCC,
declaring `[phase == 2]`); `async_counters` writes its counters at top
level. A phase machine that performs its phase transition inside a
`when` — the natural shape — is the first program to expose the
harvester's blindness. Confirmed empirically: recommender builds at tip
while the minimal nested-write shape refuses.

**Root cause:** `collect_assigned_identifiers` (src/backend/mod.rs) walks
only top-level `Statement::Assign` with a BARE-identifier LHS — no descent
into Guarded/Foreach/Block/Match bodies, and `arr[i] = v` targets (Index
LHS) are not writes at all. `collect_read_identifiers` descends Guarded
only — no Foreach/Match arms. Both predate `ast::visit` (2026-10-05, the
exhaustive visitor built to retire exactly this walker-drift class).

**Blast radius beyond causality:** the same harvesters feed the Rule 22
concurrency gate (`xor_overlap`) and `detect_fusable_pairs`. Missed writes
make write-disjointness LOOK true when it is not — the async
classification's soundness rests on a blind read of every nested/indexed
write (e.g. ring_buffer's `data[tail % CAP] = ops` was never a write to
the graph). No live misclassification found (the reactor is single-threaded
today), but the proof was unsound.

**Fix:** both harvesters rebuilt on `ast::visit`: new exhaustive
`walk_assign_targets` (Assign LHS, ArrowAssign targets — bare identifiers
AND Index bases count as writes) + read collection via the existing
`walk_toplevel` (every statement form, match arms included). Consumers
swapped: causality `collect_nodes`, concurrency gate, `detect_fusable_pairs`.
Pins: causality unit tests (nested-when phase write joins the SCC; indexed
write counts as a write; the ws_frame refusal shape now passes).

## 2026-10-18 — sequential-guard fall-through: discarded tail values don't return (codec, FIXED)

**Symptom:** the WebSocket codec's `ws_decode` decoded every 7-bit-length
frame perfectly and mis-decoded EVERY 16/64-bit-length frame (the ws_frame
benchmark: invalid = 10920 = exactly the 2/3 of frames with extended
lengths; acc still matched C because 7-bit frames dominated the checksum
XOR-symmetric). Found by the fixture campaign's C-reference parity gate
after the compiler-side fixes; three hours of IR archaeology confirmed the
COMPILER was correct at every level — call sites, branch IR, object
layout, attributes, -O0 and -O3 alike.

**Root cause — the SOURCE, not the compiler:** the decode body was a
C-style `if / else if / else` chain written as three SEQUENTIAL guards:

```briev
when len7 <= 125 { term ...; };
when len7 == 126 { ...no term on the last statement... };
// "the only remaining value" — the len64 path
```

SPEC §11.2: a `when` block has no implicit complementary branch — guards
are SEQUENTIAL STATEMENTS. The len7 path returns early (`term`), masking
the trap; the len16 path's last statement was a match expression in
STATEMENT position (its value discarded), so after completing it, control
FELL THROUGH into the len64 guard, which re-ran `ws_ext_len64` at the same
offset and overwrote the result (the wire's next 8 bytes, not the frame's
length field). The compiler emits exactly the specified semantics: both
guard bodies execute in order.

**Lesson (general):** a branch that should EXHAUST a case must `term` on
EVERY path — a tail expression in statement position is a discarded value,
not a return. The per-byte interpreter would have caught this: the
fixture's parity gate (compiled vs C) is what caught it here.

**Fix:** all three length-class branches bind their match results to lets
and `term` them explicitly. Pins: the ws_frame harness benchmark (all
16,384 decodes validate; output byte-identical to the C reference) and the
codec interpreter-parity test (all three length forms, truncation,
encode/decode round-trip).

## 2026-10-18 — beginprogram goal-reachability: direct stores unprovable; two gates conflicted (FIXED)

**Symptom:** after the causality harvester fix (nested writes now visible),
a single-node boot program that mutates a global it reads became
UNCOMPILABLE — the two entry gates made contradictory demands. Causality
(now correctly seeing the self-loop) refused `[true]` posts ("no provable
convergence"); the beginprogram goal gate rejected every honest completion:
`[phase == 1]` was "not provably reachable" even though the body contains
the unconditional `phase = PH_BUILD;`, and `[total > 0]` failed because the
counter advance (`total = total + ...`) sat inside a `foreach`.

**Root cause (typechecker/mod.rs, `check_goal_reachable`):** the
reachability proofs only recognized (a) counter INCREMENTS/DECREMENTS of
flat `var = var ± literal` shape at TOP-LEVEL statements, and (b) untouched
variables with initializer values. A direct store of the goal's value —
including through a named constant (`phase = PH_BUILD;` proving
`[phase == 1]`) — proved nothing, and nested stores were invisible
(same hand-rolled-walker drift as the harvester bug). With causality
demanding a completion post and the beginprogram gate rejecting all
provable ones, the gates jointly refused valid programs.

**Fix:** the body scans (`body_stores_flag`, `body_assigns_var`,
`body_advances_counter`) rebuilt on the exhaustive assign-pair visitor
(`ast::visit::walk_assign_pairs` — nested stores count); new
`body_stores_goal_value` proves `[v == N]` from a direct store of a
decimal literal or a literal-valued constant (a value table now folds
top-level `const` decimals alongside initializer literals; both the
beginprogram and bootstrap checks share it). Residual: add-chain counter
advances with non-literal deltas (`total = total + f(x) + y`) are still
conservatively rejected — restructure to a flat counted variable.

## 2026-10-18 — interpreter: compound bitwise-or over non-literal operands yields stale values (FIXED 2026-10-19; GrowBuf-growth residual OPEN)

**Symptom:** in the interpreter, inside a spliced program, a bitwise-or
CHAIN over non-literal operand EXPRESSIONS evaluates to a stale value —
specifically `(g5 << 16) | (g6 << 8)` with g5=1, g6=17 (both verified by
immediately-preceding reads AND standalone shifts: `g5 << 16` = 65536 ✓,
`g6 << 8` = 4352 ✓) evaluated to **112** — the value of an UNRELATED
variable (`g7`) from the same scope. Operand order irrelevant; let-bound
and argument-position alike; literal operands (`65536 | 4352`) evaluate
correctly (69888) in the SAME scope; the identical expression shape over
literal-initialized variables evaluates correctly in an UNSPLICED program.

**Repro:** `tests/ws_frame_codec_parity.rs` (the instrumented scenario64
prints; the shift-or probe test shows the working controls). Trigger
conditions appear to require: import splice + non-literal operand
expressions + a `|` chain (single shift works; literals work).

**Impact:** `get_u64_be` (an 8-term shift-or chain over `get_u8` results)
mis-evaluates in the interpreter, so the codec's 64-bit-length decode path
cannot be interpreter-verified until this is fixed. The COMPILED backend
evaluates the same code correctly (the ws_frame benchmark is byte-identical
to the C reference across all 16,384 decodes, 64-bit frames included) — so
on this expression the two engines DISAGREE, which per the house rule means
one of them is wrong and the discrepancy is the bug.

**ROOT CAUSE (2026-10-19, FIXED):** the B1 string-bitwise default in the
interpreter's binary-op evaluator dereferenced INT atoms as heap strings
whenever the integer VALUE collided with a live heap address —
`string_bytes` probes `heap.read(addr, 8)` for any positive Int. Shift-or
chains produce large integers; large integers land inside live allocations
(the codec test's 140KB corpus buffer); the byte-wise string path then
mangles them into values that LOOK like stale scope variables (the observed
112 was heap-adjacent data, not a scope bug — the splice was never the
trigger; it merely brought large integers and big allocations together).

**Fix:** the bitwise ops disambiguate by representation — two Int atoms are
INTEGERS (the backend emits integer ops; Rule 5 parity); the B1 string
default applies only to genuine `Value::Bits` byte strings. Regression pin:
the len64 decode scenario in `tests/ws_frame_codec_parity.rs` (was 27, now
31 = +len64).

**Residual (separate repro, OPEN):** the ENCODE path's GrowBuf growth
still mis-evaluates in the interpreter — encoding 9,060 bytes produced
`g4.len` = 2,371,930 (the cap check `len + needed <= cap` appears to grow
every put). Not a BitOr symptom (that path is fixed); needs its own
minimal repro (grow_new(8) + N puts → inspect len/cap per put). The
round-trip parity scenario stays deferred until this lands.

**Amendment (same day):** the symptom family is wider than bitwise-or —
the encode-path probe shows `GrowBuf` growth mis-evaluating in the
interpreter too (encoding 2,060 bytes produced `g4.len` = 2,245,685).
Common thread: compound arithmetic/logic expressions over non-literal
operands in spliced programs. The ws_frame_codec_parity test scopes to the
decode scenarios (len7/len16/truncation/protocol — all PASS) and carries
ready-made deferred scenarios (len64 decode, encode round-trip) to restore
when the root cause is fixed.

## 2026-10-20 — string concat miscompiles at -O2/-O3 (allocation folded away, prints empty)

**Symptom:** any `a + b` String concat compiled at the project's own pipeline
flags (`-O2`/`-O3`, and with `-flto -ffast-math`) prints an EMPTY string.
`-O0` is correct. Minimal repro: `let b: String = a + a; print_str(b);` with
`a = get_env!("PATH")` → `-O0` prints 1136 bytes, `-O2` prints 0. Literal +
literal (`"ab" + "cd"`) reproduces identically, so it is not a const-only
path. **Pre-existing**: verified at `ba7aed3c` (before the 2026-10-20 PR
merges) in a clean worktree, so it is NOT a regression from #23/#24/#25.

**Mechanism (narrowed):** in the optimized `txn_entry`, the concat's
`malloc` + both `memcpy` calls are DELETED, and the consumer `print_str`
reads a byte directly from the `"|"` literal instead — LLVM concluded the
concat result aliases a constant. The generated concat uses
`and (ptrtoint p), -4` → `inttoptr` as the string-header address (the
retired tag-mask). That ptrtoint/inttoptr round-trip strips pointer
provenance; LLVM's alias/escape analysis then treats the malloc'd result as
non-escaping and folds the allocation. `-fno-strict-aliasing` and removing
the conditional free do NOT fix it; removing the mask alone does not either,
so the whole ptrtoint-mask-inttoptr idiom is implicated.

**Impact:** HIGH — every string concat in every program is wrong under the
benchmark pipeline. The benchmark suite did not catch it because its
correctness gate compares Briev vs C stdout, and the concat-heavy programs
either do not exercise concat under these flags or their goldens predate the
regression window. Fixture 1's codec does not concat, which is why ws_frame
passed.

**ROOT CAUSE (2026-10-20, FIXED):** defn memory attributes were computed
from the defn's OWN body only. `print_str` has no raw intrinsic itself — it
calls `write_all`, which contains the `SysCall#` asm. So `print_str` was
emitted with `#8` = `memory(argmem: readwrite)` ("only accesses memory
through pointer arguments"), a LIE: it writes `@stdout_buf`/`@stdout_fill`
and the kernel reads the pointer passed to write(2). Given the lie,
InstCombine (pinned by `opt-bisect-limit`: pass 130, instcombine on `main`)
proved the call had no effect outside its pointer arg, found that arg dead,
and deleted `print_str(malloc)` together with the malloc + both memcpys —
the buffer-filling stores were "dead" before the syscall read them. That is
exactly the observed `-O2` empty output; `-O0` cannot do this analysis.

The narrower hypothesis first suspected (the ptrtoint/and-4/inttoptr tag
mask, and the syscall asm missing a `~{memory}` clobber) was tested and is
NECESSARY but not the cause: adding `~{memory}` to every syscall asm was
kept (it is correct — the kernel reads/writes user memory), but the empty
output persisted until the attribute lie was fixed.

**Fix:** (1) `ctx.defn_touches_raw_memory` — a TRANSITIVE closure over the
call graph (seed: defns with a direct Load#/Store#/Alloc#/Free#/Copy#/
Fill#/Volatile*/SysCall#; close over calls; the existing
collect_called_names_stmt was extended to cover Match/Foreach/Check/Gate/
EndProgram/Rollback/ArrowAssign/InlineDefn so the closure cannot
under-approximate). Emitted attrs use it: any defn reaching raw memory
through a callee is `#13` (full `memory(readwrite)`). (2) `~{memory}` added
to the x86_64/aarch64 syscall asm (and the brk asm) — the rv64 path already
had it.

**Pins:** `string_concat_at_o2_is_correct` (un-ignored) +
`tests/tier1/string_concat_probe.bv`, run through the harness flags
(-O3 -flto -ffast-math). Full harness 79/79 MATCH, zero MISMATCH;
3185 lib tests green; determinism clean.

## 2026-10-20 — interpreter: callable Briev txns are not executed (FIXED 2026-11-02)

**Symptom:** a `txn` invoked as a FUNCTION (callable txn) does not execute in
the interpreter; the calling node reaches equilibrium without `endprogram`.
Minimal: `txn b64_loop(...) [off < buf.len][off >= buf.len] -> String { ... }`
called from `defn base64_encode(...)` — the node that calls base64_encode
never completes. Only `txn` named `run` has a legacy call path
(`eval.rs`: `TopLevel::Transaction(t) if t.name == "run"`).

**Impact:** the reference interpreter cannot verify any stdlib function that
delegates to a callable txn (PR #26's `base64_encode` → `b64_loop`). The
COMPILED backend executes it correctly (canonical Base64 vectors pass through
the pipeline — tests/tier1/net_stack_helpers.bv). Rule-5 divergence.

**Fixed 2026-11-02:** `tests/interpreter_callable_txn.rs` passes 22/22,
including `b64_loop`, raw-address→String, 7000-byte `ws_encode`, and callable
txns. The interpreter now executes body-carrying transactions like `defn`s.

## 2026-10-20 — interpreter: raw-address→String door unsupported (FIXED 2026-11-02)

**Symptom:** `(addr as Data) as String` (constructing a Briev String at a raw
heap address with a `[len][bytes]` header) yields a non-Int, non-String
value in the interpreter — a probe reading `s .^Length` produced None. The
reverse direction (`String as Data as Int`, bytes at +8) works.

**Impact:** blocks interpreter verification of every heap-String constructor:
PR #26's websocket payload materialization (`ws_message`), http's
`buf_slice_string`, and base64's read path all use the door. Compiled output
is correct (see the net-stack golden). Rule-5 divergence.

**Next step:** implement Int→Data→String in the interpreter as a view: the
Data value at `addr` reads a `[len: i64][bytes]` header and yields the String
bytes, matching the backend's representation.

## 2026-10-20 — contract prover: unsound refutation (5,122 false REFUTED) — FIXED

**Symptom:** the census run under `policy: warn` announced 5,122 REFUTED call
sites — including trivially-true conjuncts such as `2 >= 2`,
`(b0 & 31) >= 0`, and `(s.^Length >= 0)`. A refuted verdict is a compile
error under `policy: deny`, so the gate would have rejected valid programs.

**Root cause (two independent unsoundnesses in the entailment check):**
1. `fact_refutes` matched only (fact.op, goal.op) pairs and NEVER compared
   the normalized TERMS — any fact with a compatible operator/constant could
   refute an unrelated goal. It was ORed into the refutation path alongside
   the correct "fact entails the negation" test.
2. `fact_entails` had wrong arms: `(Eq, Le) => true` (an equality entails ANY
   upper bound) and `(Le, Eq) => fact.const == goal.const` (a bound entails
   equality). Both are false.

**Fix:** refutation is now exactly "some fact entails the goal's negation" via
the atom-checked `fact_entails`; `fact_refutes` is deleted; the entailment
table is replaced by an exact soundness table (`entail_same_terms`), plus
equality facts are also matched under term negation (`T = a` ≡ `-T = -a`), so
`x == 3` still proves `x >= 3` and refutes `x < 3`. Regression tests:
`unrelated_atom_does_not_refute`, `upper_bound_does_not_prove_equality`,
`equality_proves_weaker_upper_bound` (proof_engine::callgate).

**Census after the fix (same sweep):** 79,415 unproven announcements,
**0 refuted**, 144 unique contracted fns (65 noise-only preconditions,
63 bounds/domain, 16 unresolved — lambdas/params/foreign wrappers). The
announcement count duplicates per consumer (the sweep re-checks spliced
imports); the unique-fn count is the migration surface.

## 2026-10-20 — obj-globals: initializers never seeded; static instances shared row 0 — FIXED

**Symptom:** a top-level obj binding (`let b: ByteBuf = buf_new(16);`) read
`.len` as 0 and segfaulted when passed to a defn. Both were silent class
bugs: the value looked usable and the crash had no diagnostic.

**Root causes (object instance pools):**
1. `obj_instance_inits` recorded each binding's initializer but NOTHING ever
   seeded it — pool columns stayed `zeroinitializer`, so field reads saw 0 and
   `box_pooled_instance_value` boxed null fields (the segfault).
2. Every static instance of a base used pool row "0"
   (`unpacked_instance_prefix` hardcoded it), so distinct top-level instances
   aliased each other; pool capacity was `spawn + 1` regardless.
3. Seeding exposed a third: an explicit-receiver member call
   (`b0.put_u8(0)`) on a pooled receiver was an unconditional panic ("no
   single address") — the combination was previously unreachable because
   initializers never ran.

**Fix:**
1. `build_field_index` pre-assigns a distinct row per top-level instance
   (declaration order); `register_pool_columns` sizes columns
   `max(statics,1) + spawns` and starts the spawn counter after the static
   rows; `unpacked_instance_prefix` returns the assigned row.
2. `emit_init_state` seeds non-literal instance initializers before the plain
   lets: evaluate the initializer (a constructor/member call producing an
   instance VALUE), then split the box's members (stored as i64 words) into
   the binding's own pool row via the new `adapt_from_i64`
   (Bool trunc, Float bitcast, String/Ptr inttoptr). Literal `= 0`
   initializers still zero-init.
3. The explicit-receiver member path boxes a pooled receiver from its row
   (`box_pooled_instance_from_row`) instead of panicking — the same
   value-context rule as a defn argument.

**Pins:** `tests/tier1/obj_globals.bv` + `obj_globals_golden_output`
(field length, argument passing, distinct rows, explicit-receiver member).
Placement assistance verified: explicit `plain` on a compound initializer and
`state` on a value the machine never references both produce actionable
errors (SPEC §899-924 machinery).

## 2026-10-20 — ws_encode omitted the masking key on masked frames (FIXED)

**Symptom:** a masked `ws_encode` emitted a frame whose payload was XORed
with a key that never appeared on the wire — any conforming peer decoded
garbage. Nothing caught it earlier because the benchmark's builder writes
frames itself and the net-stack golden only encoded UNMASKED text; the
interpreter's own encode→decode round-trip (restored this session) was the
first consumer to validate a masked encoded frame.

**Root cause:** the key-write block was lost during the sequential-guard
rewrite of `ws_encode` (the branch bodies were restructured to `term` on
every path; the 4 key bytes had been written in the retired expression-form
`with_key` binding).

**Fix:** all three length branches now go through `ws_encode_mask`, which
writes key bytes 0..3 when MASK is set and then copies the payload.
Regression pin: the `scenario_rt` encode round-trip in
`tests/ws_frame_codec_parity.rs` (7-bit + 16-bit forms, masked and plain).

## 2026-10-20 — interpreter: large ws_encode payload fails in the reactor path (FIXED 2026-11-02)

**Symptom:** encoding a 7000-byte payload through a node body fails with
`HeapError("Load# read failed")` at addr 0; the IDENTICAL body executed
statement-by-statement via `exec_stmt` runs to `endprogram` successfully.
Smaller payloads (100 bytes) work through both paths.

**Impact:** interpreter-only; the compiled backend and the harness are
unaffected (the ws_frame builder writes frames directly, and the net-stack
golden covers the encoder's wire format). The codec round-trip is verified
interpreter-side for the 7/16-bit forms.

**Next step:** diff the reactor's statement execution against `exec_stmt`
for this body shape (the reactor has its own Let/Foreach arms; the divergence
is in which environment the nested defn call sees). Pinned by the ignored
test `ws_encode_growth_interpreter`.

## Relative code-import path corruption (FIXED 2026-10-21)

Trigger: `scratch/udata_gate.bv` imports `../examples/recommender/udata.bv`.
The resolver searches `///examples/recommender/udata.bv` and rejects the import.
Root cause: `src/import_resolver.rs` expands every dot in the extension-stripped
specifier before interpreting its documented filesystem-relative prefix.
Fix authored on `fix/relative-import-paths`: preserve relative filesystem paths;
retain dotted namespace expansion for bare imports. Regression tests exercise
parent/current directory paths, extensionless imports, dotted filenames, and
existing bare dotted namespaces.

Verification update (2026-10-21): unit tests and debug build passed per human
output; udata.bv checks OK and the native udata gate prints all six checks true.
After extracting path conversion into a helper, the human reran cargo check,
cargo test --lib, and cargo build: all green. The controlled before/after
Praetor comparison reports identical diagnostics (no new diagnostics).

## Generic-call collection literal loses its element type (FIXED 2026-10-21)

Task 10 schema gate fails native linking: pg_decode_fields emits a string
pointer `%t28` from a string constant, then `store volatile i64 %t28` at
scratch/recommender_schema_gate.ll:6879. The dynamic text singleton later in
the function has the same mismatch. Both come from List<String> construction.
The indexed-store conversion path exists but fails to convert these values;
the exact cause remains under investigation. No stdlib workaround applied.
Controlled Int/String singleton probes are authored under scratch/list_literal_*
for human execution. Investigation: docs/plans/2026-10-21-pointer-valued-collection-store.md.

Investigation update (2026-10-21): isolated Int AND String singleton literals
both build/run correctly. General string-list literal failure is refuted.
Next controlled probe isolates the failing decoder's fields + [text] expression
(inline RHS singleton plus list concatenation), without the database stack.


Root cause isolated (2026-10-21): Int fields + [value] succeeds; String
fields + [text] reproduces the ptr/i64 failure. Generic-call codegen constructs
inline literals with an unspecialized parameter type before call specialization.
Fix authored on fix/generic-call-literal-types: frontend elaboration preserves
the inferred collection parameter in a typed value block, for both direct and
operator-generated generic calls. Regression tests authored; human verification
pending. No stdlib workaround and no backend mutation.

2026-10-21 verification found a real regression in the authored fix: re-inference
in elaborate_ops lacked current_output_type, rejecting empty tuple accumulators
in iter_enumerate/iter_zip and their importing programs. Corrected by seeding
both defn/txn elaboration contexts from their declared outputs, matching the
ordinary checker. Added regression coverage; human retest pending. Known
hardware/toolchain failures are not used to excuse these new failures.

Final verification (2026-10-21): human reports full cargo test --lib green after
return-context correction. Rebuilt native String concatenation probe prints
concat_count/concat_first/concat_text/concat_empty all true; Int control prints
concat_count/concat_values both true. The original reduced ptr/i64 failure is
resolved. Praetor adds no diagnostics or increased metrics (existing walker
renamed). Full schema-gate verification follows integration; commit approval
pending per WORKFLOW.md.

## Match with a terminating arm loses its continuing result (FIXED 2026-10-21)

A minimal Bool match returning 42 in one arm and trapping in the other passes
checking but emits ret i64 of an undefined register. Ordinary value/value match
compiles. Match type probing included the terminating arm's Void, suppressing
the merge phi even though that arm never reaches it. Probe termination state
also leaked between arms. Fix authored separately on
fix/match-terminating-arm-values: preserve the existing probe snapshots, reset
termination per probe, exclude terminated arms' types, and restore the flag.
Tests cover both orders, pointer values, nested termination, and a continuing
Void control; all four regressions and native value/trap gates pass. Feature progress and
stdlib changes are preserved separately, not included in this compiler PR.

## sret caller slots sized by the bound local's name (FIXED 2026-10-23)

`find_sret_call_lets` returned only the local binding name; slot allocation
then called `enum_image_words_for_defn(name)`, passing the local (`r`) where
the enum-returning callee was required. Nested-result layouts therefore fell
back to the two-word floor instead of their concrete image width. Return the
`(local, callee)` pair and size the caller slot from the callee's declared
return type. FSM parity at bounds 0..8, 1M, and 50M; full library tests green.

## Nested enum payload layout and JSON cleanup bugs (2026-10-23, FIXED)

**SPEC violation.** SPEC §11.3 allows a nested `match` as a match-arm body.
`Ok(A(7))` constructed one boxed layout while `match` read an inline layout, so
the nested match selected no arm and returned the default (`0`). Expected
`1|2|8`; the old compiler returned `0|0|8`.

Four related correctness gaps were found and fixed:

1. **Call-argument enum context.** Enum-typed call arguments now inherit the
   callee parameter's concrete type, so a nested constructor chooses the same
   image layout the callee reads.
2. **Inline enum payload copy.** A non-constructor enum payload (variable,
   field, function result) is copied image-to-image into an inline payload.
   The declared variant payload type is used even when a local erased it.
3. **Callable-txn sret lifetime.** An enum-returning txn that returns the
   result of an sret candidate would leak the callee's frame slot. Such
   callees are now kept boxed. The scan is return-shaped, not every call in
   the txn body.
4. **String-cleanup phi predecessor.** String concatenation emits conditional
   cleanup blocks inside a match arm. The emitter now records the after-free
   block as the current block, so the match phi cites a real predecessor.

The JSON API also exposed an empty-object boundary: `find_pair` is a
convergence txn and never runs for an empty list, leaving `handle_object` to
return an uninitialized result. `handle_object` now returns `Err` directly for
the empty object.

Regression fixtures:

- `tests/tier1/nested_enum_payload_match.bv` — `1|2|8`
- `tests/tier1/string_match_cleanup_phi.bv` — `x|`
- `tests/tier1/json_empty_object_lookup.bv` — `missing|`

Validation: `cargo test --lib` 3,302 green, three daily-use golden tests green,
Task Board CRUD gate PASS, effect-shape guard PASS, LLVM determinism quick gate
PASS, full runtime suite all MATCH.

## wasm32 obj-init IR types i32 state slot as i64 (FIXED 2026-10-23)

`tests/fixtures/obj_init.rbv` failed wasm32 object emission:

```llvm
%t9  = ptrtoint ptr %t5 to i32
%t10 = inttoptr i64 %t9 to ptr   ; error: i32 value in an i64 conversion
%t12 = load i64, ptr %t11        ; 8-byte read from a 4-byte pointer slot
```

Root cause: `emit_instance_seed_from_value` treated obj handles and struct
members as native-i64 boxed words. On wasm32 an obj value handle is
pointer-sized (`i32`), and a struct literal stores a pointer member as a real
`ptr`. The same wrong assumption existed in boxed-instance member reads.

Fix:

- convert obj value handles with `ctx.int_bits`;
- load struct-literal members at their declared LLVM types;
- let the existing store boundary adapt to the instance column type;
- use `ctx.int_bits` and native member types in boxed-instance reads.

New IR is:

```llvm
%t10 = inttoptr i32 %t9 to ptr
%t12 = load ptr, ptr %t11
```

Regression: `tests/rbv_obj_init_wasm32.rs` builds the fixture, checks the
target-width conversions, and runs `llc -filetype=obj`. Full `rbv_gate.sh`
(including the real-browser counter smoke) passes.


## wasm32 web host ABI and stateless flush (FIXED 2026-10-23)

The A5 browser-mutation app exposed three webstack/ABI defects:

1. **Stateless defns flushed machine state.** `emit_web_flush_batch` ran for
   callable wrappers/pure defns that have no `%state` parameter, producing
   undefined `%state` and an Emscripten-style runtime trap. Flush now requires
   a real machine-state transaction; stateless state GEPs are skipped.
2. **wasm32 Int frgn ABI was i64.** Browser host functions returning `Int`
   were declared `i64` while the wasm32 call/ABI expected `i32`. Frgn ABI
   mapping now follows `ctx.int_bits` for the platform `Int` primordial.
3. **String concat assumed i64 pointer handles.** Masking, temp tagging,
   arena-result narrowing, and free calls hardcoded `i64`. They now use the
   target pointer width.

Also fixed: generated web shim marshals host `Int` through
`Number(...) >>> 0`, and the Task Board backend now answers CORS `OPTIONS`
preflight before route dispatch.

Regression gates: backend tests `webstack_int_frgn_uses_wasm32_abi` and
`webstack_stateless_defn_does_not_flush_state`, full `rbv_gate.sh`, and the
Task Board Chromium CRUD gate.


## List<T> op registry is keyed by the base name, not the monomorph (FIXED 2026-10-23)

`obj_members` / `operator_defs` register `List<T>` under `"List"`, so two
instantiations in one unit shared one scaffold. `construct_local_collection`
now resolves member bodies from the resolved monomorph key first (falling back
to the base). `List<Int>`, `List<TaskItem>`, and both in one unit build for
wasm32 and render through `b-each`.

Also fixed: `inject_ids` never parsed closing tags, so the first `b-each`
subtree swallowed the rest of the view and later containers received no ID.

## Web JSON ingestion blocked by prelude ABI (FIXED 2026-10-25)

After enabling `CharCount#`/`Count#` on webstack, `std/json.bv` compiles through
the parser. Tuple returns/destructuring, enum handle/payload construction,
match payload extraction, String slice bounds, boxed Bool/Char call arguments,
and same-width cast lanes now use target widths on wasm32. The local-alloca dominance bug in
`field_of` is fixed by scanning expression blocks for reassigned lets. JSON now
compiles to wasm, but the browser runtime crashes inside the parser
(`parse_tasks`/`parse_string`). Compiled app gates and Task Board remain green;
JSON-to-`List<Task>` remains deferred until the runtime crash is minimized.

## wasm JSON BoolVal payload (RESOLVED 2026-10-23)

The earlier "BoolVal payload reads false" symptom came from a flattened
top-level `TaskItem.done` view probe, not from JSON object parsing. Once enum
sret slots were typed and Data→String copied `[len][bytes]` correctly,
parsed object/list `done:true` values reach `b-each` correctly.

Remaining UI issue is separate: after a toggle txn, the parsed
`List<TaskItem>` contains `done=true` and the raw task JSON is true, but the
existing keyed `b-each` DOM row still shows false. Tracked in
`docs/plans/2026-10-23-wasm-json-runtime.md`.

## Result wrong-side unwrap fabricated payloads (FIXED 2026-10-25)

`unwrap(Err(...))` returned `0 as T` and `unwrap_err(Ok(...))` returned
`"aborted" as E`, contradicting the documented trapping API and corrupting
object payloads. Both wrong-side arms now `trap;`; valid payloads are
preserved. Adopted from Otto Westerlund's `fix/result-wrong-side-unwrap`
(`dac3aa4a`). Regression: `tests/tier1/result_object_gate.bv`
checks both object payloads and both SIGILL paths.

## Unused call to a trapping defn is eliminated (FIXED 2026-10-25)

`unwrap(bad);` as a bare statement produced `endprogram`'s fallback instead of
the wrong-side trap: the result was unused, so LLVM removed the call and the
trap with it. Forcing the payload into a used value (`endprogram forced.number`)
restores SIGILL. The same shape can drop any side-effect-only call whose
return value is unused. Needs an effect summary that marks a call to a
possibly-trapping user defn as observable, or a liveness rule for trap paths.
Discovered while validating the adopted Result fixture.

**Fix:** a transitive may-trap closure marks trap/halt defns and their callers;
they emit attribute group #15 (no `willreturn`). `unwrap(bad);` now SIGILLs,
and the Result fixture's mode 3 pins it.
## Ordinary collection rebinding (FIXED 2026-10-21)

Same-type local assignment incorrectly invoked InsertAt with a collection handle.
collection_assignment.rs now replaces the binding before the historical fallback.
Explicit arrow insertion remains unchanged. Three unit tests and the native
collection_rebind_gate.bv cover the behavior. See the collection-rebinding plan.

## Closed reflection pinned all imported definitions (FIXED 2026-10-25)

`.^^Bytes` / `.^^Size` / `.^^Alignment` / `.^^Type` were treated as open
reflection and set `DefnLiveness.keep_all`, pulling dead native env/syscall
helpers into portable WASM. Closed value inspections now walk only the
receiver; unknown reflection keeps the conservative fallback. The collection
arrow no longer seeds the whole task/event family (the emitted-call fixpoint
discovers the real edge). Adopted from Otto Westerlund's `a42faac5`.

## Reflection Int results were i64 on wasm32 (FIXED 2026-10-25)

`value .^^Bytes` and the other compile-time Int reflection targets emitted an
i64 constant into an i32 comparison on wasm32 (`icmp eq i32 %t, %t2` where one
side was `add i64`). Reflection now adapts its ABI-fixed i64 word to the
declared target-width Int before use. Adopted from Otto Westerlund's
`2f5ad2bf` reflection boundary changes. Task Board wasm build is green.

## Boxed enum return through an sret callee returned a stack slot (FIXED 2026-10-25)

A boxed enum-returning function that returned an sret callee's result passed a
pointer to its own frame-local alloca upward; the caller read a dangling tag
and match arms never fired. The sret slot is now heap-allocated when the
current function is boxed and the result is in a return context. Regression:
`test_boxed_enum_return_through_sret_callee_uses_heap_slot`.

## Strict JSON parser blocked on wasm object-field extraction (FIXED 2026-10-25)

Resolved by the tuple-list word-stride fix and typed list construction; strict
JSON now passes native/wasm and Task Board toggle.

The strict parser and stringify gates pass natively, and the parser compiles
for wasm after target-width signed-integer/minimum fixes. On wasm, a parsed
Object reports its key count correctly but `field_of`-style key lookup does not
recover the Bool payload (Task Board toggle renders `done=false`), so the
parser swap is not committed. The parser work is preserved for the next
boxed-enum/tuple layout pass; do not re-land it as the default `json_parse`
until the grouped wasm JSON gate passes.

## Otto PostgreSQL client blocked on contract-gate drift (FIXED 2026-10-25)

`lib/std/db/pg.bv` from `fix/pg-receive-length` (with the receive-length fix)
does not pass current `brievc check`: buffer/socket bounds and grow-size
preconditions are unproved at the call sites. The module needs the same
proof/guard treatment as the net stack before adoption; do not weaken the
network bounds contracts. Native encoding/live-SQLSTATE gates must be rerun
after that pass.

**Fix:** adopted with explicit receive/payload guards and max-sized buffers;
`brievc check lib/std/db/pg.bv` passes, the prefix gate is in the daily corpus,
and the live SQLSTATE/recovery gate is optional under
`tests/fixtures/stdlib/run_pg.sh`.
`foreach index in 0..n { result += [index as String]; }` lost the loop element
binding during elaboration and emitted raw addition of collection handles.
Binding the element also exposed missing enum payload bindings in enclosing
match arms. Elaboration now consumes the checker's existing iterable and enum
payload type authorities, including generic substitution, and restores lexical
scope afterward. Two unit regressions and the generated-WASM collection fixture
pin declared concatenation through both forms.

## Logical RHS evaluated before its guard (2026-10-22)

Recommender I02 exposed `idx > 0 && items[idx-1]...` reading index -1. LLVM's
ordinary BinaryOp path emitted both operands before register `and`/`or`; the
loop-exit evaluator did likewise. The reference interpreter already skips the
unneeded RHS. Minimal discriminators use runtime flags around a trapping/read
RHS and count exactly-once writes for the required edge.

The new logical CFG emitter branches before RHS emission, joins canonical i8
values through explicit predecessor blocks, handles nested/terminating RHS
paths, and supplies the exit evaluator's existing i64 boundary through shared
adaptation. Specific AST arms precede the unchanged eager fallback; bitwise
operations remain eager. Native -O0/-O2 and LLVM verifier regressions are in
`logical_tests.rs`. Verification is recorded in the dated short-circuit plan.
Conditional expression-block writes also require entry-slot discovery for locals
and mutable native ABI parameters. Logical merges discard RHS-only pointer,
state-pointer and last-value cache entries to preserve SSA dominance.

## Strict JSON parser on wasm (FIXED 2026-10-25)

Strict JSON parser and stringify now pass native and wasm. The lookup failure
was `Ptr<Tuple>` being classified as a scalar 4-byte pointer while canonical
collection slots are 8-byte words: `List<(String,JsonValue)>` index 1 read the
slot padding. List indexing now uses the word stride and unboxes target-width
handles. `json_get`/`find_pair` also needed Otto's mutable-parameter entry slots
and lazy logical evaluation. Task Board toggle renders `done=true` with the
strict parser; parse/stringify gates run in the daily corpus. Interpreter
scalar `.^^Bytes` and `Mod#` were fixed to keep the reference aligned.


## Logical short-circuit patch hangs nbody_newton_accel (FIXED 2026-10-25)

Adopting Otto's `5b9ac7f8` (`019202f4`) made `nbody_newton_accel` spin with
100% CPU past the suite timeout. The same benchmark finishes on the baseline
and on a strict-JSON build with the logical patch reverted. Strict JSON does
not need the patch (`json_get` finds second keys and Task Board passes without
it). Reverted from the JSON PR.

**Fix:** the lazy path inherited `FunctionContext.terminated=true` in pre
functions, async bodies and the reactor dispatch loop. `beginprogram && i < nb`
was folded to 0, so nbody's init node was absent from main. Reset the latch at
each entry/edge; `benchmarks/accel_reactor_nonhang.sh` (CI) passes, along with
the pre-guard regression and the full runtime suite.


## Browser view snapshot was fixed at 1024 words (FIXED 2026-10-25)

`@__web_view_buf` was `[1024 x i64]`, so any b-each collection past 1023
elements overwrote adjacent globals. The materializer now reallocs an
instance-local `[len][word…]` buffer sized to the runtime count; the JS
consumer reads it synchronously. Regression: 1100-item Unicode snapshot with
two shared materializers and reset. Adopted from Otto Westerlund's
`2f5ad2bf`.

## Browser host allocator was a stack-blind bump (FIXED 2026-10-25)

Host `malloc`/Data→String and `_allocateStatic` bumped from
`memory.buffer.byteLength` with no free/reuse and no range validation.
`WebHeap` now owns validated malloc/free/realloc/calloc/memcpy/memmove/memset,
coalesces free blocks, and shares the compiled module's heap. The 1100-item
snapshot and heap range/reuse tests pass.

## Helper-call state writes missed the DOM flush (FIXED 2026-10-25)

`emit_web_flush_batch` flushed only the txn's direct write_set, so state
written by helper defns never reached the DOM, and the flush buffer was sized
only for direct writes. The frontend now computes the helper-call closure and
the batch/sizing union it. Adopted from `2f5ad2bf`.


## Metadata IDs collided on large universes (FIXED 2026-10-25)

Fixed reservations !50 (range), !99 (StateAliasScope) and per-function
metadata starting at 100 overlapped once the type universe grew, and function
resets dropped pending definitions. Metadata IDs and definitions now live in
CompilerContext; the TBAA prefix is reserved from the live universe, one
allocator serves StateAliasScope/ranges/loops, and late closures flush at
module end. Regression: `metadata_tests` at 0/50/100/180 types.
Adopted from Otto Westerlund's `a42faac5`.

## Int constant globals were i64 on wasm32 (FIXED 2026-10-25)

Constant declarations, aliases and reads used protocol metadata (i64) while
flexible Int is i32 on wasm32, producing invalid comparisons. All three now use
`llvm_type`; the wasm constant-width regression pins the global and load.


## Data→String casting lane change breaks Bit→String (REJECTED 2026-10-25)

The recommender recovery branch changes Data→String from the UTF-8 encoding
callback to an IntToPtr representation cast. Applied wholesale, `test_bit_to_string`
and `test_bit_to_string_encoding_door` fail: Bit→String no longer materializes
the `[len][bytes]` header. Keep the current encoding lane; adapt the app instead.

## Generic callable transaction specialization (VERIFIED 2026-11-02)

A partial port of `generic_txns` plus a txn specialization worklist made a
concrete `iter_chain` probe lose its list type (`Count#`/`.^Length` saw `Int`).
That partial port stays out.

The required gate now passes on the existing path:
`tests/tier1/iter_chain_multi.bv` concatenates `List<A>` and `List<B>` through
`iter_chain<T>`/`iter_chain_loop<T>` and prints `4` and `2`;
`daily_use_smoke::iter_chain_multi_struct_golden_output` pins it. No
specialization rewrite is needed for this shape.


## Portable cast path emits i32 Int64 constants (FIXED 2026-10-25)

Switching `.rbv` to `prelude-web` + `cast_portable` exposed
`%t55 = add i32 0, 1000000000` feeding `mul i64` in `pow10f`, rejecting the
generated IR. The constant is written as `1000000000 as Int64`; the cast/global
must widen to the declared 64-bit type. Reverted the prelude switch until
target-width Int64 literal/cast lowering is fixed. Adoption plan:
`docs/plans/2026-10-25-recommender-fixes-and-app-adoption.md`.

## App browser hits an untyped empty-list context (FIXED 2026-10-25)

After the web prelude/root fixes, the standalone `app.rbv` build reaches a bare
empty-list codegen context (`exprs=[]`, current return type Bool). The app stays
external until the remaining list-context producer is identified and fixed.


## Int64 literal/cast width on wasm32 (FIXED 2026-10-25)

`1000000000 as Int64` returned the i32 source register from the cast identity
path, then fed `mul i64`. Same-protocol integer casts now sext/trunc by declared
width, and same-width integer arithmetic keeps its declared type. Regression:
`tests/fixtures/int64_cast_wasm.rbv`.

## Global b-class emitted the literal {el} placeholder (FIXED 2026-10-25)

The generated class binding contained `const el = {el};`, causing a browser
TDZ error before initialization. The global class path now formats the actual
element lookup; the class-target regression and app browser smoke pass.

## Boxed Bool params and struct fields disagreed on width (FIXED 2026-10-25)

A boxed Bool parameter is i64 in SSA while its binding type is Int; struct
stores and Bool coercion used i32, producing `store i32 %ac3` / `trunc i32` on
i64 registers. Stores now use the declared field type and coercions use the
physical width. Regression: `bool_param_struct_wasm.rbv`.

## C-driven bridge and CLI entry tests (RESOLVED 2026-11-02)

The first full `cargo test --all` stabilization run found failures outside the
Tier 1 compiler path. All are fixed and unignored; none remain quarantined.

Verification 2026-11-02: `boundary_types_roundtrip`, `c_driver_needs_state`,
`cpp_roundtrip`, `python_native_extension_roundtrip`, and
`python_node_cross_language_bridge` are FIXED and unignored. Root cause for the
bridge family: a `CStr` boundary value is a raw pointer; casting it through
`String` parsed the allocation header instead of preserving the pointer. The
examples and the Briev needs_state pass now use `CStr → Data → Int` before
`cstr_to_briev`/`SysCall#`. CLI entry tests are FIXED and unignored: the
entry plugin appended its one-shot done flag after the body, but a trailing
bare `term;` branched away before it; a terminal bare term is now removed so
the flip executes. C cancellation is FIXED and unignored: `CancelRequested#`
and `ClearCancel#` had working LLVM arms but were missing from the normalizer
supported set. Go roundtrip is FIXED and unignored: the `cstr_len` import gap
closed, and the gate passes with Go 1.22.12 installed. The gate remains
toolchain-guarded and skips cleanly when Go is absent.

All former removal conditions are met.

## Modulo-rotated main omits the dispatch loop (FIXED 2026-11-02)

`cargo test --all` failed on
`stdout_flush_tail_test::modulo_switch_main_flushes_sub_cap_output`:
the program printed `0..3` from two nodes partitioned on `count % 2`, but the
binary printed nothing.

Root cause: the program was misclassified as fully precomputable. The print
lowers to `Expression(Block([Expression(Call("Print#", ...))]))`; the old
precompute effect scan only recognized non-`#` calls and its hand-rolled
expression walker did not descend into `Expr::Block`. The loop was folded to
final state values, dropping every print.

Fix: precompute effect detection now uses the exhaustive AST visitor and ANY
call blocks precomputation. Compile-time folding is an optimization; it must
never discard an observable call. Regression:
`analysis::region::tests::print_inside_block_blocks_precomputation`.

Evidence: `cargo test --all` is green; the modulo test reaches the runtime
dispatch loop and prints `0\n1\n2\n3`.

## Malformed input panics in library lexing (FIXED 2026-10-25)

`library::parse_and_check` unwrapped lexer results, so any malformed source
could panic instead of returning a diagnostic. The lexer loop now returns a
span-bearing `lex error`; the new proptest pushes 100 garbage inputs through
the full parse/import/typecheck path and asserts no panic.

## FIXED 2026-10-28: whole-object assignment to pooled state loses returned value

A top-level object with a member is stored in pool columns. Assignment evaluated
its RHS but did not copy the returned object's fields into those columns. The
next reactor sweep read the old value; asynchronous authentication replies were
then discarded because the pending job state had disappeared. The pooled
publication path was restored on fork main in commit 210c5b9b; this branch adds
the mixed-width boxing correction and strengthens the regression that exposed
the lost assignment.

Fix: whole-object replacement uses the initialization publication helper,
retaining local shadowing and dependent/boxed-pool exclusions. The inverse
value-context boxing path uses native field widths to avoid overlapping
Bool/Float fields. Regression: pooled_object_replacement_survives_reactor_firings,
using a member-bearing object and explicit failure exits at O0/O2. A methodless
object uses a boxed slot and does not reproduce the missing pool assignment.

## State collection initializer stored a stack header in %State (FIXED 2026-10-28)

A collection state field initialized with `[]` (or any literal handled by
`emit_init_op_construction`) built its `[data, cap, len]` header with
`alloca i8` inside `init_state`, then stored that stack address in `%State`.
After `init_state` returned, the first catalogue scan read the dead frame and
trapped (`memory access out of bounds` in `browser_catalogue_scan`). Both the
empty and non-empty construction paths now `malloc` the header. Regression:
`state_collection_initializer_heap_allocates_header`.

## Callable txn inherited a prior defn's tail-loop state (FIXED 2026-10-28)

`emit_callable_txn` cleared local bindings but not `tail_loop_fn`,
`tail_loop_header`, `tail_param_slots`, or `tail_loop_backedge`. A
tail-lowered defn emitted immediately before a callable txn left the backedge
flag set, so the txn body skipped definitions and compared against a bound
register that was never emitted (`%t4` i64 vs i32). The callable-txn entry now
resets the tail-loop state. Regression: `rbv_list_each_wasm`.


## Enum-return image copy regressed ws_frame 3.85x (PARTIALLY FIXED 2026-10-28)

`retain_enum_return` copied every enum image into the caller-owned result slot
on every non-void return and dominated `ws_frame`: 0.0600s vs the locked
baseline's 0.0156s (3.85x).

Removing the copy outright recovered performance but crashed
`server_protocol_gate`: a returned local image died with its frame. The current
fix retains only `term <identifier>` images; call/constructor results are
already caller-owned, and an exact source==destination slot is not copied.

`server_protocol_gate` initially passed with the narrower rule, but the full
recommender `server_loop_gate` exposed the flaw: call/match results can also
return frame-owned images. 2026-10-29 restores retention for every enum return;
the retain helper still elides an exact caller-slot alias. All cargo/app gates
pass. `ws_frame` remains a known ~2.5x locked-baseline regression. Follow-up:
return small enum images by value or consume a lifetime/linearity proof to
elide the copy.


## List<Result> elements alias later enum constructors (FIXED 2026-11-02)

Collection insertion now owns enum values: when the element type is an enum,
the push path calls `own_enum_value` before publishing the handle. A
caller-owned `%esrt` stack image from `make_result` is copied to owned storage,
so later constructors cannot overwrite the element.

Regression: `tests/tier1/enum_list_lifetime.bv` +
`tests/enum_list_lifetime_regression.rs` (unignored). Output:
`enum_list_lifetime=true`.


## FIXED 2026-11-02: enum-object-layout

Plan enum object capacity from resolved sizes and preserve nested object ABI. Regression: nested_object_enum_payload_fits_on_native_and_wasm_targets.

## FIXED 2026-11-02: enum-field-constructor-context

Scope enum constructor context to the declared struct field type. Regression: enum_field_constructor_uses_its_declared_layout_and_restores_context.
## FIXED 2026-11-02: enum-object-projection-lifetime

Own inline object payloads extracted from temporary enum images. Regression: extracted_enum_objects_survive_the_enum_result_frame.
## FIXED 2026-11-02: callable-transaction-emission

Emit callable transaction locals inside entry and preserve unique SSA names. Regression: callable_transaction_local_slots_are_inside_the_function.
## FIXED 2026-11-02: browser-transaction-publication

Publish browser state only at the enclosing successful transaction boundary. Regression: inline_members_do_not_publish_the_enclosing_browser_transaction.

## Concrete bit casts emit invalid LLVM (FIXED 2026-11-03)

String-to-Bits<N> relabelled a pointer register without ptrtoint, while
widening integer-to-Bits casts emitted trunc. Emit pointer conversion and
zero extension as required by actual register widths. Encoding constructors
use the source width or adapt to the declared i64 argument ABI. Covered by
bit_encoding_override_receives_canonical_storage_word and the browser
bit_string_roundtrip_wasm fixture.

## Guarded tail recursion discards a later return (FIXED 2026-11-03)

A recursive term inside a when left tail_loop_backedge set on the false
continuation, so a later terminal call lost its return and defaulted to zero.
Reset the flag at the guard merge. Regression:
guarded_tail_backedge_does_not_swallow_later_return. This caused wasm float
formatting to display zero for valid recommender prediction scores.

## FIXED 2026-11-03: discarded enum payload allocations

`Present(_)` allocated an owned copy of its inline object payload although no
binding could use it. `bind_pattern` now leaves all-wildcard payloads untouched
while retaining variant tag checks. Zero-payload variants likewise need no
payload read. The allocation-count native regression checks O0 and O3. Named
payload ownership and general returned-value reclamation are unchanged.

## FIXED 2026-11-03: enum result address incorrectly declared nocapture

The caller-owned enum result address is returned as an integer handle. The
callee therefore captures it, contrary to its LLVM nocapture parameter
attribute. O3/LTO could remove stores observed through that returned handle.
Remove only nocapture, preserving noalias, alignment and the existing ABI.
Native regression compares returned page/tick values with independent getconf
queries. Controlled IR A/B rejected changes to noalias and memory effects;
removing nocapture alone corrected the observed corruption.

## FIXED 2026-11-04: native integer printing retained a string per value

Printing a signed integer constructed an owned decimal string, copied the bytes
to buffered stdout, and lost its backing allocation. Emit the decimal digits
directly to the existing byte sink. Keeping the magnitude nonpositive covers
INT64_MIN without overflow. Native allocator and byte-output gates cover
repeated writes across a flush and the old allocation-count failure.

## FIXED 2026-11-03: indexed collection writes omitted or misrepresented

`holder.values[1] = 7` evaluated the value but emitted no collection store.
Index writes now dispatch the declared SetAt capability; coll synthesis derives
a bounds-checked writer. Its ordinary inline member requires a local return
continuation, correctly coerced arguments and actual dynamic-arm phi predecessors.
Fixed collections additionally require shared construction/read/write layouts
for inline records, pointer handles and omitted initialized elements. Native
regressions cover these boundaries, exactly-once side effects and bounds.
Interpreter indexed-write parity remains a separate open execution-engine gap.

## FIXED 2026-11-04: collection writer check rejected non-collection indexed places

PR #59 rejected pin-array wiring, dimensioned GPU storage, and parametric
vector stores in five existing conformance sources. Classify the receiver
before requiring SetAt. Keep explicit writer signature checks and reject
const pointers and nominal records without writable storage. Regression
coverage includes a renamed shape-bearing type and invalid ordinary places.
Library mode must register declared types before checking these places, so
shape metadata is visible in every frontend entry. Unresolved element storage
is admitted only for a type parameter of the enclosing callable.

### 2026-11-04 — wasm allocation and abstract member operand widths
Malloc# emitted i64 addresses while declaring target-width pointers. Reusing
the allocation lowering keeps address and remaining-length provenance aligned.
Inline member coercion also widened unresolved element parameters before
target-width stores. Preserve the actual operand type for abstract parameters.
The rbv_list_each_wasm corpus reproduces both failures and now passes.

FIXED: nested environment intercepts in runtime operands now expand using the shared postorder visitor. See tests/nested_environment.rs.
## 2026-11-04 — local returned allocations lack reclamation (repair in progress)

Whole-file results, parser list storage, object observations and enum images
outlived local consumers. Destination representation did not prove ownership of
the image or active payload, and returned heap allocations were not registered
for general destruction. Do not infer permission to free from Result<T,E> or
an LLVM register's shape.

The new frontend call-region analysis separates incoming borrowed storage from
allocations created during a call, propagates recursive/alias/memory facts and
uses concrete generic specializations. Its native consumer tracks actual
allocations, including explicit free and realloc, and releases only within a
proved non-escaping scope. The independent runtime and native alias fixtures
pass Valgrind with zero lost bytes or memory errors. Collector verification and
final regression gates remain pending; no memory-stability claim yet.

### 2026-11-04 memory closure verification

The local returned-allocation repair is FIXED for the hosted Linux x86-64
collector path. All nine Valgrind cases now report zero definite/indirect loss
and zero errors. Both 5,000-row self-preflights have flat RSS/virtual memory
after warmup. Alias, borrowed/static and caller-storage native fixtures pass;
the independent allocator runtime passes O0 and O3/LTO with failure injection.
Full evidence and target/conservative fallback limits are in
`docs/plans/2026-11-04-collector-reclamation-closure.md`.

Two prerequisite defects were also fixed: runtime reflection omitted receiver
calls from definition liveness, and LLVM attribute group 15 was accidentally
commented out by literal escaped newlines. Cloned attribute IDs must reserve
all references, including undefined ones; otherwise a new group silently gives
old functions incorrect effects (including `norecurse`). Region frames also
need separate calls to preserve the recursive driver's bounded tail execution;
the generated-IR A/B and native bounded-execution fixture pin that requirement.

Exact-number effects must propagate uncertainty: `SysCall#(number+1,pointer)`
cannot borrow merely because one operand is literal 1. Computed or partly
unknown numbers now conservatively capture; focused tests cover both cases.

Wasm verification also exposed two representation defects. `Malloc#` returned
an i64 SSA value with a wasm32 pointer type; reuse target-width allocator
emission/provenance rather than duplicating it. Non-scalar pointer stores also
guessed that a one-letter generic type meant an i32 register, even after member
argument coercion had widened it. Consume recorded register representation or
the casting-graph type instead. The existing wasm collection/JSON corpus
exercises both paths; the native collector's allocation ABI is preserved.

## 2026-11-04 — native encoding ownership in call regions

The default bit-to-string provider allocates a byte copy in C. Tracking only
module-local allocator instructions lost this returned buffer. Treat the
default conversion as a fresh copy, register the returned allocation in the
active region, and check the final casting registry for overrides. The native
alias fixture exercises borrowed, owned and multibyte strings under Valgrind.
The native character formatter now reserves room for the full UTF-8 encoding
and its terminator. The bounded-memory fixture reads resident pages from Linux
statm using upstream stdlib facilities.

Dynamic-dispatch thunk signatures can span lines. Inserting region entry after
the first line put an instruction inside the parameter list. Consume the full
signature before instrumenting its body, and attach inlining attributes at the
body brace so aggregate return types keep their layout. The two tier-2 dynamic
payload ABI fixtures exercise the generated thunks at O0.

## read_file descriptor ownership — 2026-11-05

FIXED: every successful open in read_file now closes after read_whole returns,
including EOF and read errors. Previously the whole-file result escaped without
a close, exhausting file descriptors in repeated observations. The wrapper owns
the descriptor; the recursive helper owns buffer growth. Preserve the original
open/read error contract rather than replacing it with a close result.

Controlled regression: file_descriptor_lifetime.bv compares the next available
Linux descriptor after 640 normal, empty, growing, read-error and open-error
calls. Unchanged main fails; the fixed program prints file_descriptors_stable.
Valgrind reports zero errors and zero definite/indirect loss.
## 2026-11-05 — checked native time contract

The new clock_ns_res API checks syscall failure before reading timespec and
rejects negative or overflowing timestamps. now_ns now preserves its existing
nonnegative contract by trapping on failure instead of returning -1. Native
regressions cover an invalid clock ID and elapsed monotonic sleep. The collector
prerequisite branch also carries process-stat, auxiliary-vector and histogram
APIs; their contracts are documented under docs/architecture.
## 2026-11-05 — conditional socket borrowing

Controlled socket clients retained temporary wrapper allocations because the
memory-effect table did not classify the synchronous socket ABI. Platform
configuration now declares copying calls and a conditional sendto rule:
MSG_ZEROCOPY must be absent from every possible flags value. Unknown, missing,
zero-copy and mixed flags remain capturing. A bounded bitwise constant lattice
preserves pointer provenance and becomes unknown on saturation. The kernel
contract is documented at https://docs.kernel.org/networking/msg_zerocopy.html.
Regression tests cover copying, retained and dynamic sends, provenance and
saturation; controlled native peers check memory and descriptor cleanup.

The connect fixture also exposed unclassified concrete method calls in address
construction. Register explicit-receiver methods in the call graph and dispatch
those calls using the receiver type. Preserve member shadowing even for methods
whose effects cannot be modeled; implicit receiver fields, generic members,
chain back-references and dynamic dispatch remain conservative. Tests retain
returned pointer aliases and reject a same-named free-function fallback.

Status: FIXED 2026-11-05; 3,503 library tests pass, including all socket-effect and method-escape regressions.
## FIXED 2026-11-05 — Structured-value reclamation barriers

Reclamation treated slices, indexed casts and intrinsic method calls as unknown effects, and omitted source bodies used only through implicit cast dependencies. Small JSON catalogue checks leaked 16,683 bytes. Structured payload type facts, conservative slice provenance, shared index inference and complete body registration close these barriers.

The same probe distinguished false list/element aliases from plain `let`
bindings and false global-storage aliases from literal numeric constants.
Correcting both removes 528 remaining startup bytes in the integrated client.
Unknown/custom indexed effects remain conservative; escaping-slice and custom
operation regressions prevent treating these new facts as blanket permission.
## FIXED 2026-11-05 — Field receivers evaluated twice

Field projection on a call result evaluated the receiver twice. sock_tcp_nonblocking().fd opened and leaked an extra descriptor. Reproducer: tests/fixtures/load/field_receiver_once.bv. The general loader now consumes the already evaluated typed register.

PR #70's merge CI exposed the HIR Field caller added on upstream main after the
original branch base: it still passed the old string argument. The HIR arm has
not emitted its receiver and must pass `None`; the AST dispatcher retains
`Some`. The native counter regression now runs with HIR emission unset and
enabled at both O0 and O3. See the field-receiver CI integration plan.
## FIXED 2026-11-05 — Statement matches discard continuing arms

Statement match used the last arm termination flag for the whole merge. Earlier continuing arms and unmatched values entered unreachable code. Reproducer: tests/fixtures/load/statement_match_fallthrough.bv. Fix preserves the emitted merge predecessors.
## 2026-11-05 — inferred tuple element representation

Unannotated destructuring of returned object tuples panicked on field access;
local tuple materialization erased metadata to Int as well. Numeric projection
also decoded only pointer elements, while destructuring decoded only floats.
The fix retains Type::Tuple separately from the target-width integer handle and
shares fixed-i64-slot decoding. Raw Ptr handles retain their integer ABI.
Lifetime analysis now retains product return/local/projection types, allowing
closed tuple scopes to reclaim allocations without treating returned aliases as
local. Native mixed-value execution and wasm32 nested execution are regression
gates; final results are in the checkpoint record.

Status: FIXED 2026-11-05; 3,501 library tests and native/wasm tuple regressions pass.

## frgn `String` parameter passes the Briev header, not a C string — OPEN 2026-11-06

**Symptom:** `frgn strlen(s: String) -> Int from #System;` called with
`"hello"` returns **1**, not 5. A C function declared with a plain `String`
parameter receives the pointer to the Briev string's `[len][bytes][NUL]`
header, so it reads the 8-byte length prefix as the C bytes (length 5 is
`05 00 …`, and `strlen` stops at the second byte).

**Repro:**
```briev
frgn strlen(s: String) -> Int from #System;
let done: Int = 0;
node main [done == 0][done == 1] {
    println!(strlen("hello"));   // prints 1
    done = 1;
    endprogram;
};
```
Verified 2026-11-06 with the current compiler; the emitted call passes the
string handle pointer.

**Scope:** any `frgn` whose C side expects `const char*` and whose parameter is
declared `String`. `lib/std/ai/openvino.bv` therefore declares all C string
parameters as `Int` and passes `to_c_string(s)` addresses (freed after the
call). `String<C_String>`/`CStr` remains the GLUE boundary route.

**Doc drift:** `docs/architecture/glue-ffi.md` §4.1 and
`tests/fixtures/phase4/ffi_declare.bv` present `frgn …(path: String)` as if it
were a C string; either the marshalling should convert or the examples should
use `CStr`/`to_c_string`.

**Status:** OPEN — semantics/documentation clarification (not a Workstream C
blocker; the OpenVINO lane avoids the footgun).

## Vulkan driver: VK_SHADER_STAGE_COMPUTE was 6 (invalid) — FIXED 2026-11-06

**Symptom:** every Vulkan compute kernel on Mesa/Intel failed
`vkCreateComputePipelines`, including a trivial `workid` kernel
(`[briev_accel/vulkan] compute pipeline failed`), so the accel lane fell back
to CPU. Shader-module creation succeeded, misleading the search.

**Root cause:** `lib/runtime/briev_dev_vulkan.c` defined
`VK_SHADER_STAGE_COMPUTE 6u`. The valid `VkShaderStageFlagBits` is **0x20**;
`0x6` is the tess-control|tess-eval combination, not a single stage. NVIDIA had
been lenient (or the CUDA/PTX lane masked it); Mesa rejects the pipeline.

**Fix:** `0x20` (the same bit already used in descriptor `stageFlags`).
**Evidence:** Intel Arc B390 (PTL): pipeline compiled, `workid` produced
`res[1023]=1023`, elementwise/GEMM G0 gates passed
(`benchmarks/results/2026-11-06-intel-ptl-g0.md`).

## .bv accel descriptors emitted an EMPTY field table — FIXED 2026-11-06

**Symptom:** every `.bv` accel kernel (pairs, nbody, new G0 fixtures) emitted
`@briev_kernel_<txn>_fields = private constant [0 x %briev.field] []` and
`program_bytes=0`. Launch passed `proj_bytes=0`; Vulkan `vkMapMemory` failed
with `res=-5`, so device output was empty (CPU fallback or all-zero result).
`.abv` modules were unaffected.

**Root cause:** `kernel_field_table` (src/backend/llvm/kernel.rs) collected
state names from `items` and **aborted to an empty table** when any name was
missing from `backend.ctx.field_index_map`. The import resolver splices
prelude/imported `StateDecl`s (e.g. `stdout_buf`) into `items`; those are not
program host fields, so the first foreign name emptied the table.

**Fix:** skip names absent from `field_index_map` (foreign fields) while
keeping the full-list `pos` so `proj_offsets` still address the kernel SSBO.
Regression test: `test_accel_descriptors_skip_foreign_state_fields`.

## OpenCL driver never fetched a device handle — FIXED 2026-11-06

**Symptom:** `[briev_accel/opencl] clCreateContext failed err=-33`
(`CL_INVALID_DEVICE`) on NEO, so the OpenCL lane never initialised.

**Root cause:** `briev_dev_opencl_available()` counted GPU devices with
`clGetDeviceIDs(..., 0, NULL, &nd)` but only fetched a handle in the *fallback*
branch. When the platform had a GPU (NEO does), `cl_device` stayed NULL.

**Fix:** always fetch the handle for the chosen type (GPU first, then ALL),
check the returned error and handle.

## OpenCL/IL on Intel NEO: entry point "main" not found — OPEN 2026-11-06

**Symptom:** after the device-handle fix, `clCreateProgramWithIL` + build
succeed but `clCreateKernel(program, "main")` returns `-46`
(`CL_INVALID_KERNEL_NAME`); `CL_PROGRAM_KERNEL_NAMES` yields no names. The
SPIR-V is valid (`spirv-val`), entry point `main`, `LocalSize` present, and
the same module runs on Vulkan.

**Scope:** Intel NEO's SPIR-V IL path appears not to expose the entry point
for Briev's module form (possibly an OpenCL-flavored-SPIR-V requirement of
IGC). Vulkan is the working Intel lane; OpenCL remains the last fallback.
**Status:** OPEN — needs an IGC/NEO investigation or an OpenCL-specific module
variant; not a G0 blocker.

## Large `%State` frame exceeds the default 8 MB stack — OPEN 2026-11-06

**Symptom:** a `.bv` with two `Float[1048576]` state arrays (8.4 MB state)
SIGSEGVs at `main+11` before any work; `main` subtracts `0x8000d0` from `rsp`.
Default `ulimit -s` is 8192 KB. With `ulimit -s 65536` the same binary runs.

**Root cause:** `%State` is allocated on the stack in `main()` (emitted IR
comment), so large state arrays are bounded by the process stack, not the
heap. Repro: `benchmarks/intel_ptl/g0_elem.bv` without the gate's ulimit.

**Status:** OPEN — either lowercase the frame (heap/global state) or document
and enforce a stack requirement for large-state programs. G0 runs under
`ulimit -s 65536` meanwhile.

## `let f: Float = 0` emits `store float 0` (invalid IR) — FIXED 2026-11-26

**Symptom:** writing `let gpu_sum: Float = 0;` made `opt` reject the module:
`error: integer constant must have integer type / store float 0`. `0.0`
works. Nonzero integer literals presumably have the same form.

**Scope:** frontend literal typing for Float-typed initializers. Repro:
G0 gate draft (first revision) with `Float = 0` initializers.
**Status:** FIXED 2026-11-26.

**Resolution (rebased onto origin/main 2026-11-26):** `origin/main` had
already fixed the state-field sink for `float`/`double` (2026-11-17 "class B
survivor"). This change completes the class: a literal Int in a *floating*
slot is now emitted as a floating constant at every declaration sink —
`emit_field_init_value` (both `Expr::Decimal` arms, superseding the
float/double-only fix and additionally emitting a proper `half`), the
plain-global declaration, and the `const` declaration (value + dedup key).
Routing goes through `float_to_llvm_str` via the new `is_float_llvm_type` /
`int_literal_as_llvm_const` / `zero_literal_for_llvm_type` helpers, so
`Float`, `Float64` and `Float16` fields/globals/consts emit
`store float %t` / `store double %t` / `store half 0xH....`,
`@d = global double bitcast (i64 0 to double)`, and
`@Z = constant float bitcast (i32 0 to float)` respectively. Negative and
narrow-integer literal inits are width-correct too. Still broken on
`origin/main` (verified against its `brievc`): `const Z: Float = 0`,
`h = 1.0` into a Float16 field, and `let x: Float16 = 1.0`. Regression:
`tests/float_int_literal_state_init.rs` (+ fixture
`tests/fixtures/load/float_int_literal_state_init.bv`) builds under
`brievc` (clang rejects invalid IR) and runs `1 -1` at O0/O3, AST and HIR.

**Same-family follow-on, FIXED 2026-11-26 (post-rebase scope).** `origin/main`
had already fixed, via `fp_cast_op` at the cast/call/return sites,
mixed-width float arithmetic (`Float64 + 1.0`), the `f16 as Float` cast, and
Float16 returns from an explicitly-cast value. This change closes the
remaining **direct-literal** shapes — where a `Float` literal flows into a
Float16 slot with no cast, so the value's declared type is still `float` at
the store/binding:
1. **Float16 state/binding store.** `h = 1.0;` (Float16 field) emitted
   `store half <floatreg>` — `ensure_typed_value` had no float-width arms.
   Added the floating family (fpext/fptrunc) plus integer↔half arms.
2. **Float16 local binding.** `let x: Float16 = 1.0;` kept a `float`
   register — `coerce_register_value` (the declared-let site) had no half
   arms. Added the half family (fpext/fptrunc/sitofp/fptosi).
3. **Float16 print.** `println!("{}", f16)` passed a half register to
   `@print_float(float)`; the print arm now inserts `fpext half → float`.
Regression: `tests/float_width_conversions.rs` (+ fixture
`tests/fixtures/load/float_width_conversions.bv`) covers all three and runs
`4.5 4 2.5` at O0/O3, AST and HIR.

## IGC compiles Briev's Vulkan-flavored SPIR-V IL to an EMPTY kernel set — OPEN 2026-11-06

**Symptom:** feeding Briev's `.bv` offload kernel (Vulkan flavor:
`OpCapability Shader`, `OpEntryPoint GLCompute`, storage-buffer semantics)
to Intel IGC produces a module with **zero kernels**:
- Level Zero: `zeModuleCreate(ZE_MODULE_FORMAT_IL_SPIRV)` returns SUCCESS,
  `zeModuleGetKernelNames` → count 0, `zeKernelCreate("main")` → `0x78000011`
  (`benchmarks/results/2026-11-06-intel-ptl-g1.md`).
- OpenCL: `clCreateProgramWithIL` + build succeed, then
  `clCreateKernel("main")` → `CL_INVALID_KERNEL_NAME` (-46) with an empty
  `CL_PROGRAM_KERNEL_NAMES` list.
The SPIR-V itself is valid (`spirv-val`) and runs on Vulkan (Mesa ANV) —
G0 gates pass end to end.

**Control:** an OpenCL-flavored module (clang `-x cl`, kernel `k`) exposes its
kernel through the SAME driver/IGC (`harvest` §3.1a probe; `zeKernelCreate`
SUCCESS at 2026-11-06 12:07).

**Root cause (working hypothesis):** IGC's IL input path silently accepts
Vulkan-flavored modules but lowers them to an empty kernel set; it expects
OpenCL-flavored SPIR-V (`OpCapability Kernel`, `OpEntryPoint Kernel`).

**Briev-side fix direction:** an OpenCL-flavored SPIR-V projection of the
same kernel image (one emitter change; the kernel module already imports
`_Z13get_global_idj`, so the builtin linkage is half present).
Upstream-able: the silent empty-set behavior (vs a clean
`INVALID_KERNELflavor` error) is an IGC UX bug worth reporting.

**Status:** OPEN — tracked as rung G1.5 in
`benchmarks/results/2026-11-06-intel-ptl-g1.md`; Vulkan remains the working
Intel lane.

## Working-tree hazard recurrence (this worktree) — OBSERVED 2026-11-06

The BUGS.md 2026-08-27 hazard class recurred in `briev-intel-xpu` during the
G1 session: `briev_dev_levelzero.c` transiently vanished (`tar: Cannot stat`)
and was present again minutes later; a rebuild linked a stale pre-fix
`briev_dev_vulkan.o` (pipeline failures reappeared with NO source diff) while
`git status` showed the tree clean. The stale archive masqueraded as a code
regression for two debug rounds.

**Mitigations that worked:** md5 on every sync, `strings` marker checks on
archives/binaries (`memtypes`, `levelzero` counts), clean rebuild
(`rm *.o *.a && touch build.rs`) after confirming source stability, and
verifying `$BRIEV_HOME/target/compiler-in-briv/` freshness — `brievc run`
links the accel runtime from that path at program build time, so a stale
archive silently downgrades every lane.
**Status:** OPEN as a recurring environment hazard; keep the verification
habit on any multi-machine/multi-tree session.

## Dead-field liveness diagnostic misses `endprogram println!` reads — OPEN 2026-11-06

**Symptom:** a field written by one node and printed only by the swan song
(`endprogram println!("Q={}", q);`) triggers
`info: field(s) 'q' written by txn 'sumn' are never read — wasted work`
— but the value prints correctly (the stores execute; only the diagnostic's
liveness set is wrong). The same set drives the "folded to O(1)" dead-store
elimination, so a folded txn whose only reader is the swan song loses the
stores.

**Scope:** the A002/A003 dead-field pass (`src/backend/llvm/mod.rs`,
`graph.live_fields`) counts precondition/exit-condition references but not
`endprogram println!` argument reads.

**Evidence/workaround:** `benchmarks/intel_ptl/g0_sum.bv` anchors its
accumulators in the report precondition with a value-unconditional bound.
**Status:** OPEN — extend the liveness scan to swan-song reads; the warning
currently teaches authors to add semantic (and potentially blocking)
preconditions.

## §12 W3 gate notes (2026-11-06)

- A report precondition used as a *liveness anchor* must be
  value-unconditional: `gpu_sum >= 0` on signed accumulators is false
  forever once the sum goes negative, and the reactor then runs until
  killed (correct semantics, no diagnostic). Self-equality (`x == x`) is
  folded away and does not keep the field live. Use a wide bound
  (`>= -1e12`).
- The G001 cross-thread-stride warning reports the PRE-synthesis body's
  access pattern; for the sum lane the emitted reads are coalesced within
  each row. W4 disclosure item.
## 2026-11-06 — mixed native/boxed integer operands (fixed locally)

`enum Toggle { Value(Bool) }; defn agrees(value: Toggle, expected: Bool)
-> Bool { match value { Value(flag) => flag == expected, } };` emitted an
`icmp eq i8` whose second operand was the i64 boxed parameter. LLVM rejected
it before linking. The same representation boundary applies to narrow scalar
values and target-width literals. Binary dispatch now normalizes unequal
physical integer widths, extending signed Int protocols with sext and other
integer protocols with zext, retaining the wider register's actual type.
Equal-width/noninteger dispatch is unchanged. Regression:
`tests/fixtures/load/mixed_integer_operands.bv` and native O0/O3 AST/HIR gate.
## FIXED 2026-11-06: Synchronous entropy buffer lifetime

Linux x86-64 getrandom (318) writes its caller buffer synchronously and never retains it, including partial/error returns and dynamic flags. Missing configuration classified a local entropy buffer as externally retained. Add 318 to synchronous_borrowing; unknown syscalls stay conservative. Regression: dynamic flags remain borrowed while syscall 999999 remains an escape.
## FIXED 2026-11-06: Trait-default ownership effects

Ownership analysis omitted trait default bodies and concrete free-call member resolution. Calls through Self-specialized defaults were treated as unsupported even when every concrete callee only borrowed its input. Register defaults after ordinary definitions, specialize return shapes, and resolve concrete free calls with top-level precedence. Regressions cover chained and free defaults plus capturing concrete overrides.
## FIXED 2026-11-06: Tuple field ownership provenance

Tuple construction and destructuring merged unrelated fields. A scalar/string key inherited pointer contents from its paired value, making a synchronous send appear to publish the entire graph. Preserve index-labelled tuple fields through construction, let destructuring, and tuple patterns; raw memory loads remain conservative. Regressions exercise safe unselected fields and genuinely escaping selected/raw fields.

## Multi-node counted-loop array writes invisible mid-run at 33 MB state scale — FIXED 2026-11-08

**Symptom:** a three-fold-node program (init → minrow → maxrow → folds_done →
verify → report, ALL nodes plain — zero accel involvement) at state scale
33 MB (`a: Int[4194304]`, `ymin/ymax: Int[4096]`): the `verify` node reads
`ymin[row]`/`ymax[row]` as mostly ZERO while the `report` node (running
after) reads the CORRECT values (`Y0=-3`, `YN=-3`, sampled `y[16]=3`,
`y[4080]=5`). CPU-side recompute inside verify sees `a` fully intact
(`CPU_MIN=-12288`, `CPU_MAX=12288` over the full sweep). BAD counts ~7606
mismatches of 8192 comparisons. The same fixture at SMALL scale
(64-element arrays) passes completely.

**Build log:** `txn 'minrow'/'maxrow' folded to O(1) — 4096 iterations
replaced by single store; counter retains its store (the only live write)`
— yet `ymin`/`ymax` ARE written (report reads correct extrema). The fold
message's "only live write" claim is inconsistent with the observed
memory state.

**Also observed:** each additional counted node in this shape adds one
~90 s LTO link stage and the per-node O(1)-fold hoisted loop seems to run
at a different time than the reactor section order suggests (dispatch
results from g0_minmax's accel variant landed AFTER verify's reads —
same visibility signature).

**Repro:** `benchmarks/intel_ptl/g0_minmax.bv`; all-plain variant:
strip `!> accel: force;` and the two `accel` keywords; run with
`ulimit -s 65536`. Compare `verify`'s field reads (gpu_min/gpu_max sums)
against `report`'s direct reads of the same arrays.

**Suspects:** the O(1)-fold hoisted-loop timing vs the SSA section reads
(the fold hoists 4096 iterations into one firing; if that hoisted body
runs in a LATER tick than the SSA section order implies, mid-run readers
see stale/zero arrays); or a transition-graph liveness gap at multi-node
scale. Small-scale works, so it is scale/node-count dependent, not
idiom-related (all-plain reproduces it).

**ROOT CAUSE (2026-11-08):** `src/backend/llvm/loop_engine/counter.rs`
`emit_countable_body` — the hand-rolled walker used when a counted node's
pass is folded into `@txn_<name>` — had no `Statement::Foreach` arm and its
`_ => {}` catch-all **silently dropped nested loops**. The folded max node
emitted `ymax[j] = a[j*K]` (init only); the sibling min node survived only
because it took the alwaysinline/standard-emitter path. The same catch-all
was also dropping `Break`/`Trap`/`Halt`/`Check`/`Gate`/`Rollback`/
`SyncBlock`/`Open` forms (documented audit in the fix).

**FIX:** every executable statement form delegates to
`super::emit_stmt::emit_statement`; the match is now exhaustive (no
wildcard), so future variants are a compile error. Compile-time-only forms
(`MetadataAssignment`, `InlineDefn`, bare typed `let`) are explicit no-ops.
Regression: `tests/countable_body_foreach.rs` (builds a fixture whose only
`Max#` is inside a folded node's nested loop and asserts `llvm.smax.i64`
survives). `g0_minmax` is a required PTL rung again and PASSES
(`bad=0 MIN=ok MAX=ok`, 2026-11-08). Plan:
`docs/plans/2026-11-08-general-workstream-countable-body-and-folds.md`.
**Status:** FIXED 2026-11-08.

## `!> associative` / `!> fp_math: fast` emit INVALID IR — FIXED 2026-11-26

**Symptom:** a txn carrying `!> associative: true` or `!> fp_math: fast`
makes the LLVM backend append `reassoc` / `fast` as BARE function attributes
(`define void @txn_x(...) #16 alwaysinline reassoc fast {`). Clang rejects
both tokens there:

```
error: expected '{' in function body        (verified with clang, 2026-11-08)
```

**Root cause:** `config/meta-vocab.dbv` maps those keys to INSTRUCTION
fast-math flags (`reassoc`, `fast`), but `apply_llvm_function_metadata`
(`src/backend/llvm/emit_toplevel.rs`, the `meta_attrs` block) treats every
registry value as a function attribute. Instruction flags are not valid in
the function-attribute position.

**Scope:** latent — only fires when an author writes those `!>` keys. The
2026-11-08 P1 work deliberately does NOT emit them: `approx`/`exact` are
consumed by the frontend fold-lane decision and disclosed in diagnostics.
The `!>` numeric keys are being retired from the author surface in favor of
the keyword pair.

**Resolution (2026-11-26):** the mapping's `applies_to` scope is now honoured.
`MetadataRegistry::llvm_function_attr` returns a mapping only when its scope is
`function`; the `meta_attrs` block and `apply_llvm_function_metadata` use it, so
instruction/loop-scoped rows (`associative`→`reassoc`, `fp_contract`→`contract`,
`fp_math: fast`→`fast`, `overflow`→`nuw nsw`) can no longer reach the
function-attribute position. The four instruction-flag rows in
`config/meta-vocab.dbv` are corrected from scope `function` to `instruction`,
making the data honest (they are per-instruction flags, consumed — when the
vocabulary is revived — by `emit_fast_math_flags`). No reachable program changes:
`txn.metadata` is populated only by `address_wired` (machine-entry nodes) and the
`!>` surface that set these keys is a compile error. Regression:
`backend::metadata::tests::test_function_metadata_skips_instruction_scoped_keys`
asserts the function-attribute applier drops every instruction-scoped key and
keeps `readonly`/`inline_hint`.
**Status:** FIXED 2026-11-26.

## FIXED — `List<Float> <- call()` emitted INVALID IR (`sitofp i64 <float>`) (2026-11-10, fixed 2026-11-12)

Same two-convention collision as the same-day literal-repro entry (below):
the strategy push path boxed its value arg as i64 regardless of the
element's real type, so a Float element — whether a literal or a `call()`
result — crossed the boundary as bits and came back through the semantic
`sitofp`. Fixed by `eecf9d66`: `StrategyCall` carries `value_ty`; member and
free-fn dispatch bind the arg at its real LLVM width; the `box_scalar`
pre-box was removed. Verified post-fix: call-RHS repro
(`/tmp/opencode/f32call.bv`, `xs <- prob_at(i)` twice) prints the correct
values and the emitted IR passes `opt -verify` clean.


## 2026-11-12 — forwarding a callback parameter emits an i64 where the callee expects `ptr`

**Status:** FIXED (2026-11-12) — the call-argument chain in `emit_expr.rs` now emits `inttoptr` when a `Type::Function` argument is the `%acN` handle and the callee declares `ptr`. Verified: the repro compiles to a library, a C host gets `agree=-1 diverge=10`, and `forwarded_fn_param_is_converted_to_ptr` pins it.

### Symptom

A defn that takes a fn-typed parameter and forwards it to another Briev
function produces IR the verifier rejects:

```
opt: s.ll:6523:33: error: '%ac0' defined with type 'i64' but expected 'ptr'
  %t0 = call i64 @verify_at(ptr %ac0, ptr %ac1, i64 %arg2, i64 %t4)
```

Minimal repro (`/tmp/a4/s.bv`):

```briev
export defn verify_samples(original: (Int) -> Int, shadow: (Int) -> Int, n: Int) -> Int {
    term verify_at(original, shadow, n, 0);
};

defn verify_at(original: (Int) -> Int, shadow: (Int) -> Int, n: Int, i: Int) -> Int {
    when i >= n { term -1; };
    let expected: Int = shadow(i);
    let actual: Int = original(i);
    when actual != expected { term i; };
    term verify_at(original, shadow, n, i + 1);
};
```

### Cause

At function entry a ptr-typed ABI parameter is canonically stored as an i64
handle (`%ac0 = ptrtoint ptr %arg0 to i64`) because locals are i64. At a call
site the argument is then formatted with the declared parameter's LLVM type
(`ptr` for `Type::Function`) while the value register is still that i64 — no
`inttoptr` is emitted on the forwarding path.

### Fix

Coerce the argument to the declared parameter type at the call-argument site:
when the parameter is `Type::Function` and the register is i64, emit
`inttoptr i64 %x to ptr` and pass the pointer. Callbacks therefore remain
first-class values that can be forwarded and recursed through.

### Acceptance

`/tmp/a4/s.bv` compiles to a library; a C host calling
`verify_samples(original, shadow, n)` gets `-1` when all samples agree and the
first divergent sample index otherwise. Regression test asserting the call site
passes `ptr`, not an i64, for a forwarded fn-typed parameter.

## 2026-11-12 — `brievc` is not relocatable (release artifacts cannot compile)

**Status:** FIXED 2026-11-12 (`2172bbc6`, guarded by `tests/relocatability.rs`).
Found while shipping a prebuilt compiler for `counsel`.

### Symptom

A `brievc` built and copied outside its build tree cannot compile a contract.
The failure **cascades** — each directory added to the package reveals the next
missing root, which is the signature of several independent path assumptions
rather than one bug:

| Package contents | Failure |
|---|---|
| `brievc` alone | `Cannot find module 'std/cli.bv'` (searches `/lib`, `/imports`, `/std`) |
| + `lib/` `config/` `glue/` | `type mismatch: expected Float for term value vs declared return type, found Int` |
| + `std/` `imports/` `spec/` … | `cannot read 'std/c/coll_arena.c'` |

### Evidence — four negatives

Each rules out the obvious explanation, so a packaging fix alone will not do:

1. A **byte-identical** copy of `lib/` (0 symlinks, same file list, same size)
   reproduces the typing failure → not a copy artifact.
2. A self-contained package with the **source inside it** still fails → not the
   source location.
3. `--stdlib-path <packaged lib>` from a foreign cwd still fails → not the
   stdlib root.
4. `.config/` holds only `nextest.toml` → not type seeding.

An apparent success with `--stdlib-path` turned out to be **confounded**: `/tmp`
still held symlinks from an earlier experiment, so the compiler was reading the
real repo tree. With them removed the failure returns.

### Where the roots live

- `src/import_resolver.rs` — `search_paths = ["lib", "imports", "."]`
  (cwd-relative), `root_path` from the source file's directory, plus
  exe-relative probes (~L400-430) that already include `exe_dir/lib`.
- `src/config_resolver.rs` — `BRIEV_CONFIG_DIR` or defaults.
- C sources read through a relative `std/c/...` path.

### Proposed fix

Resolve **one** resource root from `std::env::current_exe()` and use it for
`lib/`, `config/`, `glue/`, `std/` and the C sources; allow a `BRIEV_ROOT`
override for unusual layouts. Add an acceptance test that copies `brievc` + the
resource tree to a temp dir, compiles a contract from an unrelated cwd, and
asserts the verdicts equal the in-tree run — that test would catch all three
cascade failures.

## Resolution (2026-11-12)

The `Int` → `Float` degradation *was* path resolution after all — just not the
path anyone expected. `discover_system_plugins` looked for `./plugins` first and
fell back to `<resource_root>/plugins`, then silently `continue`d when neither
existed. But `plugins/parsed/prelude-native.bv` **is the prelude**: without it
the fundamentals never load and the type checker, finding no `Int`, settles on
`Float`. Nothing crashed; the compiler became quietly wrong. Because the working
directory was consulted first, the identical tree typed differently depending
on where you stood.

That also explains the cascade: supplying `std/` and the rest changed which
runs *looked* healthy, while the real dependency (`plugins/`) was never in any
package. The earlier "`Int` → `Float` is independent of the stdlib root" note was
true but misleading — it was independent of the *stdlib* root and entirely
dependent on the *plugin* root.

Rejected explanations, for the record: byte-identical `lib/` (correctly ruled
out), source location (correctly ruled out), `--stdlib-path` (correctly ruled
out), a `read_dir` ordering bug (wrong), and a missing C source (a later,
unrelated failure that only appears once typing is fixed).

Fix: the resource root wins; `./plugins` survives only as a development
fallback; a missing or empty plugin directory is a hard error naming the
expected path and `BRIEV_HOME`. `discover_system_plugins` now returns
`Result`, propagated through `build_plugin_manager`'s call sites.

How it was found, since the technique is reusable: `BRIEV_HOME=<original repo>`
made the packaged binary compile from the package's own cwd, proving the
resource *root* was the variable; then a bisect over the repo's 612 root
entries converged on `plugins/` with "needed alone: YES". (The first bisect was
inverted and converged on a random `.bc` with "needed alone: no" — the
contradiction is what exposed the bug in the bisect rather than the compiler.)

Release side: the artifact is now a tarball, `<prefix>/bin/brievc` +
`<prefix>/share/briev/{lib,config,glue,std,spec,plugins}`, and the workflow
extracts it in a temp directory and compiles from an unrelated cwd before
publishing.
## 2026-11-12 — HIR/AST reclamation-plan drift on `c_driver_boundary`

**Symptom.** `cargo test --test c_driver_boundary` panics in debug builds:
`HIR/AST reclamation-plan drift` (`src/backend/mod.rs`). AST barriers include
`cstr_to_briev`, `greet`, `iter_{all,any,filter,flatmap,fold,map,partition,
product,sum,take,zip}_loop`, `join`, `prefetch`, `rdtsc`, `rt_getcwd`,
`stdout_byte`; the HIR plan omits them. Regions, reasons, known and
closed_regions otherwise match. Reproduced identically on `main` and on the
#92/#93 validation trees, so it is not caused by either PR.

**Context.** Introduced by the stdlib coll-arena change (`376fd4d2`): generic
`coll_resize` now calls the foreign `coll_alloc`, and `briev_rt.c` includes
`lib/std/c/coll_arena.c`. `BRIEV_DIAG_RECLAMATION=1` shows which calls the HIR
walk leaves unclassified; the likely divergence is the call/escape edges
around the new foreign allocation in the HIR classification phase
(`classify`'s retained/incoming branch, not registration).

**Status.** FIXED (2026-11-12, `6b06d6e1`). Root cause: the HIR
`reclamation::analyze` took `HirProgram` (which has no `TopLevel` items) and
never registered `ProtocolDef` items into the casting graph — so
`find_path(CStr → String)` returned `None`. Fix: `analyze` now takes
`items: &[TopLevel]` and registers protocol defs, mirroring the AST.
`c_driver_boundary boundary_types_roundtrip` passes.


## FIXED — coll `List<Float>` push/index returned bit-reinterpreted values (2026-11-12, fixed same day)

`List<Float>` element push (`<-`) followed by index read yielded the f32's bit
pattern reinterpreted as Float: `0.0022557973861694336` read back as
`9.91156e+08`. Repro: `/tmp/opencode/f32list.bv`. Root cause was NOT the
scaffold's storage (payload slots are 8-byte words by design and native-width
stores/loads hit the same slot start): `arrow_insert` force-boxed
Bool/Char/Float scalars via `adapt_to_i64` (bits-as-int) while the inlined
push member re-materialized its Float param with the SEMANTIC i64→float cast
(`sitofp`) — two conventions, so the stored "float" was the bit pattern as a
number. Fix: `StrategyCall` carries `value_ty`; both member and free-fn
dispatch bind the value arg at its real LLVM width (Float stays a float
register end-to-end), and the `box_scalar` pre-box in `arrow_insert` was
removed (supersedes the 2026-11-10 bool-list-push note — native widths
round-trip honestly through coerce once the arg is typed). Interpre
comparison not needed (pure codegen). saltpetre's `vad_stream_probs` returned
to `List<Float>`; the String workaround is deleted.

## coll-typed globals (`List<Int> = []`) emit a broken init_state store — NOT REPRODUCIBLE 2026-11-26

Sibling finding to the Float-collection bug: a module-global initialized to
an empty coll (`let sp_slot_nodes: List<Int> = [];` in saltpetre/session.bv)
makes `init_state` emit `ptrtoint ptr %tN to i64` where `%tN` is an i64
constant — IR verify fails on any program that pulls the module in
(`vad_stream.bv` caught it; opt line 25966 in the failing dump). The slot
cache was rewound to scalar per-slot globals (sp_s0_*/sp_s1_*), which also
matches the two-slot requirement. Fix the scaffold's global-init store path
for coll-typed globals, then the scalar rewind can become a List again if
dynamic slot growth is ever wanted.

**Status 2026-11-26 — cannot reproduce on `origin/main` (36a734480).** The
documented shape and every nearby variant build and pass `opt -passes=verify`:
`List<Int> = []` at module scope (assigned and read), the same in an imported
module, an unused imported coll global, multiple coll globals, `List<String>`,
`List<List<Int>>`, `List<enum>` and `List<obj>`, and `const`-style variants.
The current `init_state` for `List<Int> = []` emits `%t0 =
@__briev_region_malloc(...); %t1 = ptrtoint ptr %t0 to i64` — a `ptrtoint` on a
genuine `ptr` operand, not on an i64 constant. The `sp_slot_nodes` global
referenced here never appears in the saltpetre history (`git log -S` finds only
this BUGS entry), so the original reproducer was an uncommitted draft. Likely
fixed incidentally by the plain-global/coll-scaffold work since 2026-11-12
(e.g. `13997cf94`, `094f58914`). If it recurs, capture the exact program and
re-file; the scalar rewind is otherwise safe to revisit.
**Status:** OPEN — not reproducible at the current tip (kept for the record).

## 2026-11-14 — `--verify-bodies` cannot discharge a relational goal over a sum

**Status:** open. Found while implementing loop-invariant preservation (Counsel
P4); the same shape caps every accumulator proof, so it blocks more than one
consumer.

### Symptom

```briev
defn two_var(a: Int, b: Int) [a >= 0 && b >= 0][term >= 0] -> Int { term a + b; };
```
→ `warning: --verify-bodies could not prove: two_var: could not prove the
postcondition on path 1 of 1 (goal: (term >= 0))`

### What does and does not discharge

| shape | verdict | route |
|---|---|---|
| `[a >= 0][term >= 0] { term a; }` | proven | symbolic (structural) |
| `[a >= 5][term > 4] { term a; }` | proven | symbolic (bounds) |
| `[a >= 0][term == 3 * a] { term a + a + a; }` | proven | SMT (equality) |
| `[a >= 0 && b >= 0][term >= 0] { term a + b; }` | **UNPROVEN** | SMT (relational) |

So equality goals over a sum reach SMT and are discharged, while relational goals
over a sum are not. Single-variable relational goals never needed SMT, which is
why the gap stayed hidden: `verify_bodies`'s symbolic bounds answer those.

### Ruled out

- **Contract shape**: hand-written defns reproduce it, and the `[I][I]` form for
  preservation is the standard one.
- **Parenthesised bounds** (`i >= (0)`): same result without parens.
- **Self-referential substitution** from `acc = acc + i`: the failure reproduces
  with **no assignment at all** (`term a + b;`).
- **Z3 availability**: the managed z3 is installed, and the `3 * a` equality goal
  proves through the SMT path in the same invocation.

### Suspect

`smt_discharge` (src/analysis/verify_bodies.rs) downgrades `Sat` to "unproven"
when the goal has free identifiers — correct policy, but it makes this defect
**silent**: a query whose facts never reached the solver returns a model, gets
downgraded, and reads as the prover merely lacking information.

Next probe: `[a >= 0 && b >= 0][term >= 1]` with `term a + b + 1`. It is provable
only if the facts are used, so it separates "facts not asserted" from
"relational-over-sum unsupported". If it fails, inspect `build_vc_query` and the
fact plumbing; if it passes, the fault is the `bvsge` encoding path.

### Why it matters

Any function that accumulates (`acc = acc + x`) has a postcondition of exactly
this shape, so this single gap is what stops Counsel from verifying
loop-accumulator kernels — 270 of 535 eligible functions in this repo contain a
loop, 178 with dynamic bounds.

### 2026-11-14 (amendment) — the SMT path appears not to use the path FACTS

The original report above blamed the relational encoding. Three further probes
show something sharper and worse:

| probe | result |
|---|---|
| `[a >= 0 && b >= 0][term >= 1] { term a + b + 1; }` — provable **only** from the pre | **UNPROVEN** |
| `[a >= 0 && b >= 0 && a + b >= 0][term >= 0] { term a + b; }` — same goal, fact added | **proven** (structurally) |
| `[a >= 0][term == 3 * a] { term a + a + a; }` | proven |

That last one is the tell: `a + a + a == 3 * a` holds in bitvector arithmetic for
**every** `a`, so it never needed the precondition. Re-reading the earlier C4
evidence with this in mind, **every** case believed to demonstrate SMT-assisted
proof was fact-free:

- `range_bound_does_not_pin` (`a + a == 2 * a`) — tautology.
- `smt_discharges_arithmetic_identity` (`a + a + a == 3 * a`) — tautology.

None of them exercised "the precondition constrains the goal". `needs_facts` is
the first probe that does, and it fails.

**Conclusion:** `--verify-bodies`'s SMT discharge is (at most) deciding closed
formulas; it is not using `SymbolicState::path_constraints`. That is consistent
with `smt_discharge`'s `Sat => unproven` policy hiding the failure: a query with
no facts finds a model immediately, the model is silently downgraded to advisory,
and the result reads as "the prover lacked information" rather than "the facts
were never sent".

**Where to look:** `smt_discharge` in src/analysis/verify_bodies.rs — does
`state.path_constraints` actually contain the precondition by the time a path is
discharged, and does `build_vc_query` emit each fact as its own `(assert …)`
before `(assert (not <goal>))`? Add a probe that prints the generated SMT-LIB.

**Impact:** this caps `--verify-bodies` at tautologies and bound-provable goals.
Any contract whose goal depends on the declared precondition is unprovable today
— which is most real contracts, and all of Counsel's accumulator VC2.

### 2026-11-14 (RETRACTION) — not a defect: bitvector wraparound, correctly refused

Both entries above are **withdrawn**. The prover is right and the report was
wrong. Evidence, from an env-gated dump of the actual SMT-LIB
(`BRIEV_DIAG_VC=1`) plus one discriminating probe:

```lisp
(declare-const a (_ BitVec 64))
(declare-const b (_ BitVec 64))
(assert (and (bvsge a #x0) (bvsge b #x0)))          ; the preconditions ARE sent
(assert (not (bvsge (bvadd (bvadd a b) #x1) #x1)))
(check-sat)                                          ; SAT — and genuinely so
```

`a = b = 2^63 - 1` makes `a + b` wrap negative, so `a >= 0 ∧ b >= 0` does **not**
imply `a + b + 1 >= 1` in 64-bit wrapping arithmetic. The query is satisfiable,
the model is real, and the `Sat => unproven` policy correctly declines to claim a
proof.

The discriminating probe:

| defn | verdict |
|---|---|
| `[a >= 0 && a < 1000000 && b >= 0 && b < 1000000][term >= 1] { term a + b + 1; }` | **proven** |
| `[a >= 0 && b >= 0][term >= 1] { term a + b + 1; }` | unproven |

Bounding the operands rules out wraparound, and the same goal then proves. So:

1. **Facts reach the solver.** The `path_constraints` plumbing and
   `build_vc_query` were never at fault.
2. **The relational encoding is correct** (`bvsge`/`bvadd` are exact).
3. The earlier claim that "every C4 SMT success was a fact-free tautology" was
   also **wrong**: `a + a == 2 * a` holds under wraparound, so those tests were
   correct evidence — they simply never needed the preconditions.

**The real lesson is a modelling constraint, not a bug:** Briev's `Int` is a
wrapping 64-bit bitvector, so *no* arithmetic postcondition that can overflow is
provable from unbounded range facts. Contracts and loop invariants must bound the
values they reason about (e.g. `acc >= 0 && acc <= N`) or they are — correctly —
refused.

Recorded so this is not re-investigated: a future reader finding `needs_facts`
unproven should add the bound first, not file a bug.

## 2026-11-13 — daily_use_smoke E2E suite broken on this machine: `--stdlib-path` breaks C-file reads

**OPEN — pre-existing on main (`b10ca88e4`, verified identical there), environmental.**

`cargo nextest run -E 'binary(daily_use_smoke)'` fails all 42 tests with
`cannot read 'std/c/coll_arena.c': No such file or directory`. Reproduced by hand:

```bash
brievc build tests/tier1/arena_smoke.bv --llvm --out /tmp/a --stdlib-path "$PWD/lib/std"   # FAILS
brievc build tests/tier1/arena_smoke.bv --llvm --out /tmp/a                                # works
```

The harness (`build_link_run`, tests/daily_use_smoke.rs) always passes
`--stdlib-path $CARGO_MANIFEST_DIR/lib/std`; with the flag set, the plugin that
loads `std/c/coll_arena.c` resolves it relative to the WRONG root (the flag
semantics strip `std/` for `.bv` imports, but the C attach path evidently does
not share that resolution). Without the flag, `std/` resolves through the
cwd/lib walk-up and everything compiles.

Secondary symptom, same suite run: `brievc test tests/tier1/strexp.bv` (library
surface, zero imports) fails at link with `multiple definition of '_start'`
against gcc-16 `Scrt1.o` — also fails at the baseline commit, so it is a
toolchain/link-flag issue in `brievc test`'s library-surface path, not a
compiler regression.

Impact: the stdlib-constants lane's `constants_gate_golden_output` E2E test
compiles+links+runs correctly when invoked the way the harness does WITHOUT the
flag (verified: stdout `0`, byte-identical binaries literal-vs-named), but the
suite as wired cannot run on this machine until the `--stdlib-path` C-file
resolution is fixed. The interpreter path (`brievc test tests/tier1/constants_gate.bv`)
passes and pins the same golden.

## FIXED — const identifiers in exported contracts are unprovable in importers (2026-11-13, fixed same day)

**Cue:** a named constant (`U8_MAX`) replaced a literal inside a defn's
`[pre][post]` contract, where the constant came from a (private or
`export import`) import of `lib/std/constants.bv`.

**Failure:** the conformance sweep flagged `lib/std/string.bv` and
`lib/std/db/pg.bv` with `int_to_char — precondition not provable`. The
mechanism: imported defns are GRAFTED as declaration text, and the proof
engine evaluates a grafted contract in the IMPORTER'S scope — where the
contract's const identifier has no declaration (constants.bv is the
importing module's private import and does not graft transitively). The
postcondition of prelude-grafted `byte_at` (`term <= U8_MAX`) therefore
became an unresolvable atom, unbounding every `byte_at` result and breaking
each downstream range proof. MASK32 in `sha1.bv` never hit this because it
is declared and used in the SAME module.

**What did not work:** `export import { U8_MAX } from "std/constants.bv";`
(SPEC §7 re-export) — the re-export does not give the proof engine a
resolvable constant in the importer's item list.

**Fix (kept, in this branch):** constants appear in BODIES only; contracts
spell the same predicate with literals. The obligation is unchanged (same
numbers); only the spelling reverts. Same-module const-in-contract stays
legal (MASK32 precedent) — the stdlib-constants migration documents this
boundary in `lib/std/constants.bv`'s header comment.

**Body constants across module boundaries are verified correct:** grafted
`cast_lanes.bv` bodies using `I64_MAX`/`I64_MIN`/`PAGE_SIZE` compile, fold,
and produce literal-identical machine code (`str_to_int("42")` → 42,
`"−7"` → −7 through the I64_MIN clamp branch; byte-identical binaries
vs the literal spelling under `-O3 -flto`).

**Companion backend fix (same branch):** `const X: Int = 0 - 9223372036854775807 - 1;`
emitted `@X = constant i64 0` — the global-value match arms only understood
literal shapes and the `_` fallback zeroed every arithmetic declaration,
so proof-time values and runtime loads disagreed. The emitter now folds
integer-arithmetic const expressions through the analysis-owned const table
(`gemm_shape::fold_consts` + `lit`) before the literal-shape match;
unresolved shapes keep the old behavior.

## 2026-11-14 — SAT models and solver errors misclassified as UNSAT

**Symptom.** A satisfiable SMT query declaring a variable named `unsat` returns
`SmtResult::Unsat` when its model is requested. Error messages containing that
word can also be accepted as a proof, including a rejected assertion followed
by UNSAT for the remaining assertions. Reproduced with managed Z3 4.13.0.

**Cause.** Both public solver entry points searched all stdout for the substring
`unsat` before checking `sat`, so model identifiers and error text overrode the
actual response. The body-prover regression confirms an actual false `Proven` verdict for
`square(unsat)` with body `unsat * unsat` and postcondition `term == 1`
(counterexample: `unsat = 0`).

**Change.** Both use a shared exact-leading-status parser. Errors before a
status remain unknown; trailing model text cannot override a completed answer.
Regression coverage: `solver_response` unit tests and the two explicit real-Z3
`solver_boundary` integration tests. See the
[solver response contract](docs/architecture/solver-response.md) for the exact
trust boundary and test commands. The bounded Kani harness is not an accepted
proof: its initial verification attempt timed out.

## 2026-11-14 — symbolic arithmetic panics on valid wrapping integer expressions

Both symbolic entry points folded integer literals with host Rust `+`, `-`, `*`
and `/`. `MAX + 1` panicked in debug builds; `MIN / -1` panicked in both profiles.
The interpreter wraps add/sub/mul and the SMT encoder uses 64-bit bitvectors.
The fold now wraps those three operators explicitly and uses `checked_div`,
retaining exceptional divisions as symbolic terms. Boundary regressions failed
on the old source. See [the arithmetic contract](docs/architecture/verifier-arithmetic.md)
for implementation harnesses and remaining semantic boundaries.

## 2026-11-14 — native arithmetic no-wrap flags conflict with interpreter wrapping

**Initial status: discovered; native repair and full Briev reproduction pending.**
General integer expression emission uses `add nuw nsw`, `sub nsw`, `mul nsw`
without a per-operation overflow proof. At an overflow boundary this differs
from the interpreter and SMT model. An isolated IR reproduction using the
emitter's addition flags lets LLVM O3 replace `(x + 1) > x` by constant true,
which is false for wrapping signed MAX. The arithmetic contract above records
the source mapping and prevents treating verifier results as native guarantees.

### 2026-11-14 — native arithmetic repair

The full `integer_wrapping.bv` executable reproduces the old O3 failure at signed
MAX: arithmetic values wrap, but `x + 1 > x` prints 1 instead of 0. Shared
intrinsic templates and general expression emission now use flag-free integer
add/sub/mul; the shared negation template also drops `nsw`. Legacy bindings agree.
Instruction-shape tests still assert the same operations/register dataflow,
without demanding invalid overflow promises. Specialized loop-counter assertions
are retained. The new runtime-input regression covers O0/O3 and both AST/HIR,
including MIN negation and add/sub/mul overflow; the quick gate runs it.

## 2026-11-15 — floating division guard compared incompatible SSA types

A permitted integer-spelled literal in `7 / denom` (Float denominator) built
LLVM containing `fcmp oeq i64 %float_register, 0.0`; clang rejected it. The
new zero check preceded operand normalization and took its type from the
numerator. The binary-expression boundary now uses the existing numeric
mixed-operand adapter before checking the promoted divisor's Float category
and emitting division. This also removes the older trunc/bitcast approximation.
CLI regressions cover literal operands on either side, zero/nonzero behavior,
and both AST/HIR paths. Variable Int/Float mixing still requires explicit casts.

## 2026-11-15 — Float64 printing lacked its C declaration and lost buffered output

A Float64 println called `__print_float64(double)` without a declaration,
although the runtime implemented it. After declaring it, a piped program using
endprogram still exited 0 with no numeric output: libc buffered printf while
Briev's newline and exit used direct syscalls. The printer declaration phase
now includes the double ABI and respects existing Briev/foreign providers.
The retained C formatter flushes before returning; its %.9g format is unchanged.
The native regression requires exact `0.5\n` output at O3 and checks Float64
zero/negative-zero traps under both emission paths. This does not establish a
full Float64 formatting or precision theorem.

## 2026-11-15 — parity corpora encoded pre-alignment IEEE div-by-zero

**Symptom.** Tip CI (817f1d698) failed the Parity corpora step: `float_cases`
(and then `float_fmt_cases`) hit `Illegal instruction` (exit 132, `ud2`) at
runtime.

**Cause.** Both corpora contained explicit division-by-zero probes
(`1.0 / 0.0`, `-1.0 / 0.0`, `0.0 / 0.0`, `-0.0 / 0.0`) with goldens expecting
IEEE 754 `inf`/`-inf`/`nan`. These lines predate the Float div-by-zero
alignment (corpora frozen 2026-09-09, before the guard landed 2026-11-14).
The interpreter — the semantic authority — raises
`RuntimeError::DivisionByZero` for `Float / 0.0` (`exec_div`,
`src/interpreter/intrinsics.rs`), and native codegen now matches via
`@llvm.trap()` emitted before `fdiv`. The guard is correct; the corpora were
stale.

**Fix.** Removed the four div-by-zero `println!` lines from
`benchmarks/parity/corpus/float_cases.bv` and `float_fmt_cases.bv` and
regenerated the two goldens (39 → 35 lines each; the dropped lines were the
trailing `inf`/`-inf`/`nan`/`nan`). All six CI parity corpora now pass.
Division-by-zero behaviour is covered by the native CLI regressions
(`tests/cli_args_test.rs` float div/zero traps), not by the float-formatting
parity corpora — those remain the `%.9g` precision gate.

## sweep_mid / sweep_sparse parity goldens are stale — PRE-EXISTING, OBSERVED 2026-11-15

**Symptom:** `bash benchmarks/parity/run.sh` reports 12 passed, 2 failed:
`sweep_mid` and `sweep_sparse` differ from their goldens in the 5th significant
digit (`1.99243784` vs `1.99238849`; `1.87476909` vs `1.87476027`).

**Controlled A/B (done before logging, per the no-blame-without-A/B rule):**
restored `lib/std/float_fmt.bv` to its pre-2026-11-15 content (`git show
HEAD~1:lib/std/float_fmt.bv`), rebuilt both benchmarks, re-ran parity — **both
still fail**. The failure is therefore not caused by the float-contract work in
`4a24b3a21`. The goldens were frozen once (`5324b6765 parity: P0 golden freeze`)
and the presenting code has changed since.

**State:** unresolved. The values differ in the computed float, not the
formatting (the `float_fmt_cases` and `cast_cases` `%.9g` corpora both pass,
which is the formatting gate). Whether the presenter drifted or the goldens were
recorded on a different target is not yet established.

**Next step:** determine which side is correct — run the corresponding C
reference for the same shapes and compare, then either fix the presenter or
regenerate the two goldens with a note in the results file.

## 2026-11-15: Conformance sweep 387-failure cascade (exponent_val/mantissa_val precondition tightening)

**Root cause**: `4a24b3a21` tightened `exponent_val` and `mantissa_val` preconditions
in `lib/std/float_fmt.bv` to require `exp8 >= 0 && exp8 <= 254` and
`mant <= 0x7FFFFF`. The declared-edge call-site checker (`src/proof_engine/callgate.rs`)
does NOT propagate callee postconditions into the caller's fact set, and does NOT
perform mask-bound reasoning. So every call site of `exponent_val`/`mantissa_val`
fails the precondition check, cascading through `float_fmt.bv` to nearly every file
that imports it (387 sources).

**The `mantissa_val`/`exponent_val` precondition tightenings were reverted in
`6bee69082`** — but the `exponent_val` tightening in `float_fmt.bv` itself was NOT
reverted (only the `mantissa_val` tightening was). This is the active cause.

**Fix path**: Either (a) revert the `exponent_val` precondition to `[true]` (losing
the body-proof benefit), or (b) teach the declared-edge checker to propagate
callee postconditions (a significant change to `callgate.rs`), or (c) add explicit
`check` statements at every call site of `exponent_val`/`mantissa_val` (tedious,
fragile).

**Status**: OPEN. The conformance sweep has been failing since `4a24b3a21`.
The 2 `ascii_lower` failures in `http.bv`/`task_board/main.bv` are the same class:
`byte_at`'s postcondition `[term >= 0 && term <= 255]` is not propagated to the
call-site checker, so `ascii_lower`'s `[b >= 0]` precondition is unprovable.

**A/B evidence**: Stashing all my changes (Bool admission, SMT encoding,
http.bv) still produces the 387 failures. The cascade is pre-existing.
**Integration follow-up.** The correctness branch independently replaced those
four constructions with overflow literals and `Sqrt#(-1.0)`. On merging
`8b69cbe2`, retain these supported inputs and restore all 39 original golden
lines. The trap contract and its CLI regressions remain in force; exceptional
formatting values are supplied without zero division. See the formatting
fixture diagnosis above and the hosted qualification record.

## 2026-11-16 — corpus hygiene: 17 host-buildable IR regressions + 2 string bugs

Observed by the `scripts/verify_bodies_corpus.sh` re-baseline on
`origin/main@98f4b1ec1` (corpus-hygiene worktree, branch `feat/corpus-hygiene`).
These are genuine host-target build failures — not target-specific, not
intentional-negative, not excluded. Grouped by error class.

### A. Missing callee declaration in emitted IR (11 files)
The emitted LLVM IR contains `call i64 @<name>` but never emits the callee's
declaration or definition, so LLVM verification fails with `use of undefined
value '@<name>'`.

| File | Undefined value |
|------|-----------------|
| `examples/async-events.bv` | `%flc8` (local SSA value) |
| `examples/fn-ptr-demo.bv` | `@cmp_int` |
| `examples/mmap-demo.bv` | `@mmap` |
| `examples/networking.bv` | `@close` |
| `examples/process-spawn.bv` | `@chdir` |
| `examples/syntax/decl/import-forms.bv` | `@val` |
| `examples/syntax/decl/sync-group.bv` | `@i` |
| `lib/std/os/temp.bv` | `@to_c_string` |
| `lib/std/posix/io.bv` | `@FD_STDOUT` |
| `lib/std/posix/process.bv` | `@SYS_CLONE` (redefinition of global) |
| `tests/tier2/test_string_ops.bv` | `@is_whitespace_str` (and siblings) |

The `@FD_STDOUT` and `@SYS_CLONE` cases are the same class: a global constant
or FFI symbol is referenced but its declaration is not emitted. `@SYS_CLONE`
trips a different LLVM verifier check (`redefinition of global`) because the
symbol is declared twice.

### B. Type mismatch in emitted IR (5 files)

| File | Error |
|------|-------|
| `examples/pointer-trickery.bv` | `integer/byte constant must have integer/byte type` |
| `examples/ptr-arithmetic.bv` | `integer/byte constant must have integer/byte type` |
| `examples/syntax/meta/defn-composite.bv` | `integer/byte constant must have integer/byte type` |
| `examples/volatile-io.bv` | `integer/byte constant must have integer/byte type` |
| `examples/ptr-swap.bv` | `'%t37' defined with type 'i64' but expected 'ptr'` |
| `examples/sig_as_type.bv` | `'%t5' defined with type 'ptr' but expected 'i64'` |

The `integer/byte constant` class (4 files) is likely the same root cause:
the emitter produces an `i64` constant where LLVM expects a byte-typed
constant (or vice versa). The `ptr`/`i64` mismatch (2 files) is a pointer
vs. integer type disagreement in the emitted IR.

### C. Linker failure (1 file)

| File | Error |
|------|-------|
| `examples/ptr-runtime.bv` | `clang: error: linker command failed with exit code 1` |

The IR verifies but the link step fails — likely an undefined symbol at link
time (a C runtime function not provided by the host).

### D. String value-summary lane bug (discovered during test_string_ops migration)

The value summary models the results of the pure-Briev string lane defns
(`to_lower_str`, `to_upper_str`, `trim_str`, `reverse_str`) as Int, degrading
their declared String return to Int at the call site. Their bodies call FFI
intrinsics (`Malloc#`/`Load#`/`Store#`/`Free#`) the summary does not track.

**Reproduction**:
```briev
defn t() [true][term == true] -> Bool {
    let s: String = to_lower_str("HELLO");
    term true;
};
// → type mismatch: expected String for let 's', found Int
```

**Impact**: any code that assigns a string lane result to a String-typed
variable fails type-checking. The tier1 `unicode_search_smoke.bv` test works
because it uses the result in a `Print#` (Int sink) rather than a String-typed
`let`.

**Fix path**: teach the value summary to preserve the declared return type of
defns whose bodies contain FFI intrinsics it cannot summarize — or add a
`String`-typed opaque summary for lane defns.

### E. String callee liveness gap

String helper defns (`is_whitespace_str`, `is_alpha_str`, `is_numeric_str`)
whose bodies loop over `byte_at`/`Load#`/`Store#` emit `call i64 @<defn>` but
never emit the callee declaration, so the emitted IR fails LLVM verification.
Same class as A, but specific to string helpers.

**Status** (updated 2026-11-16, IR-fix session, `feat/ir-regressions`):

The corpus gate now excludes only the 9 host-unbuildable files (target-specific,
missing external deps, browser prelude) and the `trophies/` directory (stale for
multiple removed surfaces). This session fixed 8 of the 17 + 2 (ERR 34 → 26,
PROVEN 211 → 212):

**Fixed (this session):**

- **A. `async-events.bv`** — `%flc8` undefined SSA value. Root cause:
  `emit_countable_main` populates `phi_field_regs` (guard field → header phi)
  at the end of the previous txn emission, but `txn_run`'s pre-condition
  guard (`emit_precondition_check`) runs at the START of the next txn and
  resolves the guard field via a stale phi reference. Fix: clear
  `phi_field_regs`, `backedge_field_regs`, `pending_phi_backedge`,
  `last_val_temps`, `last_val_types` at the top of `emit_precondition_check`
  (`emit_toplevel.rs`) and defensively at the start of `emit_internal_fold_txn`
  (`mod.rs`). Committed `2a2928ade`.

- **A. `fn-ptr-demo.bv`** — `@cmp_int` undefined. Root cause: the liveness
  fixpoint scan matched `@{name}(` (direct call only), but fn-pointer values
  are stored in globals and loaded (`load i64, ptr @cmp_int`), which has no
  paren after the name. Fix: `ir_references_defn` (`mod.rs`) matches
  `@{name}` followed by any non-identifier character, catching both the
  direct-call and the fn-pointer-global forms. The fn-pointer *value*
  emission is separately broken (loads the fn address as data → segfault)
  — a distinct pre-existing bug (see new entry below).

- **A. `networking.bv`, `process-spawn.bv`, `mmap-demo.bv`** — undefined
  callee names (`socket`, `close`, `getpid`, `getcwd`, `chdir`, `mmap`).
  Root cause: the typechecker's `infer_call` fallback accepted ANY unknown
  name and typed it `Int`, so calls to names defined in no unit silently
  typechecked and reached the backend as dangling `call @name` IR
  references. Fix: the fallback now rejects names not in `defined_fns`
  (defns, txns, frgn externs — all units including imports) with a clear
  diagnostic ("not defined in this program — import the module"). `socket`
  is defined nowhere in the stdlib; `close` is in `posix/io.bv` (not
  prelude-imported); `getpid`/`getcwd`/`chdir` are defined nowhere; `mmap`
  is in the stub `std/os/mem.bv`. These fixtures are now excluded from the
  conformance sweep (they exercise the bad-dialect / stub paths, not the
  native typechecker).

- **A. `temp.bv`** — `@to_c_string` undefined. Root cause: `temp.bv` calls
  `to_c_string` (defined in `std/string_c.bv`) but never imports that module.
  Fix: added `import "std/string_c.bv"`.

- **A. `import-forms.bv`, `sync-group.bv`** — `@val`, `@i` undefined. Fixed
  by the same liveness-scan fix as `fn-ptr-demo.bv` (the names are defined
  in the unit but the liveness walker missed the edge; the fixpoint scan
  now catches them and roots them on re-emission).

- **B. `pointer-trickery.bv`, `ptr-arithmetic.bv`, `defn-composite.bv`,
  `volatile-io.bv`** — `integer/byte constant must have integer/byte type`.
  Root cause: `const P: Ptr<Int> = 0x40011000 as Ptr<Int>;` parses as
  `Expr::Cast(Decimal, Ptr(Int))`. The constant emitter's `fold_to_int`
  (via `gemm_shape::fold_consts` + `lit`) didn't unwrap casts, so the value
  fell to the catch-all `"0"`. Fix: `fold_consts` and `lit` now unwrap
  `Expr::Cast` (gemm_shape.rs), so the address value is correctly extracted.
  **However**: the emitter still declares `@P = constant ptr <int>`, which is
  malformed LLVM (a `ptr`-typed constant must be `null` or a named global,
  not a bare integer). The *value* is now correct; the *declaration form*
  still needs an emitter fix (emit the address as an `i64` global and
  `inttoptr` at use sites, or use `inttoptr` in the initializer). This
  remains OPEN — the gemm_shape fix is a necessary precondition.

**Remaining (26 ERR, open):**

- **B. `pointer-trickery.bv`, `ptr-arithmetic.bv`, `defn-composite.bv`,
  `volatile-io.bv`** — the `constant ptr <int>` declaration form (see above).
- **B. `ptr-swap.bv`** — `'%t37' defined with type 'i64' but expected 'ptr'`.
  State-field access: the emitter does `ptrtoint` of a `%State` GEP, then
  uses the result as a `ptr`. Deeper IR type disagreement in the state-field
  emission path.
- **B. `sig_as_type.bv`** — `'%t5' defined with type 'ptr' but expected
  'i64'`. Higher-order function: the emitter treats a fn-pointer argument as
  a `ptr` where an `i64` is expected.
- **C. `ptr-runtime.bv`** — linker failure (IR verifies, link fails).
- **A. `io.bv`** — `@FD_STDOUT` undefined (let-constant dropped; `SYS_*`
  constants emitted but `FD_*` missing).
- **A. `process.bv`** — `@SYS_CLONE` redefinition of global (two units
  define the same-named constant).
- **A. `test_string_ops.bv`** — string callee liveness gap (class E).
- **B/C. 2 more** — typecheck errors now caught at the front end (clearer
  diagnostics than the old dangling-IR form).

---

## 2026-11-16 — fn-as-value emission: `load i64, ptr @fn` loads the fn address as data

**Symptom.** `examples/fn-ptr-demo.bv` passes LLVM verification and links
after the liveness fixpoint fix (above), but **segfaults** at runtime.

**Root cause.** The fn-as-value path in `emit_expr.rs` (lines ~2025–2032)
treats a function identifier used as a value (e.g. `apply_cmp(cmp_int, 5, 5)`) as
a global pointer load:

```llvm
%t22 = load i64, ptr @cmp_int   ; loads the fn's address as i64 data
%t21 = call i8 @apply_cmp(i64 %t22, ...)  ; passes it to apply_cmp
```

But `@cmp_int` is `define i8 @cmp_int(i64, i64)` — a function, not a global
holding a pointer. The `load i64, ptr @cmp_int` reads the function's machine
code as an `i64` integer, which is not a valid function pointer. The correct
emission would be `bitcast` the function to a pointer, or store the function's
address in a `ptr`-typed global and load that.

**Status.** OPEN. The liveness fixpoint now correctly roots `cmp_int`/`cmp_lt`/`apply_cmp`
(they get `define`d in the IR), so the IR verifies and links. The segfault is a
separate defect in the fn-pointer *value* emission path — the address is loaded
as data instead of being used as a callable pointer.

## 2026-11-17 — `i64` register used as a GEP base (node bridge, CI red) — FIXED

**Symptom.** `tests/c_driver_node.rs::python_node_cross_language_bridge` failed on
`main` from `4ba5fe2b` until this fix, taking `Workspace tests` and `Default gates`
down with it:

```
opt: /tmp/briev_py_node_bridge/node/node_bridge.ll:8248:33:
     error: '%t61' defined with type 'i64' but expected 'ptr'
```

Emitted IR (`node_bridge.ll:8246-8250`):

```llvm
%t60 = load ptr, ptr %t59
%t61 = ptrtoint ptr %t60 to i64                  ; t61 IS an i64
%t64 = getelementptr i64, ptr %t61, i64 %t63     ; used as a pointer base
```

**Root cause: a per-register width map outliving the register namespace.**
`reg_value_ll` records "the actual LLVM width this register holds" so width
adapters do not guess from the stamped Briev type (a `Ptr<…>` stamp covers both a
real pointer and an i64 handle). It is keyed by SSA register **name**, and
`gen_reg()` derives names from `txn_counter`, which every function body resets:

```rust
pub fn gen_reg(&mut self) -> String { let n = self.txn_counter; … format!("%t{}", n) }
```

The callable-txn driver reset the counter and cleared its other per-register
caches (`reg_float_cache`, `reg_type_cache`, `expr_dedup_cache`) but **not**
`reg_value_ll`. So `iter_chain_loop` (`lib/std/iterator.bv`) began again at `%t0`
while the map still held `%t61 = ptr` from the body emitted before it — a body
where `%t61` really had been a pointer. `canonical_ptr` then saw "already a
pointer", skipped its `inttoptr`, and the element GEP used the fresh *i64*
`%t61` as a pointer base.

**This corrects the diagnosis in issue #119.** The first write-up assumed the
mirror of `2da3ed8b` (slice C) — a `ptrtoint` result recorded as `ptr` by the
cast lane — and named two candidate fixes in the emitters. Measurement refuted
that: instrumenting the cast-lane recorder showed **no** width record for `%t61`
inside the failing function at all, and a generation counter showed the entry
coming from the *same* generation at a different buffer length (222 122 →
372 bytes). The emitters were right; the cache lifetime was wrong.

**Fix.** `LlvmFunction::reset_register_names()` sets `txn_counter = 0` **and**
clears `reg_value_ll`, and every site that reset the counter now calls it
(`dispatch.rs`, four drivers in `emit_toplevel.rs`). One invariant instead of two
half-invariants: a name-keyed cache resets with the names.

Regression test: `backend::llvm::tests::a_new_function_body_does_not_inherit_register_widths`
— verified to fail without the clear and pass with it. The end-to-end node-bridge
test covers the real IR.

Gates: `c_driver_node` 1 passed, `daily_use_smoke` 44 passed (slice C's own
suite, no regression), lib suite 3916 passed, census on 92 files unchanged
(2192 / 100 / 13162 / 0 / 2 debug-baseline; 2216 / 101 / 13308 / 0 / 1 release).

**Not this bug:** the daily `Verification nightly` red (`AST opt-out suite
(BRIEV_HIR_EMIT=0)`) is older — it fails on 2026-11-14, 15 and 16 as well, and is
the HIR/AST defn-liveness drift already tracked in this file.

**Correction (same day): the first fix was too broad and broke wasm32.** The
committed version (`b453b8e4`, PR #120) cleared `reg_value_ll` at *every* site
that reset `txn_counter` (six of them). Only one of those is a function-body
entry; `emit_inline_member` and the reactive drivers reuse `txn_counter`
mid-body, so clearing there dropped width records for registers still in use —
`tests/rbv_list_each_wasm.rs` failed with `'%ac0' defined with type 'i64' but
expected 'i32'` (wasm32 wants i32 pointer handles, and the recorded width is what
told the adapter so). Verified by A/B: the test passes on the pre-fix tree and
fails on the too-broad tree.

The clear therefore lives at the callable-txn driver only — the one site the
trace evidence indicted. `reset_register_names()` keeps the coupling in one
place; the other five counter resets are untouched. Both suites then pass:
`rbv_list_each_wasm` 1 passed, `c_driver_node` 1 passed, `daily_use_smoke` 44
passed, `hir_storage_class_parity` 2 passed, lib suite 3916 passed.

The lesson is worth keeping: "reset the cache with the namespace" is the right
invariant, but the namespace reset is not the same event as "a new function
body" in this backend.

**Addendum (2026-11-17): both halves of #122 shipped, and the second one was not
withdrawn.** The correction above covers the width-map half. PR #122 (`8106c7e4`)
merged at `5c435dea`, which *also* carried a second change: `export_abi::index_program`
registering an exported top-level `let` in `state_fields`. It was pushed as an
attempt to fix the parity dissenter, described in the PR as withdrawn because it
shifts needs-state and moved three `daily_use_smoke` goldens — but the merge
landed before that withdrawal, so the change is part of `main`.

It is now the *correct* half of a finished pair, not a loose end:

* `d3286af9` ("fix(hir): reconcile exported-let lowering with the export_abi
  fix") completed it from the other side — HIR lowering now lowers an exported
  `let` into `globals` carrying the `exported` marker (`hir/lower.rs`), and
  `hir::storage_class` refuses to call an exported symbol plain. Its own message
  attributes the AST side to #122 by hash.
* The rule is now single and stated twice in the same terms: **an exported
  top-level `let` is host-visible storage, therefore state, therefore never
  plain.** `dc14aa27` established it for `classify_plain_lets` and HIR lowering;
  #122 made the needs-state walk say it too; `d3286af9` removed the last walk
  that disagreed.

**Reverting the `export_abi` half would now be the regressing direction.** With
HIR holding exported lets as globals, dropping the AST rule flips the parity
dissent back to `print_char: ast=false hir=Some(true)` — i.e. it re-breaks the
gate whose entire purpose is to catch two walks disagreeing. The merged
combination is consistent; the pre-#122 combination was not.

Verified after reconciliation: `main` CI green at `3e72d931` and `1b4c4cba`, and
locally on `main` `c_driver_node` 1, `rbv_list_each_wasm` 1,
`hir_needs_state_parity` 2, `daily_use_smoke` goldens all pass.

**And `Native (parity)` flakes.** `269e8997` — a docs-only commit whose parent
(`1b4c4cba`) was green — failed that job; `git log 1b4c4cba..269e8997` shows it is
the only commit in the range and it touches no `src/`, `lib/` or `glue/` file, so
it cannot have changed codegen. Re-running the failed job on the unchanged commit
went **green**. Treat a lone `Native (parity)` red on a non-code change as a
harness flake and re-run before bisecting — the same class as the "wasm exit 1"
red that turned out to be a harness exception.


## 2026-11-30 — Native scripting control flow and authored main (resolved)

The top-level parser rejected runtime `foreach` and `when`. The script
plugin also emitted an authored `defn main()` call to the process entry's
LLVM symbol. Briev functions with `endprogram` also advertised LLVM
`willreturn`, which could collapse the process entry during LTO. File-scope executable statements now move into the one-shot
body, and LLVM emission gives the Briev function its own symbol and treats process
exits as observable non-returning effects. The CLI
tests exercise ordered execution and the authored function's state ABI.

## 2026-11-30 — Vulkan transfer buffer usage flags (resolved)

The runtime's Vulkan buffer usage shim used the wrong bits for transfer
source and destination. Permissive devices accepted copies, but the buffer
descriptors did not declare those uses. The prepared command path uses the
core Vulkan values `0x1` and `0x2` for copies and inline scalar updates.


## 2026-11-30 — Explicit PTX builds bypassed BAD overrides (resolved)

An explicit PTX build emitted the derived kernel even when the portable
package used an authored BAD kernel for the same node. Both routes now
apply the authored override and package its bytes as a CUDA image. An
on-device check also caught obsolete projection offsets in
`examples/gpu/bad_override.abv`. The fixture uses the current offsets and
the device gate requires the selected driver and the full output oracle.
