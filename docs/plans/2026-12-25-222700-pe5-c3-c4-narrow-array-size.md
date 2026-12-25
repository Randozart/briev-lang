---
schema: "codex-work-plan/v1"
created_at: "2026-12-25T22:30:00+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "31236cef4"
supersedes: []
superseded_by: []
related:
  - "docs/plans/2026-12-24-224356-pe5-range-consumers.md"
  - "docs/plans/2026-12-24-230500-pe5-divrem-strength.md"
  - "docs/architecture/narrowing-by-proof.md"
---

# PE-5 C3/C4 — Private-width narrowing + array-size formulas

## Purpose
Close the remaining two slices of the PE-5 range-fact proof-consumption programme.
C2 (divrem strength reduction) landed in commit 31236cef4 (main). The producer (HIR
range domain in `src/hir/range.rs` + `HirFactLayer`) is shared.

### C3 — Private-width narrowing
Narrow a NON-OBSERVABLE scalar slot to the smallest proven integer width
(i8/i16/i32/i64), when and only when every producer range feeding the slot
proves it, and the slot carries no pin/pin-observable marker. It must respect
`::StorageClass`, ABI pins, raw-access observations (Load#/Store#, frame
accessors), state slots and FFI boundaries. Fail closed otherwise.

### C4 — Array-size formulas
`const N = foo(...)` accepts a constant formula (literals and other consts).
`let a: Int[N]` accepts a const formula (any type) — array-size annotations
accept only constant-formula expressions, never runtime ones. Contracts are
still `[pre]`/`[post]` conditions; the contract disambiguation at `->` is fixed.

## Baseline
Latest runtime benchmarks: `benchmarks/results/2026-12-24-runtime-rebaseline.md`
(44 rows, commit 7f9e21fed). Focused C2 evidence: `cargo test --lib divrem` — 9/9;
gate quick 5011/5011; ratchet 3/3.

## C3 scope
1. Add a `FactDomain::Range` consumer (like C1/C2) that, before emitting a
   scalar slot, proves a bounded interval and no observations/pins, then picks
   the smallest of {i8,i16/32/i64} that contains the union of producer ranges.
2. Never narrow: observable slots (Load#/Store# observations, ::StorageClass pins),
   ABI-pinned or FFI-boundary values, state slots, runtime-determined widths.
3. Consume every linked range record through the revision-bound ConsumerRegistry
   (same pattern as C2) and the proof-census hook, with a forced-failure control
   (disable a premise, record the failure).
4. Do NOT touch the producer module. Additive match arm in the LLVM backend.
   Change NO pre-existing paths.

## C4 scope
1. `const` initializer may be a constant formula: literals + other `const` symbols,
   all compile-time. Fail closed on shadowed/runtime inputs.
2. Array-size annotations (`Int[N]`, `let a: Int[N]`, `-> Int[N]`) accept
   constant formulas. Non-constant formulas in type position are a compile error.
3. Contract disambiguation: `Int[E]` in a return type is an array type
   (always); `[pre]`/`[post]` attach contracts, never `[]`. Document this in SPEC.
4. Focused tests: const-formula acceptance and rejection; array return vs
   contract; `-> Int[N*2]` disambiguation. Contracts stay source-level.

## Verification
- Focused tests + positive floors; `bash scripts/gate.sh quick` + conformance
  selection; `cargo fmt`; `git diff --check`; `praetor validate --warn`.
- IR A/B diff evidence at a proven fixture; timing A/B only for a slice that
  changes emitted code.

## Non-goals
No semantics changes; source guards stay; no stdlib match-arm special-casing;
no producer-store changes (only additive).

## Change history
- 2026-12-26T00:00:00+01:00 — C3 design brief (free tier, agnes/agnes-3.0-flash):
  consumer must read pre-computed HIR range facts (`src/hir/range.rs`,
  `src/hir/fact_layer.rs`), stay post-HIR/pre-LLVM, additive, fail-closed.
  Safety floors: ABI/return/FFI boundaries, `Load#`/`Store#` observations,
  `::StorageClass`, state slot layouts. Falsifiable hypothesis: narrowing
  reduces binary size / L1 locality without increasing instruction count;
  falsified if TRUNC/ZEXT at every use site or if layout or ABI effects bite.
  Cross-check with the 2026-07-25 narrowing-by-proof design doc and the
  existing C1/C2 consumption patterns before implementing; the
  generic/rust-oriented parts of the brief (Drop/Move, Rust-specific
  semantics) do not apply to Briev. Implementation is NOT authorized by
  this brief alone — the C3 design must be read once the C4 findings and
  the current pipeline structure are verified.
- 2026-12-25T22:30:00+01:00 — Plan created before implementation.
- 2026-12-25T23:59:00+01:00 — C4 findings: the top-level formula resolution already exists
  in the pipeline (`resolve_array_extents` in `src/pipeline.rs`, called before
  type registration and `check_before_guard_lowering`), and it resolves `const` formulas
  plus top-level `Int[<formula>]` dimensions (named/expression extents) via
  `resolve_named_array_dimensions` in `src/import_names.rs`. Confirming nested
  const chains (`Int[B]`, `Int[M = (N + 1) * 2]`, `Int[(N + 2) * 2]`) all resolve
  and type-check today: `issue317_formula_extents.rs` passes 4/4. An
  in-`typechecker` wiring attempt (a `resolve_declared_vector_dims` helper in the
  `Statement::Let` arm) was tried and REVERTED: it re-resolved a declared vector
  type before the compatibility check, turning the bound value's type into a
  concrete extent (e.g. `Int[8]`) whose declared return type stays symbolic
  (`Int[N * 2]`), breaking contract-check tests (`lengthOf`, `make`). The right
  fix is the pipeline stage, which mutates the AST once, before the check.
  C4 = shipped today (unchanged); the remaining work in this plan is C3.
