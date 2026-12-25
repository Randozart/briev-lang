---
schema: "codex-work-plan/v1"
created_at: "2026-12-24T23:05:00+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "3a15ad19b"
supersedes: []
superseded_by: []
related:
  - "docs/plans/2026-12-24-224356-pe5-range-consumers.md"
  - "docs/plans/2026-12-24-102621-proof-efficiency-programme.md"
  - "docs/architecture/proof-efficiency-inventory.md"
  - "docs/architecture/narrowing-by-proof.md"
  - "benchmarks/results/2026-12-24-runtime-rebaseline.md"
---

# PE-5 C2 — Division/remainder range-fact consumption

## Purpose

Consume the HIR range facts produced by `src/hir/range.rs` in LLVM division
and remainder lowering. A proven dividend range/sign/divisibility and a
constant divisor select a semantics-preserving cheaper form; absent proof the
existing `sdiv`/`srem` path remains unchanged.

## Baseline and falsification

The latest complete same-host runtime table is
`benchmarks/results/2026-12-24-runtime-rebaseline.md` (44 rows, commit
`7f9e21fed`). `git diff --name-only 7f9e21fed..3a15ad19b -- benchmarks` changes
only `RUNS.md` and that results file; no benchmark source or geometry changed.
The hot `/`/`%` rows in that table are:

| Benchmark | Briev | C | Ratio |
| --- | ---: | ---: | ---: |
| ring_buffer | 0.078418s | 0.082499s | 0.9505x |
| queue_drain | 0.100680s | 0.082010s | 1.2276x |
| fasta | 0.245930s | 0.309275s | 0.7951x |
| mandelbrot | 0.704544s | 0.652291s | 1.0801x |
| sparse_dispatch | 0.063086s | 0.058607s | 1.0764x |
| linked_list | 3.788486s | 1.873463s | 2.0221x |

The hypothesis is falsified if a fact-backed site either emits an unsound
instruction for a wrap/negative/overflow case, or a control without the range
premise changes its emitted `sdiv`/`srem` behaviour. The per-slice check is
IR-level and output equality, not a claim that an LLVM optimization already
present disappears in final assembly.

## Scope

Only PE-5 C2. No bounds-check elision, private-width narrowing, or array-size
consumer is changed. The producer (`src/hir/range.rs` / `fact_layer.rs`) is
not edited.

1. Add an additive HIR proof query in the LLVM backend: resolve a dividend
   expression's interval/divisibility through `expression_uses` and the public
   lattice operations; resolve a pure constant divisor from HIR literals,
   unshadowed module constants (`ctx.const_values`), and checked pure
   arithmetic. Fail closed on unknown types, a non-`Int` operand, an
   ambiguous/shadowed constant, an out-of-width proof, or an unknown range.
2. Thread the query through a new `emit_normalized_binary_op_with_proof` /
   `emit_binary_op_with_proof` entry used only by the HIR binary arm; the
   existing AST entry points and the existing `_ =>` fallthrough stay
   unchanged.
3. Apply these general rewrites after the operands have been normalized:
   - exact point fold for `%`/`/`;
   - zero remainder when a divisibility member proves the dividend is a
     multiple of `|d|`;
   - identity `x % d == x` when the interval lies strictly inside `(-|d|, |d|)`;
   - power-of-two `%` as a mask and `/` as a shift, with sign-safe handling
     for proven nonnegative/nonpositive intervals and negative divisors;
   - sign-proven nonnegative/nonpositive non-power-of-two division/remainder
     as `udiv`/`urem` over the magnitude, so LLVM can lower the constant to
     multiply-shift without signed normalization.
4. Consume every range record used by an applied rewrite through the
   revision-bound `ConsumerRegistry` and the `DivRem` proof-census hook. A
   stale/defeated/unregistered fact makes the rewrite fail closed and records
   the gap.

## Alternatives and tradeoffs

- **Hand-roll magic numbers in the emitter**: rejected for this slice. LLVM's
  constant-divider lowering already owns the exact multiply-shift sequence,
  including all 64-bit edge cases; reimplementing it would duplicate a
  correctness-critical algorithm. The proof consumer emits the unsigned form
  LLVM can reduce without signed normalization.
- **Change the existing `emit_binary_op` match arms directly**: rejected
  (additive-only contract); a new proof-bearing wrapper isolates the path and
  keeps AST/fallback emission byte-identical.
- **Use range facts on 32-bit targets**: rejected conservatively for this
  slice because the current domain records i64 mathematical bounds while the
  wasm32 integer lane wraps at 32 bits; skipping is sound and the general
  cross-target width evidence can be added when the domain carries target
  width. Native 64-bit is the positive floor.

## Affected contracts/docs

- Code: new `src/backend/llvm/divrem.rs`; additive hooks in
  `src/backend/llvm/emit_expr.rs`, `src/backend/llvm/integer_operands.rs`,
  module registration in `src/backend/llvm/mod.rs`, and focused tests.
- Proof census: register `FactDomain::Range` for
  `llvm.div_rem.range` and emit `SiteKind::DivRem` consumed/missing records.
- Docs: update the F1 status in
  `docs/architecture/proof-efficiency-inventory.md`, the
  `narrowing-by-proof.md` status annex, and record the slice result in the
  PE-5 plan. Do not edit timestamped historical results.

## Verification

- Unit tests for the proof query and each rewrite, with positive floors:
  exact point; divisibility zero; inside-modulus identity; power-of-two
  nonnegative and negative ranges; negative divisor; non-power-of-two
  `udiv`/`urem`; unknown/defeated facts fall back to `sdiv`/`srem`.
- Forced-failure controls: remove/relax the nonnegative contract premise and
  assert the mask/`udiv` path disappears; make the divisor nonconstant and
  assert no rewrite; remove the target-width gate and force the control to
  observe the unsafe path before restoring it.
- Integration IR fixtures: a contract-parameter `x >= 0` fixture for `x / 8`,
  `x % 8`, `x / 7`, `x % 7`; a negative-range fixture; output equality for
  bounds crossing sign/zero boundaries.
- Proof-census test asserting at least one `DivRem` consumed record and a
  zero-missing positive floor on the proven fixture; the same fixture without
  the premise records a missing fact.
- Run focused backend/divrem tests, `bash scripts/gate.sh quick`, the
  complementary conformance selection, `cargo fmt --check`, `git diff --check`,
  `praetor validate --warn --target src/backend/llvm`, and the full gate before
  push. Record IR A/B and focused timing/correctness evidence in the plan.

## Change history

- 2026-12-24T23:05:00+01:00 — Plan created before implementation.

## Change history — 2026-12-25T13:55+01:00 (Europe/Amsterdam)

- Working tree state at this time: C2 implemented in `src/backend/llvm/divrem.rs`
  (new), additive hooks in `src/backend/llvm/emit_expr.rs` +
  `src/backend/llvm/integer_operands.rs`, module registration in
  `src/backend/llvm/mod.rs`, focused tests (9 new backend tests incl. two
  forced-failure controls). Additive-only change; **no pre-existing path
  modified**.
- `benchmarks/RUNS.md` row auto-appended (gate:quick, 5011/5011). No
  benchmark fixture changed.
- Completeness note: `cargo check` passes; `cargo test --lib divrem` — 9 passed;
  `scripts/gate.sh quick` — 5011/5011 passed
  (`target/gate-results/20261225T120612Z-c02ec6571578/manifest.json`).
  Full gate in progress; IR evidence + timing A/B deferred to the post-merge
  step.
- C2 is the only slice touching this batch; C3 (private-width narrowing) and
  C4 (array-size formulas) remain open.
