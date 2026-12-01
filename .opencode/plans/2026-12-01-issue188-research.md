# Issue #188 — struct-typed `Result` payload miscompiles on destructure

**Date:** 2026-12-01 · **Status:** research complete, ready for PLAN
**Reproduced on:** `origin/main` = `0512df849` (post PR-landing wave), `brievc 1.0.0`

## Symptom

A function returning `Result<S, E>` where `S` is a value `struct` produces
**invalid IR** when the caller destructures the result (`unwrap` or inline
`match`). The monomorphized `unwrap$S$E` is emitted with `define i64`, and its
merge block's phi expects `ptr` where the Ok arm loaded `i64`:

```
error: the compiler produced invalid IR for 'repro188.ll'
  why:  LLVM rejected the module: '%t19' defined with type 'i64' but expected 'ptr'
            .match_end_2:
              %t0 = phi ptr [ null, ... ], [ %t19, ... ]
        %t19 is defined at line 4044: %t19 = load i64, ptr %t18
        %t18 is defined at line 4043: %t18 = getelementptr i64, ptr %t17, i64 1
        the instruction is in: define i64 @unwrap$Outer$String(i64 %arg0)
```

Minimal repro (`/tmp/repro188.bv`):

```briev
import "std/result.bv";
struct Outer { a: String; };
defn mk() [true][is_ok(term) || is_err(term)] -> Result<Outer, String> {
    term Ok(Outer { a: "x" });
};
node main [beginprogram][true] {
    let r: Result<Outer, String> = mk();
    let o: Outer = unwrap(r);
    println!(o.a);
    endprogram 0;
};
```

## Verified facts (all on the current release binary)

| Program | Result |
|---|---|
| `unwrap(r)` (struct payload) | **INVALID IR** (the issue) |
| inline `match r { Ok(v) => v, Err(_) => { trap; } }` | **INVALID IR** (same class, different site) |
| `is_ok(r)` (tag-only, no payload bind) | compiles + runs, prints `true` |
| `let o = unwrap(r); println!("{}", o.a::Length)` | INVALID IR |
| `let r = mk(); println!(r)` (no destructure) | compiles + links |
| `Result<obj, obj>` payloads (`tests/tier1/result_object_gate.bv`) | compiles (existing pin) |

## Root-cause chain (verified in source)

1. **`unwrap<T,E>` is not sret-eligible.**
   `build_enum_representation_plan` (`src/analysis/enum_repr.rs:52`) seeds the
   `ReturnedSmallCandidate` class only for defns whose **every** return form is a
   constructor or an sret call — `all_return_forms_constructor` (`:439`) requires
   the match arm bodies to be constructor-shaped. `unwrap`'s Ok arm is the
   *identifier* `v` (a binding), which fails `return_shaped` (`:462`). So
   `unwrap` → `EnumRepresentation::Boxed`, never `sret_safe` (`:275`).

2. **`unwrap$Outer$String` is therefore emitted boxed (i64) — correct for the
   layout.** `Result<Outer, String>` is a *boundary* enum: `Result` appears in
   the exported stdlib signature `defn unwrap<T,E>(r: Result<T,E>) -> T`, so
   `collect_boundary_enums` (`src/analysis/enum_layout.rs:67`) freezes it —
   `is_inline_object` is suppressed and the layout is `image_words = 2`
   (tag word + 1 **boxed handle** word for `Outer`). `Outer` alone is small
   (2 words, inline-eligible), but its payload slot in `Result` is the boxed
   handle word — the layout is correct.

3. **The match binder reads the payload slot as a raw `i64` instead of
   unboxing to `ptr`.** `bind_pattern`'s `Pattern::EnumVariant` arm
   (`src/backend/llvm/emit_expr.rs:11626`) computes:
   - `declared = self.enum_payload_type(scrut_ty, "Ok")` — this returns
     **`None`** for `Result<Outer, String>` because the concrete *applied*
     instance is **absent from `EnumLoweringPlan`** (see 4); the arm falls back
     to `pty = Type::int()`.
   - `inline_object` = `false` (layout says boxed) → falls into the
     `inline_payload` (nested-enum) branch:
     `inttoptr → getelementptr i64 … i64 1 → load i64 → ptrtoint` — typed `int`.
   - The binding `v` is stamped `Type::int` via `bind_payload_name`
     (`:12096`), so `bind_pattern`'s `last_val_types["v"] = int`.

4. **Why the concrete instance is absent** — `EnumLoweringPlan::build`
   (`src/backend/llvm/enum_lowering.rs:70`) collects layout candidates from
   `collect_candidates` (`:242`) + `expand_nested_candidates` (`:282`), which
   only walk **declared enum** types: value facts, callable param/result types,
   `enum_callables` result types. The concrete instance `Applied("Result",
   [Outer, String])` appears only in:
   - **generic defn call sites** (`mk` returns it, `main` binds it to `let r`)
     and **specialized defn bodies** (`unwrap$Outer$String`),
   both of which are monomorphization products — the semantic plan (built
   before the backend) never sees them. `build_entry` (`:311`) therefore
   returns `None` for the applied type, and `enum_layout`/`enum_payload_type`
   answer `None`.

5. **The merge block then types its phi from the first arm's probe type.**
   `probe_match_result_types` (`emit_expr.rs:10761`) probes each arm body
   (snapshot/restore the name maps); the Ok arm's body is `v` →
   `emit_identifier_load` → `last_val_temps["v"]` with `ty = int` (from 3).
   So `result_ty = int` → `llvm_type = i64`… but the emitted phi in the module
   is `phi ptr` — the probe type was `ptr`, meaning *some* path stamped `v`
   with the struct's standalone `ptr` type. The contradiction: the **emitted**
   arm loads `i64` (boxed slot), the **probed** arm type is `ptr` (standalone
   struct ABI, `struct_types` → `llvm_type = "ptr"`, `emit_toplevel.rs:1511`).
   Either way the phi's declared type and its incoming values disagree →
   LLVM rejects the module.

## The invariant violation

The payload-binding representation must be decided **once** by the layout
planner and consumed by both the *emitted* arm and the *probe*, exactly as
`state_prefix` (`MEMORY.md` ABI lesson 2026-11-19) decided `%state` once.
Today the binder's decision degrades to "raw slot read" when the concrete
applied instance has no lowering entry, and the probe reads the standalone
type — two different answers for the same binding.

## Fix candidates

**Option A — concrete applied instances must enter `EnumLoweringPlan`**
(analysis side, the principled fix).
- Extend `collect_candidates` (`enum_lowering.rs:242`) to also walk **generic
  defn signatures** (params + return) and substitute each declared enum
  occurrence with the concrete call-site args — i.e. build the applied
  instances the monomorphization will emit. This requires the frontend to know
  the concrete bindings; `unify_generic_binding` (`emit_expr.rs:9583` path)
  already does this per call site, so the candidate set must be derived from
  the same unification (or a frontend pass that precomputes it).
- `build_entry` then produces a layout for `Result<Outer, String>` with
  `variant_payload_inline_object[Ok] = false` (boundary) and
  `payload = Some(Outer)`. `enum_payload_type` returns `Some(Outer)`,
  `bind_pattern` gets `pty = Outer`, and the binder must unbox the slot word
  to the struct's standalone representation.

**Option B — the binder's boxed-payload branch must unbox to the standalone
representation** (emitter side, targeted).
- In `bind_pattern`'s `EnumVariant` arm, when `inline_object = false` AND
  `pty` is a struct/obj (standalone `ptr`/`i{int_bits}`) AND the layout's
  payload slot is the boxed-handle word, emit `inttoptr → load ptr` instead of
  `load i64 → ptrtoint`. This is the missing twin of
  `emit_owned_object_payload` (`:9235`, the inline-object case).
- The probe must agree: `probe_match_result_types` reads the binding through
  the same helper, so both paths consume one decision.
- Scope: `bind_pattern`'s `EnumVariant` arm (`:11626`), `bind_hir_enum_single`
  (`:11970`), and `bind_hir_enum_multi` (the multi-payload twin). All three read
  `enum_layout(scrut_ty)` the same way and gap identically — DRY rule 17: one
  shared helper for the boxed-payload unbox. (Confirmed: `bind_hir_pattern`
  (`:12124`) dispatches to `bind_hir_enum_variant` (`:11916`) →
  `bind_hir_enum_single`/`_multi`; the HIR path has the same layout-absence
  gap as the AST path.)

**Option C — make `unwrap` sret-eligible** (changes the representation, NOT
the layout).
- Teach `all_return_forms_constructor`/`return_shaped` that a match arm
  returning a *bound payload* of a constructor variant is sret-shaped (the
  payload IS a constructor result). This would give `unwrap$Outer$String` a
  hidden `%enum_out` slot; the Ok arm would read the standalone image directly
  and the phi would be `ptr` consistently.
- Risk: the representation change ripples into every `unwrap` call site
  (call-site ABI), and the boundary-enum freeze is intentional — `unwrap` is
  exported, so its payload layout must stay boxed regardless. **Rejected** as
  primary; the boxed layout is correct, the binder is wrong.

**Recommended: Option A + B combined.** A supplies the missing layout entry
(the analysis invariant: every concrete enum instance that codegen will emit
has a lowering entry). B makes the binder consume that entry correctly for the
boxed-payload case (the emitter invariant: a bound payload's representation is
the standalone type, unboxed from its slot word). C is out — it changes the
representation instead of fixing the consumption.

## Gates per stage

- **S0** (analysis): unit test in `enum_lowering`'s `mod tests` — a generic
  `defn f<T>() -> Box<T>` with a struct arg yields a lowering entry for the
  applied instance; `enum_payload_type` returns the struct type.
- **S1** (binder): the repro compiles + runs, prints `x`; the inline-match
  probe compiles; `result_object_gate.bv` (obj payloads, all modes) still
  passes; `enum_multi_payload_bind` + `enum_list_lifetime_regression` +
  `enum_wildcard_allocations` + `nested_enum_allocation` +
  `hir_enum_repr_parity` still pass.
- **S2** (regression pins): new fixtures — `tests/fixtures/result_struct_unwrap.bv`
  (the repro, golden `x`) + `tests/tier1/result_struct_match.bv` (inline match),
  both through `brievc test`; conformance sweep; quick gate; full gate;
  determinism; cross-target.
- **S3** (close): `BUGS.md` entry with the full root-cause chain; issue #188
  closed on GitHub; PR if the owner wants one (work can land directly on main).

## Files to touch

| File | Change |
|---|---|
| `src/backend/llvm/enum_lowering.rs` | `collect_candidates` walks generic defn signatures + applied instances |
| `src/backend/llvm/emit_expr.rs` | `bind_pattern` / `bind_hir_pattern` / HIR twin: boxed-struct payload unboxes to standalone `ptr`; one shared helper |
| `tests/fixtures/result_struct_unwrap.bv` + `.golden` (new) | the repro, pinned |
| `tests/tier1/result_struct_match.bv` + `.golden` (new) | inline-match pin |
| `BUGS.md` | root-cause entry |

## Documentation updates (Rule 13)

- `src/analysis/enum_layout.rs` header: note that boundary enums keep boxed
  handle words even when the payload type alone is inline-eligible (already
  documented at `:58` — extend to name the binder's obligation).
- `src/backend/llvm/enum_lowering.rs` header: the joined plan must cover
  concrete applied instances produced by monomorphization (the invariant this
  fix installs).
- `docs/architecture/backend-type-dispatch.md` (if it covers enum payloads):
  the binder-consumes-layout invariant.

## Open questions for the PLAN gate

1. Where do the concrete applied instances come from? The frontend's
   `unify_generic_binding` is backend-side (`emit_expr.rs:9583`). The
   principled place is a frontend pass that precomputes per-generic-defn
   specializations (the same set the backend's `pending_defn_specializations`
   will enqueue). Is there an existing analysis that already computes this set
   (e.g. `destination_model`'s `enum_callables`)? If so, Option A can piggyback
   on it instead of duplicating the unification.
2. Does the HIR path (`bind_hir_pattern`) share the same layout-absence gap, or
   does HIR substitution already produce the concrete type? The HIR twin at
   `:11606` reads `enum_layout(scrut_ty)` the same way, so it should gap
   identically — confirm in the plan.
3. Is there an existing test that pins the boundary-enum freeze (so Option A
   doesn't accidentally inline the payload)? `result_object_gate.bv` pins the
   obj case; a struct-boundary pin is missing — S2 adds it.
