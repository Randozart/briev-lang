# Integer-bound shorthand `foreach i in N` — type-aware desugar

> Provenance: ported from the VITRIOL workspace (`VITRIOL/.opencode/plans/`), where the briev-infer engine is built as a forcing function on this compiler. Cross-references to `briev-infer` / engine timings point at that sibling project.

**Date:** 2026-12-17 · **Repo:** `briev-lang` (compiler) + `briev-infer` (usage)

## Problem

Spec §11.4 describes the "integer-bound shorthand" `foreach i in n` — a bare
operand `n` desugars to the half-open range `0..n` (same bounds, same proof
facts). It was only "proposed," not implemented. A naive parser-level desugar
that wraps *any* bare operand into `0..X` breaks `foreach c in s` on a String
(`s` there is the collection, not an integer bound). The disambiguator is the
operand's **type**, which is not known at parse time.

## Design (type-aware, single code path)

The desugar happens in `elaborate_foreach` (`src/typechecker/mod.rs`, the
foreach elaboration that already infers `list_ty`). After inferring the
operand type:

1. If `list` is a bare `Expr::Identifier` or `Expr::Decimal` **and** `list_ty`
   is `Type::int()`, rewrite `list` to
   `Expr::Range { start: Decimal(0), end: <original>, inclusive: false }`.
2. Otherwise leave `list` as-is (String, array, collection, or an explicit
   range — all valid `in` operands).

Because the rewrite happens *before* `foreach_range_facts(list, item)` is
called, the backend derives the correct loop bounds from the synthesized
`Range`. `foreach_item_type` is computed from the *original* `list_ty` (Int →
item is Int), so it is unaffected.

This handles literals and identifiers uniformly, and the type check
(`list_ty == Int`) is what keeps `foreach c in s` (String) and
`foreach x in arr` (array/collection) working.

### Why not parser-level?

- A literal `4` is unambiguously Int, so a parser-level literal desugar is
  safe — but it does not deliver the identifier form the spec intends
  (`foreach i in n` where `n` is a parameter).
- An identifier's type is unknown at parse time → must be type-aware →
  elaboration stage.
- Doing it only in elaboration gives one uniform code path for both forms.

### Invariants

- **I1 (parity):** a program with no bare-Int foreach operand lowers
  bit-identically to today (the desugar fires only when the operand is a bare
  Int; explicit ranges, strings, arrays, collections are untouched).
- **I2 (String/array iteration unchanged):** `foreach c in s` on a String and
  `foreach x in arr` on an array iterate exactly as before (the desugar
  condition is `list_ty == Int` AND bare operand; neither a String nor an
  array type matches).
- **I3 (bounds/proof facts):** the desugared `0..N` range yields the same loop
  bounds and proof facts as the explicit `foreach i in 0..N` (same `Range`
  node shape, `inclusive: false`, `start = 0`).
- **I4 (item type):** the item binding for a bare-Int operand is Int (the
  existing `foreach_item_type` fallback already returns `Type::int()`).

## Implementation steps

1. **Revert the uncommitted parser edit** (`src/parser/statements.rs`): remove
   `parse_foreach_iterable` and the 3 shorthand tests; restore the original
   `let list = self.parse_expression()?;`. (The parser leaves `list` as-is.)
2. **Desugar in `elaborate_foreach`** (`src/typechecker/mod.rs`): after
   `infer_type_only(list, ctx)` succeeds, if `matches!(&**list,
   Expr::Identifier(_) | Expr::Decimal(_))` and `list_ty` is Int, replace
   `*list` with `Expr::Range { start: Box::new(Expr::Decimal(0)), end:
   Box::new(<old>), inclusive: false }`.
3. **Tests** (typecheck/elaboration level, not parser):
   - `foreach i in 4` (literal) → elaborates to a `Range` with `start=0,
     end=4, inclusive=false`; item type Int.
   - `foreach i in n` where `n: Int` (parameter) → desugars to `0..n`; item
     Int.
   - `foreach c in s` where `s: String` → NOT desugared (still a String
     iteration; the char-decode-lane test must stay green).
   - `foreach i in 2..6` (explicit range) → unchanged.
4. **Spec update** (`spec/SPEC.md` §11.4): change "The proposed integer-bound
   shorthand … Use the explicit range in current source" to document it as
   implemented (type-aware: bare Int operand desugars to `0..N`).
5. **Rebuild the exec pin**, run the full `cargo test --lib` (4290+) and
   `briev-infer` `brievc test src` (41/41).
6. **Use the shorthand in `briev-infer` `src/heavy/q18_chat.bv`**: convert the
   hot-path `foreach r in 0..N` loops to `foreach r in N` (56 sites) — this
   is the real payoff: shorter source, same codegen. Verify token parity
   against the golden.
7. **Commit** `briev-lang` (typecheck + spec + tests) and `briev-infer`
   (`q18_chat.bv`), write a VITRIOL verification note.

## Verification gates

- `cargo test --lib` green (all 4290+ + new shorthand tests).
- `brievc test src` 41/41 (incl. `a4_parity`, `q18_tok`).
- q18 tokens identical to golden: `760 6511 314 9338 369 2972 57590 159034
  248046`.
- The String-foreach test (`test_foreach_string_emits_char_decode_lane`)
  stays green (I2).
- `cargo fmt --check` clean on touched files.

## Risks / open questions

- **Negative bounds:** `foreach i in -n` — a `UnaryOp` is NOT a bare
  Identifier/Decimal, so it is left as-is (no desugar). A negative upper bound
  is a user error either way; not desugared is the safe behavior.
- **`n` shadowed / generic:** if `n` is a non-Int identifier, `list_ty` is
  not Int → no desugar → the operand is iterated as a collection (existing
  behavior). Correct.
- **Elaboration ordering:** the rewrite must precede `foreach_range_facts`
  and `foreach_item_type` calls — confirmed by reading
  `elaborate_foreach` (both are called after `infer_type_only`).

## Status

SHIPPED (2026-12-17). Implemented in `elaborate_foreach`
(`src/typechecker/mod.rs`) — a bare Int-typed `Identifier`/`Decimal` operand
is rewritten to the half-open range `0..N` after `infer_type_only`, before
`foreach_range_facts`. The parser is unchanged (it leaves the `in`-operand as
written); the rewrite happens at elaboration so the backend sees a Range.
Four elaboration-level tests pin the behavior (literal, identifier
parameter, String-not-desugared, explicit-range-unchanged); SPEC §11.4
updated. Applied to `briev-infer` `src/heavy/q18_chat.bv` (434 loops); token
parity holds (`760 6511 314 9338 369 2972 57590 159034 248046`).
