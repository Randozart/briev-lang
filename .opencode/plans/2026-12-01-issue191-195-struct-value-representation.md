# Issue #191–#195: one representation decision for inline aggregate values

Date: 2026-12-01 · Lane: followup-wave · Status: CONFIRMED

## Findings (research)

Six issues arrived together; all concern the value representation of inline
aggregates (struct / object values). Reproduction results on main `acdc17c4c`:

- **#191** — `defn idPtr(p: Ptr<Int>) -> Ptr<Int> { term match p { q => q } }`
  is **already correct on main**: with a live call the merge phi is `phi i64`
  over the `i{int_bits}` handle and `inttoptr` happens only at the return
  boundary. No fix needed; a fixture pins the behaviour.
- **#192 / #195** — a struct-typed inline field (`o.m` / `h.s`) passed to a
  defn that takes a by-value struct parameter emits an i64 handle where the
  callee declares `ptr`. Root: `inline_field_handle`
  (`src/backend/llvm/emit_expr.rs:5620`) emits the correct handle
  (`ptrtoint ptr ADDR to i{int_bits}`) but **never records its width**
  (`record_value_width`). The call site
  (`emit_expr.rs` ~:10530) then falls back to `llvm_type(reg.ty)` = `"ptr"`
  and the `#177` integer-handle marshal arm does not fire.
- **#193** — `t.0` on a struct-typed tuple element:
  `decode_tuple_word` → `adapt_from_i64` asks `llvm_type(struct)` = `"ptr"`
  and emits `inttoptr i64 %word to ptr`; the defn then `ret i64 %t16`. The
  conversion is spurious — the value **is** the handle.
- **#194** — fixed-array struct element read (`o.a[0]`): loads a `ptr` base
  then emits `inttoptr ptr %t8 to ptr` — invalid cast opcode.
- **#196** — **excluded.** Different family: generic `Box<T>` field offsets
  disagree between the constructor store path and the layout path. On current
  main it fails loudly (panic at `emit_expr.rs:5438`, generic param resolves
  to `Int`), not silently. Needs its own research wave.

### The invariant

An inline-aggregate value (struct / object / inline tuple element) has exactly
ONE SSA form: an integer handle at `BOXED_WORD` (i64 on every target — the
width `llvm_ret_abi_type(struct)` already names). It is never a `ptr` at rest.
`ptr` exists only transiently while building the image and at ABI boundaries,
via an explicit conversion that records `"ptr"`. Producers record their
emission; consumers ask the record first (Golden Rule 26; wave-11 S0/S1
precedent in `src/ir_verify.rs`). `close_struct_image` (`emit_expr.rs:4710`)
is the correct producer pattern: emits at `BOXED_WORD` **and** records it.
The four defects are producers/consumers that miss that pattern.

## Invariants (each pinned by a named test)

1. **One handle form.** An inline-aggregate value at rest is a
   `BOXED_WORD` integer handle. — `inline_field_handle` unit test: emitted
   width is `BOXED_WORD` and the record is present.
2. **Producers record.** Every site that emits an aggregate handle calls
   `record_value_width` with that handle's width. — same unit test;
   `ir_verify` ratchet (invariant 4) catches the missing-record case at
   module level.
3. **Consumers ask the record first.** The call-site `actual_ty`
   (`value_llvm_ty.get(...).unwrap_or_else(|| llvm_type(...))`) is unchanged;
   the fix is that the record now exists, so the fallback never fires for
   aggregate handles. — the #192/#195 fixtures compile, link, and print the
   right value.
4. **No spurious conversion.** A `BOXED_WORD` handle is never
   `inttoptr`'d back to `ptr` at rest; `ptr` operands only exist transiently
   and are recorded `"ptr"`. — the #193 fixture compiles and prints the right
   value; `ir_verify` rejects a recorded-`BOXED_WORD` register used as a
   `ptr` operand.
5. **Array element reads keep the handle.** Fixed-array element reads GEP the
   element address and produce a recorded handle for aggregate elements — no
   redundant `ptr`→`ptr` cast. — the #194 fixture compiles and prints the
   right value.
6. **Ptr match behaviour is preserved.** `term match p { q => q }` over
   `Ptr<Int>` still emits the `phi i64` merge + boundary `inttoptr`. — the
   #191 fixture.

## Stages

- **S0** — fixtures + goldens: `tests/tier1/ptr_match_phi.bv` (#191),
  `struct_field_projection_arg.bv` (#192), `struct_tuple_projection.bv` (#193),
  `struct_fixed_array_element.bv` (#194), `inline_struct_field_arg.bv` (#195).
  Each runs and prints the expected value. On current main, #191 passes;
  #192/#193/#194/#195 fail (invalid IR at clang).
- **S1** — `inline_field_handle` (`emit_expr.rs:5620`): emit at `BOXED_WORD`
  (replacing `i{int_bits}`) and `record_value_width(handle, BOXED_WORD)`.
  Fixes #192/#195.
- **S2** — `decode_tuple_word` (`tuple_values.rs:57`): for an inline-aggregate
  target (`inline_struct_bytes` Some or `llvm_type` starts `{`), keep the
  handle unchanged, record `BOXED_WORD`, emit no `inttoptr`. Fixes #193.
- **S3** — fixed-array element read (the site emitting `inttoptr ptr → ptr`):
  produce the element address directly, keep the handle for aggregate
  elements, record the width. Fixes #194.
- **S4** — `src/ir_verify.rs`: extend `mistyped_operands` so a register
  recorded `BOXED_WORD` used as a `ptr` operand (and vice versa) is a named
  actionable diagnostic. The generalised ratchet that stops this class
  recurring.
- **S5** — gates (quick, conformance + full, determinism, cross-target),
  BUGS.md entry, issue comments, per-stage commits.

## Named tests

- `tests/tier1/ptr_match_phi.bv` (+`.golden`) — #191
- `tests/tier1/struct_field_projection_arg.bv` (+`.golden`) — #192
- `tests/tier1/struct_tuple_projection.bv` (+`.golden`) — #193
- `tests/tier1/struct_fixed_array_element.bv` (+`.golden`) — #194
- `tests/tier1/inline_struct_field_arg.bv` (+`.golden`) — #195
- backend unit test: `inline_field_handle` width = `BOXED_WORD` + record set
- backend unit test: `ir_verify` rejects recorded-`BOXED_WORD` used as `ptr`

## Notes

- #191: comment on the issue + close (already fixed on main).
- #196: comment on the issue: excluded, different family, loud panic on
  current main, needs its own wave. Leave open.
- No behaviour changes outside the five fixtures' shapes; the call-site
  fallback stays (it is correct for unrecorded legacy sites).
