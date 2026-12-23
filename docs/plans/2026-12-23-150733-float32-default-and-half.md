# Float32 default, Double and Half widths

Created 2026-12-23T15:07:33+01:00 (Europe/Amsterdam). Baseline `b26477ff7`
(clean `main`). The user decision is: `Float` (and `Float32`/`F32`) is the
default binary32 spelling, `Double` (`Float64`/`F64`) is binary64, and
`Half` (`Float16`) is binary16. Unsuffixed float literals default to binary32
unless a wider declared float context carries them; compound expressions keep
the width their operands imply.

## Purpose

Close the remaining default-width and literal-propagation seams so the
reference interpreter and LLVM backend agree at O0/O3 on both AST and HIR:

- unannotated float arithmetic currently runs binary64 in the interpreter but
  binary32 natively;
- a direct literal returned from or passed to a `Double`/`Float64` context is
  emitted as binary32 first and then widened (`0.1` becomes
  `0.100000001490116`), losing the decimal the typechecker admitted;
- a direct literal arithmetic operand next to a binary64 value has the same
  premature binary32 hop;
- a `Half` parameter currently emits invalid IR in parameter boxing
  (`bitcast float %arg0 to i32` where `%arg0` is `half`).

## Approach

1. Make the default float literal width binary32 in the interpreter and keep
   the LLVM default (`float`) unchanged.
2. Propagate a *declared* float width to a direct float literal at every
   binding/call/return/assignment/cast boundary. Do not push an outer declared
   width into a compound expression: a compound expression has its own operand
   type, matching the existing `Float`-variant admission rule.
3. At arithmetic boundaries, evaluate a direct literal operand at the other
   operand's width; otherwise promote float operands to the wider of their
   two widths (fixing the interpreter's current binary32-wins narrowing).
4. Represent binary16 in the interpreter alongside binary32/binary64 so Half
   declarations, casts, arithmetic and raw-word doors have a distinct width.
5. Fix LLVM parameter boxing/unboxing and literal stores to derive the actual
   float width from universe metadata (`float_category_bits` / `fp_width` /
   `llvm_type`) instead of assuming `float` or enumerating only
   `Type::float()`/`Type::float64()`.
6. Keep the typechecker result of a mixed literal/Float arithmetic expression
   at the wide operand's width, and align HIR typing where it carries the same
   rule.

## Affected contracts and docs

- `spec/SPEC.md` — literal/default float-width rule and the canonical
  `Float`/`Float32`, `Double`/`Float64`, `Half`/`Float16` spellings.
- `docs/architecture/primordial-types.md` — Float/Double/Half table and
  default.
- `docs/architecture/casting-protocol.md` — float variants and literal
  admission wording.
- `docs/architecture/backend-type-dispatch.md` — remove the stale
  `Float -> double` default claim; point at the casting graph and width
  derivation.
- `docs/architecture/bits-thesis.md` — reconcile the Float default rows.
- `BUGS.md` — record the resolved width/propagation bugs and the disproof
  evidence.

## Tests and verification

- Add focused interpreter/native parity fixture(s) covering: unannotated
  binary32 default, explicit `Float`, `Double`, `Float64`, `Half`, `Float16`;
  literal return/call/binary/assignment propagation; `Half` parameter and
  return boxing; raw-word casts.
- Update existing float fixtures only where their intended semantics change.
- Run the fixtures under both HIR and AST emitters, O0 and O3; compare
  interpreter `test` blocks with native output.
- Refresh only the affected `.ir.skeleton` pins after inspecting the diff.

## Verification commands

```sh
cargo build
cargo test -p briev-compiler --test float_width_conversions --test ir_skeleton
bash scripts/gate.sh quick
cargo nextest run -p briev-compiler --lib -E 'test(~conformance_sweep)' --no-tests fail
bash scripts/gate.sh full   # before push
```

## Alternatives considered

- **Keep interpreter binary64 and change native default to double.** Rejected:
  the user chose industry-standard binary32 default and it matches the current
  LLVM default and universe metadata.
- **Coerce at every use site only.** Rejected: it loses literal precision at
  the first rounding and cannot recover binary64 context.
- **Treat Half as binary32 in the interpreter.** Rejected for declared-width
  parity; a distinct binary16 value width makes the right-hand promotion and
  raw-word doors honest.

## Results

- 2026-12-23T16:45:00+01:00 — Implemented and verified. `Float`/`Float32`
  and unsuffixed literals default to binary32; `Double`/`Float64` and
  `Half`/`Float16` retain binary64/binary16 through interpreter and LLVM
  contexts. Direct literal widths propagate at bindings, calls, returns,
  arithmetic operands, assignments and casts. The interpreter carries a
  distinct binary16 atom and promotes float arithmetic to the wider operand;
  typechecker/HIR arithmetic types follow the same rule.
- Parameter boxing/unboxing, storage conversion and literal emission now
  derive float width from `(protocol, metadata)` (`float_category_bits`,
  `fp_width`, `llvm_type`) instead of assuming `float` or enumerating only
  `Type::float()`/`Type::float64()`. A `Half` argument/return now emits valid
  half-width IR.
- Focused regression: `tests/tier1/float_width_contexts.bv` + `.golden` and
  `daily_use_smoke::float_width_contexts_interpreter_matches_native`. Native
  O0/O3 and interpreter agree in both AST and HIR modes. The
  `float64_precision` high-risk IR skeleton was refreshed after eliminating
  the unintended binary32 hop.
- Two full-gate findings were fixed in the same change: same-width interpreter
  re-coercion no longer quiets signaling NaN payloads, and new boxed-word
  emissions use the existing `BOXED_WORD` constant so the width-literal
  ratchet stays at its declared budget.
- Verification: `bash scripts/gate.sh quick` passed (`4886/4886` nextest
  tests); the complementary conformance command passed (`1 passed`); full
  `bash scripts/gate.sh full` passed (`5621 passed`, `24 skipped`).
