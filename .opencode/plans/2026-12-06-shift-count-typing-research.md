# Shift-count typing: can Briev do the Zig upgrade path now? (research note)

**2026-12-06** · follow-up to the D1 discussion. Question: is the "shift count has a type
that cannot be ≥ width" design available *immediately* in Briev, or does it need new
machinery?

**Verdict: not straight away — but one half of it is, and the other half is a
well-scoped type-system feature, not a research problem.**

## What the repo already has

| Piece | State |
|---|---|
| An index-bound type | `Type::IndexIn(coll, carrier)` exists and is checked (`src/typechecker/mod.rs:545,2985,3803,4811`). It binds a value to a **collection's count**, not to a numeric range |
| Narrow bit types | `Type::Bits(n)` exists as a *representation* (`Bits(8)`, `Float4 : Bits`), but it is not a first-class arithmetic operand with a range the prover consumes |
| Shift typing | `Shl`/`Shr` lower with the **left** operand's width (`template_for_op`, `src/backend/llvm/intrinsics.rs`); the right operand is whatever was passed — usually `Int`, so nothing bounds it |

So the binding mechanism Briev needs is *adjacent* to what exists: `u32 in xs` already
proves "this value is a valid index for that collection". A shift count needs the same
shape against a **width**: `Bit<6>` for a 64-bit shift, i.e. a type whose domain is
`0..bits` and which the prover can therefore never see at 64.

What is missing to type `x << n` that way:
1. a **numeric range / width-bound** type form (parser + `Type` variant + casting graph),
2. arithmetic on it that stays in range (or an explicit conversion at the shift),
3. the prover fact "`n : Bit<6>` ⇒ `n < 64`" so the mask/select is elided (Rule 25).

That is a language feature with a language feature's blast radius (every shift site would
need a typed count, `as Bit<6>` casts at boundaries), not a codegen switch. **It should not
gate D1.**

## What comparable systems do

- **Zig**: `<<` requires the right operand to be `std.math.Log2Int(T)` — a type that cannot
  represent the width. The guarantee is *in the type*, so there is nothing to prove and no
  runtime check. This is the upgrade path above, and the reason Zig can do it is that its
  integer types are already width-parameterised with checked arithmetic.
- **Rust**: `<<` panics on overflow in debug and **masks** in release (plus a lint for
  constant counts). Total at runtime, surprising at the boundary (`x << 64 == x`).
- **Swift**: "smart shift" — shifting by ≥ the bit width yields **0** (left) or the sign
  fill (right), negative counts shift the other way. Total, matches author intent at the
  boundary, costs a compare + select.
- **C**: undefined behaviour for `n >= width`; compilers *warn* on constant counts and are
  silent for dynamic ones — the status quo Briev currently inherits.

## Consequences for D1 (recommendation revised once more, on evidence)

1. **Now**: make shifts total, and choose the *zeroing* semantics (Swift's) rather than
   masking. Masking is one instruction cheaper but `x << 64 == x` is a footgun in a
   language whose point is that the programmer's intent and the machine's behaviour agree;
   zeroing is the intent at the boundary. The compare+select is removable by the prover
   once a count's range is known (Rule 25 — the same "consume the proof, keep the guard"
   pattern), so the cost is not structural.
2. **Also now**: reject any count the compiler can see is out of range (literals and
   constant-folded expressions), with the width in the message.
3. **Later, as its own plan**: the width-bound count type (`Bit<log2(width)>`-equivalent).
   When it lands, the zeroing select disappears by *proof* for typed counts and the
   guarantee becomes static — Zig's end state, reached without demanding proofs from
   ordinary code in the meantime.

Pinning (for whichever tick is chosen): a compile-fail fixture for a literal ≥ width; a
cross-target fixture showing the boundary result is identical on x86_64/aarch64/wasm32; an
IR assertion that a proven-in-range count emits no select; and the SPEC sentence that
currently does not exist.

## Sources

Repo: `src/typechecker/mod.rs` (`Type::IndexIn` sites above); `src/backend/llvm/intrinsics.rs`
(`template_for_op` shift rows); `docs/architecture/` has no shift-count statement today.
Web (documented behaviour, cited by reference, not re-fetched this turn):
Zig `std.math.Log2Int` — https://ziglang.org/documentation/master/#shifts ;
Rust `<<` overflow/masking — https://doc.rust-lang.org/reference/expressions/operator-expr.html#overflow ;
Swift "smart shift" — https://docs.swift.org/swift-book/documentation/the-swift-programming-language/advancedoperators/ ;
C11 §6.5.7 (UB for shift ≥ width) — https://en.cppreference.com/w/c/language/operator_arithmetic .
