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

## C3 implementation plan — 2026-12-26T10:38:20+01:00 (Europe/Amsterdam)

Status: implementation in progress.

### Scope chosen
- Target: backend-created **private scalar local storage slots** (the entry-block
  `alloca` predeclared for a reassigned `let`, the only scalar local storage
  whose layout the backend owns).
- Non-targets (explicitly excluded): SSA registers (their width is coupled to
  every arithmetic operator and ABI seam; narrowing them is a separate,
  larger architecture change), parameters/returns/FFI boundaries, `%State`
  slots, collections/structs, and any slot the program can observe.

### Soundness argument
1. A slot's runtime value is the value of its latest write. To choose a width
   that covers the slot's whole lifetime, every value that can be stored must
   fit: collect every HIR `ValueVersion` generation of the binding's
   `HirValueKey::Let { statement, binding: 0 }`, hull the proven intervals, and
   require the hull to be fully bounded.
2. Acyclic control-flow joins create a `BranchJoin` generation that introduces
   no new value (its incoming values are earlier generations). Those merge
   records are skipped; every actual producer generation must be proven. A
   `LoopJoin`, `AddressEscape`, `WriteToValue`, missing generation, unknown
   record, or unbounded interval fails closed.
3. Observation/pin rejection: any `&` of the local (lvalue roots), raw-memory
   address argument (`Load#`/`Store#`/`Fill#`/`VolatileLoad#`/`VolatileStore#`),
   `::StorageClass` reflection on the local, any `let` modifier (`vol`, ...),
   or a name collision with parameters/foreach items/pattern or lambda bindings
   disqualifies the slot. An opaque HIR body fails closed for every slot.
4. Representation: narrow the alloca to i8/i16/i32 (only below the target word),
   `trunc` the stored value to the slot width, and `sext` the loaded value back
   to the declared width before any consumer sees it. All downstream arithmetic
   therefore stays byte-identical to the wide path; only storage traffic
   narrows. `sext`/`trunc` are exact because the proven hull fits the chosen
   signed width.
5. Proof consumption: every producer generation's `Range` fact is verified
   revision-bound and domain-registered, then recorded through the
   `ConsumerRegistry`. `HirFactLayer::consume` (current-value semantics) rejects
   superseded generations by design; add an additive generation-scoped consume
   method for slot-lifetime proofs while leaving `consume`/`status_of` behavior
   unchanged. Record every consumed fact and every rejected candidate through
   the proof census under `SiteKind::ScalarWidth`.

### Files
- `src/backend/llvm/width_narrow.rs` (new): candidate scan, producer-union
  proof, width selection, signed slot conversion, census/consumer glue.
- `src/backend/llvm/context.rs`: `narrowed_slots` map keyed by alloca register;
  cleared at function/body boundaries.
- `src/backend/llvm/emit_toplevel.rs`: thread the paired HIR body + parameter
  names into the body prologue; pass the narrow width to
  `declare_reassigned_slot`.
- `src/backend/llvm/emit_stmt.rs`, `emit_expr.rs`: narrow store (initial let and
  assignment) and sign-extending load paths only when the slot register is in
  `narrowed_slots`.
- `src/hir/fact_layer.rs`: additive `consume_generation_scoped` consumer API
  (producer behavior untouched).
- `src/proof_census.rs`: append-only `SiteKind::ScalarWidth`.
- `src/backend/llvm/mod.rs`: register the new Range consumer.
- `docs/architecture/narrowing-by-proof.md`, `docs/architecture/proof-efficiency-inventory.md`:
  record the active consumer/status.

### Verification
- Focused unit tests: width selection boundaries (i8/i16/i32/wasm32 target),
  branch-join hull acceptance, loop-join/missing-generation/unbounded rejection,
  generation-scoped consume vs stale current-consume control.
- Backend IR fixtures: i8/i16/i32 slot selection; sign extension present;
  missing producer falls back to i64; loop join falls back to i64; `&x`,
  `::StorageClass`, and `vol` fall back to i64.
- Census test with positive floor: proven fixture records at least one
  `ScalarWidth` consumed fact; forced-failure (loop) records a missing fact.
- End-to-end negative-value equality across the narrowed store/load path.
- `bash scripts/gate.sh quick`, complementary conformance selection, `cargo fmt`,
  `git diff --check`, `praetor validate --warn --target src/backend/llvm`.

## C3 results — 2026-12-26T11:20:00+01:00 (Europe/Amsterdam)

Status: implemented and locally verified; performance hypothesis refuted for
optimized code (see A/B below).

### Landed
- `src/backend/llvm/width_narrow.rs` (new): candidate scan, producer-generation
  union proof, width selection, signed store/load seams, consumer/census glue.
- `src/backend/llvm/context.rs`: `narrowed_slots` keyed by alloca register,
  cleared at function/body boundaries.
- `src/backend/llvm/emit_toplevel.rs`: paired HIR body + params threaded into
  the body prologue; `DefinitionEmitSpec::hir_facts_aligned` fails closed for
  specialized/synthetic HIR bodies whose fresh NodeIds can collide with the
  shared fact layer.
- `src/backend/llvm/emit_stmt.rs` / `emit_expr.rs`: narrow initial/assignment
  stores and sign-extending loads only when the slot register is in
  `narrowed_slots`.
- `src/hir/fact_layer.rs`: additive `consume_generation_scoped` consumer API
  (current-value `consume`/`status_of` behavior unchanged, pinned by test).
  This is a consumer-side addition; the range producer is untouched.
- `src/proof_census.rs`: append-only `SiteKind::ScalarWidth`; consumer
  `llvm.scalar_width.range` registered for `FactDomain::Range`.
- `config/width-literals.toml`: `width_narrow.rs = 2` (the two i64 tokens are the
  HIR range domain's mathematical bound type, not emitted target widths).

### Verification
- Focused lib tests: `cargo test -p briev-compiler --lib width_narrow` — 6/6
  passed (width boundaries, straight-line + acyclic-branch union, unknown/loop
  rejection, i8/i16/i32 IR with signed seams, observation/loop wide fallbacks,
  census positive floor + forced loop-join failure).
- Fact-layer control: `generation_scoped_consume_accepts_superseded_range_only_for_slot_proofs`
  — current `consume` still rejects a superseded generation; the generation-
  scoped consumer accepts it only with matching revision/domain/proven record.
- End-to-end integration: `cargo test --test pe5_c3_private_width` — 1/1; emits
  `alloca i8` + `sext i8`, links at `-O0`, prints `-3` (signed value preserved).
- Width-literal ratchet: `cargo test --test width_literal_ratchet` — 3/3.
- Gate quick: `bash scripts/gate.sh quick` — pass, 5018/5018,
  `target/gate-results/20261226T102407Z-9371aa67277f/manifest.json` (re-run on
  the final tree; the earlier `20261226T100755Z-391d1bbf5644` run also passed
  5018/5018).
- Conformance selection: nextest 1 passed (4683 skipped), no-tests fail.
- `cargo fmt --all -- --check`, `git diff --check`, `praetor validate --warn`
  on `src/backend/llvm`, `src/hir`, `src` — pass (existing advisory warnings
  only).

### IR A/B and falsification
Fixture: `txn t(a: Int, c: Bool) [a >= 0 && a < 100][true] { let x: Int = a;
when c { x = a + 1; }; term x; };` compiled by the pre-change release binary
(`target/release/brievc`, pre-C3 tree) versus the new debug binary.
- Baseline `.ll`: `%t0 = alloca i64` + `store i64` / `load i64`.
- New `.ll`: `%t0 = alloca i8`, `trunc i64 … to i8`, `load i8`, `sext i8 … to
  i64`, with downstream arithmetic still i64.
- `clang -O3 -S` on both: **byte-identical assembly (diff 0 lines)**. SROA
  promotes the accepted private slot and re-widens the value, so the storage-
  only narrowing produces no optimized-code size/instruction change.
- Therefore the brief's hypothesis (narrowing reduces binary size / L1 locality
  without adding instructions; falsified if TRUNC/ZEXT at every use site) is
  **refuted for the storage-slot mechanism**: the consumer adds `trunc`/`sext`
  at every store/load seam and LLVM erases the slot in optimized code.
- No timing claim is made. The completed C3 consumer is a sound proof-flow
  baseline and IR evidence; realizing throughput requires the separate SSA
  value-width pass described in `narrowing-by-proof.md` (out of this slice's
  additive/no-pre-existing-path scope). If the programme requires a perf win,
  keep this consumer as the fail-closed storage proof and make SSA narrowing the
  next plan rather than claiming a benefit here.
