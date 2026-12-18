---
schema: "codex-work-plan/v1"
created_at: "2026-12-18T09:17:03+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "e9b25180893c9f459495f576721776b9a25d1ed3"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-17-104750-next-native-stability-batch.md"]
---

# Briev-infer blocker leg: pointer/slice mutation, region-aware workers, GPU residency

- **Created:** 2026-12-18T09:17:03+01:00 (UTC+01:00, Europe/Amsterdam)
- **Issues:** #274, #275, #280, #281; #287 remains the roadmap tracker
- **Baseline:** `origin/main` at `e9b251808`, clean local `main`
- **Locked benchmark baseline:** `benchmarks/BASELINE.lock` (`compiler-baseline-2026-10-23-tail-loop`, `42279aaf`)

## Purpose

Unblock the `briev-infer` inference engine's remaining language and GPU blockers,
in the order identified by the engine work:

1. **#274 — pointer/slice parameters with mutation.** Remove the per-worker
   decoder and kernel duplication caused by by-value array parameters and raw
   `Store#`/`Load#` address workarounds.
2. **#275 — per-worker storage and provable disjoint region writes.** Let four
   pinned workers accumulate into disjoint regions of one state array without
   per-worker array splits and gather loops, while still rejecting genuinely
   overlapping writes.
3. **#280 + #281 — GPU prerequisites (paired).** Add byte-oriented device ports
   and seed-once resident arrays with re-armable counted work so a GPU lane can
   execute repeated launches without re-uploading weights.

`#289` (Learn playground), `#290` (Electronics), `#268` and `#269` (web/Markdown)
are not engine blockers and stay outside this leg. `#270` and `#273` are already
resolved by ordered native guard sampling and the documented completion-guard
publication pattern; no first-class phase/advance primitive is planned.
`#287` remains the roadmap index until its child issues close.

## Baseline and working rules

- Baseline is the clean `origin/main` tree at `e9b251808`. Each workstream uses
  its own detached worktree and records its exact baseline before edits.
- **Briev philosophy checks apply to every decision in this leg:**
  - There is **no canonical storage or layout** unless a strategy keyword or
    ABI/contract pins it. Pointer, slice, worker-storage and device-buffer
    representations are derived through the type universe and `CastingGraph`,
    never cached as name-keyed or type-name-matched facts.
  - **Proofs, not shapes.** Mutable access, alias exclusivity, region
    disjointness and port byte widths are expressed as general proof
    obligations. No type-name matching, no algorithm/vocabulary matching and
    no fixture-specific backend arm.
  - A discharged proof is an optimization input: source guards remain as intent
    and documentation, while proof-consuming passes elide checks only when the
    proof actually discharges the obligation. Do not delete guards manually to
    fake an optimization.
  - **No implicit concurrency.** Region proofs never let the compiler decide
    two nodes may fire together. The existing `async`/`sync<group>`
    classification and ordered guard sampling remain mandatory.
  - **Observable effects stay visible.** A pointer write must not bypass the
    thread/race gate as an opaque address. Where the root and offset are
    statically known, attribute the write to the underlying state root/region;
    otherwise require an explicit contract/strategy or emit a diagnostic rather
    than silently accepting an unclassified effect.
  - Contract-first diagnostics state what failed, why, and the concrete fix.
    Unknown or unprovable cases fall back conservatively or are rejected; they
    never silently assume disjointness, exclusivity, width or lifetime.
  - A new gate/ratchet lands with a test that makes it fail for the right
    reason, and a positive floor proving the gate inspected work.
- Keep any existing formatting changes in the tree; do not revert them. Format
  edited code consistently without mass-reformatting unrelated files.
- Implementation is delegated to DeepSeek 4.1 Flash subagents in isolated
  worktrees; the root agent owns review, verification, integration and issue
  closure. No subagent pushes directly to `main`.

## Sequencing and dependency map

```
#274 pointer/slice mutation
        │  supplies typed root+offset effects and Slice<T>
        ▼
#275 region-aware write sets ──► optional worker-scoped storage

#280 resident arrays + re-armable counted work  ─┐
#281 byte-oriented device ports                 ─┴─ paired, independent of #274/#275
```

- Start **#274** first.
- Start **#280/#281** in parallel as one paired GPU workstream.
- Start **#275**'s region proof design after #274's effect representation is
  settled so worker-region proofs reuse it instead of adding a second pointer
  effect model.
- Do not start `#268`, `#269`, `#289` or `#290` until this leg is closed.

## 1. #274 — pointer/slice parameters with mutation

### Agreed semantics

The owner approved these defaults; they are the implementation contract unless
a concrete language problem forces a design decision back to the owner:

- `&arr[i]` yields `Ptr<T>` (pointer to that element).
- `&arr` yields a length-bearing `Slice<T>` (pointer plus element count).
- The fixed form `scratch: &Float[256]` is accepted as sugar over the same
  representation with a compile-time-known length; a runtime-sized slice uses
  `Slice<T>`.
- Typed indexing works without raw intrinsics: `p[i]` and `s[i]` read and write
  `T`; `PtrAdd#`/`PtrSub#`/etc. remain explicit named operations and no new
  bare pointer-arithmetic operators are introduced.
- Mutation requires proven exclusive provenance per SPEC §14.2. Read-only
  pointers continue to use the existing `Ptr<const T>` direction; `Slice<T>` is
  mutable by default subject to the same exclusive-provenance rules.
- Bounds are contract/guard proof obligations, like existing pointer
  arithmetic. Guards and contracts discharge them; proof-consuming passes may
  elide checks. Do not add hidden implicit runtime bounds checks by default.
  If an unprovable path needs a check, report the obligation and fix rather
  than silently accepting an unchecked access.
- Writes through pointer/slice parameters are visible to the thread gate,
  reclamation analysis and liveness. When the underlying root and affine
  offset are known, record them as a region effect; when they are not, do not
  treat the write as opaque and silently race-safe.

### Scope and touchpoints

1. Confirm the current state of `&value`, `Ptr<T>`, `Ptr<const T>`, indexing,
   array-parameter binding, call ABI and interpreter behavior with a focused
   reconnaissance pass before editing.
2. Add the minimal AST/HIR type and expression representation for `Slice<T>`
   and fixed-length pointer/slice parameters. Lower through the existing
   typed HIR path; do not add a parallel untyped path.
3. Extend type checking/coercion:
   - `&arr[i]` -> `Ptr<T>`, `&arr` -> `Slice<T>`; reject non-addressable
     temporaries and escaping references to dead locals.
   - Preserve by-value array-parameter isolation for unannotated array
     parameters; pointers/slices are the explicit mutable boundary.
   - Enforce exclusive provenance for mutable pointer/slice access and reject
     writing through a `Ptr<const T>`.
4. Lower reads/writes through `Ptr<T>`/`Slice<T>` to addressable element
   accesses with correct element stride and ABI width, including wasm/native
   boundaries. Derive the layout from the type universe/casting graph rather
   than assuming a fixed layout.
5. Thread pointer effects into liveness, reclamation, escape/dangling analysis
   and the thread gate as root+region facts where statically known. Interpreter
   remains the reference: every accepted construct must run correctly in the
   interpreter and the LLVM backend, or be rejected with a clear diagnostic.
6. Update SPEC §14 and the relevant parameter/thread/reclamation architecture
   documentation. Record defects in `BUGS.md`.

### Alternatives considered and rejected

- **Copy-in/copy-out arrays:** preserves isolation but forces caller copies,
  allocation noise and API contortions; does not solve the decoder duplication
  cleanly.
- **Raw `Store#`/`Load#` address workarounds:** rejected as the language answer;
  they obscure types and widths and bypass race/reclamation reasoning.
- **Opaque pointer parameters:** rejected for the thread gate; an opaque write
  must not silently defeat disjointness checks.
- **Implicit runtime bounds checks:** not the default; this language uses
  contracts and proofs. Revisit only with an explicit owner decision if a
  concrete safety gap cannot be expressed otherwise.

### Acceptance criteria

- [ ] A callee fills a caller-owned array through `Ptr<T>` and through
  `Slice<T>`, and the caller observes the mutation; the fixed `&Float[N]` form
  works as sugar with the same behavior.
- [ ] Reads through `p[i]`/`s[i]` work, `Ptr<const T>` read-only access is
  accepted, and writes through a read-only pointer are rejected.
- [ ] Escaping pointers to dead locals and overlapping mutable aliases that
  cannot be proven exclusive are rejected with helpful diagnostics.
- [ ] The `briev-infer` probe shape — one decoder function, four pinned workers,
  four disjoint scratch buffers — compiles without per-worker decoder copies.
- [ ] Out-of-range accesses obey the documented contract/guard obligation; a
  guard/contract proving the bound lets the proof-consuming path remove the
  runtime test, with a disproof test showing the compiler rejects or diagnoses
  the unproved path.
- [ ] Thread/reclamation gates see pointer/slice effects; opaque unknown effects
  are not silently accepted.
- [ ] SPEC and architecture docs document pointer/slice effects and their
  interaction with the thread and reclamation gates.

### Verification

- Unit tests for parsing/typechecking/coercion and AST/HIR parity.
- Interpreter and LLVM behavior tests for reads, writes, fixed-length and
  runtime-length slices, const pointers and rejection cases.
- Thread-gate tests: disjoint per-worker pointers accepted; overlapping or
  opaque pointer writes rejected with the specific reason.
- Reclamation/escape tests for locals, returned pointers and aliases.
- Native + wasm IR validation where the ABI is exercised.
- Quick gate, conformance sweep, full workspace gate before push, Praetor on
  changed source directories, and a runtime benchmark check showing no
  regression in existing benchmarks.

## 2. #275 — region-aware per-worker writes and storage

### Scope and approach

1. **Region-aware write sets first.**
   - Extend the write-set representation from a global array name to a proven
     region: `(array root, base, stride, extent)` when the index is affine in
     the worker constant and loop variable, e.g. `arr[w * R + r]` or
     `arr[w * RPC + r]` with literal `R`/`RPC`.
   - Reuse the existing affine/index proof machinery where it fits and the
     root+offset effect representation established by #274. Do not duplicate a
     second incompatible pointer-index analysis.
   - Prove pairwise disjointness across pinned workers and reject overlapping or
     non-affine cases conservatively. Keep the existing thread classification
     requirements (`async`/`sync<group>`) intact.
   - Diagnostics name the array, each worker's range, and the overlapping
     range; suggest a disjoint range, `sync<group>`, atomic operation or
     per-worker storage.
2. **Worker-scoped storage only if #274 leaves a real need.**
   - Evaluate whether `thread_local`/worker-block storage buys anything beyond
     typed per-worker slices. If it does, specify allocation, initialization,
     lifetime/reclamation, addressability, cross-worker visibility and ABI
     before adding syntax.
   - Do not add a storage keyword merely to mirror another language; the
     existing Briev storage philosophy (no canonical layout, `thread_local`
     only when it pins a real lifetime/ownership property) decides.

### Alternatives considered and rejected

- **Per-worker array splits plus gather loops:** the status quo that causes the
  generator duplication this issue removes.
- **Name-granular rejection:** safe but blocks valid disjoint concurrent
  writes; the issue is precisely the missing range proof.
- **Assuming any index involving `w` is disjoint:** unsound; indices must be
  proven affine and ranges pairwise disjoint.
- **Silent acceptance of dynamic/unknown indices:** rejected; conservative
  fallback or an explicit synchronization/contract is required.

### Acceptance criteria

- [ ] Four pinned workers accumulate into disjoint regions of one state array
  (`arr[w * R + r]`) without a gather step; native execution matches the
  reference output deterministically.
- [ ] A genuinely overlapping variant (same slot, non-disjoint range, dynamic
  index without proof) remains rejected.
- [ ] The diagnostic names the overlapping range rather than only the array.
- [ ] The `briev-infer` probe can drop per-worker array splits and gathers
  (four workers, one shared output array, region `w * R`) and compile/run.
- [ ] Existing ordered guard sampling and completion-guard publication behavior
  is unchanged; a racy cross-worker read/write is still rejected.
- [ ] If worker-scoped storage is implemented, its lifetime/reclamation and
  cross-worker semantics are documented and tested; if not, the plan records
  why typed disjoint pointers satisfy the acceptance criteria.

### Verification

- Affine-range unit tests: valid strides, symbolic/literal constants, nested
  loops, non-affine and overlapping negative controls with exact diagnostic
  text and positive floor.
- AST/HIR parity tests for region derivation and thread diagnostics.
- `tests/thread_pin.rs`-style multi-worker execution and rejection tests.
- Interpreter/reference and native output parity.
- Quick gate, conformance sweep, full workspace gate before push, Praetor, and
  benchmark comparison for any affected codegen/loop path.

## 3. #280 + #281 — paired GPU prerequisites

### #281 — byte-oriented device ports

- Extend `.abv` port typing beyond `I64 -> Int[]` and `F32 -> Float32[]` to
  cover `UInt8`/`Bit<8>` and `Int8` with matching host ports (`Byte[N]`,
  `Int8[N]`).
- Preserve exact tensor byte lengths on upload; no hidden padding or
  reinterpretation to `Int[]` is required for the native path.
- Make typed byte-array loads first-class (for example a 4-byte-per-lane load
  through the typed pointer path from #274 or an existing typed `Load#` form),
  keeping the byte-packing `Int[]` path documented as fallback.
- Derive widths/variants through the casting graph/type universe, not by
  matching Briev type names in Rust.
- Acceptance: a kernel reads a byte array four bytes per lane step coalesced
  and decodes one quant block per lane; host reference parity within the stated
  tolerance; upload sizes exactly match GGUF tensor byte lengths.

### #280 — resident device arrays and re-armable counted work

- Add a seed-once session API so an array is uploaded once and subsequent
  executes do not re-upload it (no HtoD between launches).
- Add re-armable counted work: reset or supply the launch count per execute
  (for example `gpu.execute(session, n)` or a host-writable scalar field), so
  a second and hundredth launch perform the requested work instead of seeing a
  stale counter of zero.
- Add a timing surface that reports per-launch device or wall time without
  silently changing the work performed.
- Keep the one-shot `gpu.run(...)` path and CPU fallback unchanged; no silent
  fallback that hides a failed GPU path.
- Define session ownership/lifetime/reclamation and concurrent-use diagnostics;
  keep descriptor layout pinned by the ABI/port contract, not by a canonical
  Briev storage rule.
- Acceptance: a GEMV probe runs 100 launches on seeded weights with no HtoD
  between launches; timing scales with work; one-shot compatibility remains;
  CPU reference and GPU output agree at the real shape; PTX and SPIR-V images
  validate.

### Alternatives considered and rejected

- **Keeping only packed `Int[]` ports:** workable fallback, but preserves
  uncoalesced packing/unpacking and hides byte semantics.
- **Re-uploading weights every execute:** defeats the measurable GPU lane and
  cannot certify GMAC/s.
- **A second ad-hoc GPU kernel language/runtime:** rejected; the GPU path must
  reuse Briev type/width derivation and the existing device contract.
- **Timing before correctness:** rejected; timing numbers enter results only
  after a same-geometry, same-commit correctness gate.

### Verification

- `.abv`/host-port compile tests for exact byte lengths, element widths and
  invalid-width diagnostics.
- Byte-kernel decode tests against a host reference within the stated
  tolerance; 4-byte coalesced load shape checked in IR/device image.
- Resident-session tests: seed once, 100 launches, no HtoD between launches
  (verified by runtime instrumentation or trace counters), re-arm correctness,
  independent sessions, ownership/reclamation cleanup.
- One-shot compatibility tests and CPU-fallback parity.
- PTX/SPIR-V validation and the on-device correctness probe at a real shape
  before any benchmark claim (AGENTS kernel-index-math rule).
- Quick gate, conformance sweep, full workspace gate before push, Praetor, and
  a fresh `bash benchmarks/build_and_bench.sh --runtime` baseline/result table
  recorded in this plan before and after performance changes.

## Cross-cutting verification and integration

- Each workstream gets its own plan/result record and focused tests; every
  error path has a positive/negative control. New gates include a disproof
  experiment and a positive floor.
- Before pushing a shared compiler change: `bash scripts/gate.sh quick`, the
  complementary `cargo nextest run -p briev-compiler --lib -E
  'test(~conformance_sweep)' --no-tests fail`, `cargo build` with no new
  warnings, `praetor validate --warn --target <changed dirs>`, and
  `bash scripts/gate.sh full` when touching shared analysis/LLVM/HIR.
- Run the interpreter-vs-backend reference comparison for every new accepted
  construct; update `spec/SPEC.md`, `docs/architecture/`, and `BUGS.md` in the
  same commit as the implementation.
- Any performance claim requires a clean release build and a same-geometry
  correctness gate; use `benchmarks/compare_baseline.sh` where applicable and
  never explain away a regression as noise without the baseline experiment.
- Commit and push each qualified logical step to `main`; comment on and close
  the corresponding issue only after the qualification evidence is recorded.
  Delete task worktrees and regenerable caches when the leg is finished.

## Risks and open questions

- **Bounds-check default:** agreed as contract/guard proof obligation with no
  hidden implicit checks. If real programs need a checked slice mode, bring an
  explicit proposal back to the owner rather than sneaking checks into
  lowering.
- **Alias precision:** pointer effects across calls and container fields may
  require conservative summaries; false positives must be handled with clear
  contracts/diagnostics, not by weakening the gate.
- **Worker region completeness:** prove affine disjointness soundly; preserve
  rejection of overlapping/dynamic cases. The proof must not depend on
  benchmark-specific shapes.
- **GPU API shape:** derive the resident/re-arm API from the actual
  `briev-infer` A4+ probe and existing runtime contracts, not a speculative
  API; session lifetime and host/device synchronization need explicit tests.
- **Subagent integration:** DeepSeek work is reviewed and gated by the root
  agent; no subagent may weaken checks, push directly, or leave generated
  scratch in the repository.

## Results and evidence

Pending implementation for #275/#280/#281. Record exact commits, test counts,
gate paths, benchmark tables and issue closures here as each workstream
completes.

### 2026-12-18T13:14:08+01:00 — #274 pointer/slice mutation

- **Base:** `44d5d7d99` (`origin/main`); isolated worktree on
  `fix/issue-274-pointer-slice`. The parent integration owns review, commit
  and push.
- **Implementation:**
  - Added `Type::Slice { element, len }` through parser, AST display, HIR, type
    universe, casting graph, interpreter and LLVM; `&arr` produces a
    length-bearing slice, `&arr[i]` and `&h.field` produce typed pointers.
  - Typechecking accepts `Slice<T>`, `Ptr<T>`, `Ptr<const T>`, `&T` and
    fixed `&T[N]`, checks fixed-length compatibility, rejects writes through
    read-only pointers and rejects non-addressable temporaries.
  - LLVM lowers slices as `{ ptr, i64 }` (including state fields), shares
    pointer-index/deref store helpers between normal assignment and the
    convergence-loop emitter, and derives field addresses through the existing
    field-layout authority. The interpreter pointer value carries the full
    nested index path so mutations reach the original storage; FFI marshalling
    reads through the pointer.
  - `analysis::pointer_safety` distinguishes local/global/param/heap/external
    roots, propagates pointer taint through aggregates/calls/spawns, and
    rejects escapes, stored pointer params and overlapping mutable aliases.
    `analysis::resource_effects` tracks root+offset effects, slice `.data`
    preservation and transitive parameter effects; `concurrency_gate` and
    `thread_plan` reject opaque writes unless an XOR/sequential exclusion
    already separates the pair.
  - Updated `spec/SPEC.md`, `docs/architecture/features/ptr.md` and
    `docs/architecture/agent-reference.md`. Refreshed two equivalent IR-shape
    pins (`match_arm_binding_leak`, `ptr_match_phi`) for instruction reordering
    introduced by the shared pointer-store path.
- **Acceptance status:**
  - Interpreter and native pointer/slice mutation, fixed-length sugar,
    `Ptr<const T>`, escapes and aliases: covered by the 17-test
    `pointer_slice_mutation` suite.
  - Four pinned workers with disjoint `&Float[4]` slices and `Slice<Float>`
    `.data` writes: accepted; overlapping and opaque variants rejected with
    root-specific diagnostics (`four_workers_with_disjoint_slices_are_accepted`,
    `thread_gate_rejects_overlapping_and_opaque_pointer_writes`,
    `slice_data_projection_preserves_the_state_root_for_the_thread_gate`).
  - Bounds remain contract/guard obligations (no implicit runtime checks);
    fixed-length mismatch and out-of-range checks are covered in the suite.
  - Reclamation/escape and thread/reclamation effect propagation: covered by
    the escape tests and existing gate suites; docs updated in the same tree.
  - The dedicated `briev-infer` probe itself was not built here; the
    four-worker native slice/loop test exercises the same boundary.
- **Verification (2026-12-18):**
  - `cargo check --all-targets` — passed (pre-existing warnings only).
  - `cargo test --test pointer_slice_mutation` — 17/17 passed.
  - `cargo test -p briev-compiler --lib interpreter::eval::tests` — 97/97;
    `interpreter::tests` — 37/37; `analysis::resource_effects` — 11/11;
    `analysis::concurrency_gate` — 8/8.
  - `cargo test --test benchmark_compile every_benchmark_compiles` — passed,
    including `recommender`.
  - `cargo test -p briev-compiler --lib conformance_sweep` — passed.
  - `cargo test --test ir_skeleton` — 3/3 passed after refreshing the two
    shape pins.
  - `bash scripts/gate.sh quick` — passed: 4,587 passed, 0 failed, 3 excluded
    (`target/gate-results/20261218T120319Z-a8be9017df85/manifest.json`).
  - `praetor validate --warn --json --target src` and
    `--target briev-verify/src`: no newly flagged functions or new diagnostics
    relative to `44d5d7d99`; pre-existing baseline debt remains (39 verifier
    diagnostics unchanged).
  - `git diff --check` — clean.
- **Not yet done:** `bash scripts/gate.sh full`, a clean release benchmark
  baseline table (no performance claim is made for #274), and integration
  commit/push.


### 2026-12-18T14:45:00+01:00 — #274 and the paired #280/#281 GPU leg integrated

- **#274 — `d93a4b9b2`** — *Implement pointer and slice mutation with typed
  parameter effects (#274)*. Includes the width-literal ratchet cleanup
  (`config/width-literals.toml` budgets lowered to 427 / 67 / 294 / 76; new
  helpers derive pointer widths from `ptr_int_ty()` and name the fixed slice
  and GEP spellings) after the first full-gate attempt caught that debt.
- **#280/#281 — `a8745d03d`** — *Implement GPU byte ports and prepared-session
  reuse (#280, #281)*. Includes exact `Byte`/`Int8` native ports, byte-port
  SPIR-V/PTX lowering and validation, Vulkan 8-bit feature negotiation and
  aligned word-rounded transfer handling, plus host-compile and device-gated
  seed-once/re-arm coverage.
- **Integration merge — `9d365e85f`** — combined the two branches, resolved the
  `Parser::parse_type` conflict by preserving both `Ptr<const T>` and generic
  array-suffix parsing, and dropped gate-generated `benchmarks/RUNS.md` rows.
- **Combined verification on the integration tree:**
  - `cargo test --test width_literal_ratchet` — 3/3 passed.
  - `cargo test --test pointer_slice_mutation` — 17/17 passed.
  - `cargo test --test abv_runner_parity` — 26 passed, 11 device/linker-guarded
    ignored.
  - `bash scripts/gate.sh quick` — **4,591/4,591** (3 excluded); manifest
    `target/gate-results/20261218T133843Z-ea5b1a156989/manifest.json`.
  - Complementary conformance sweep — 1 passed / 4,312 skipped.
  - `bash scripts/gate.sh full` — **5,156/5,156 passed, 22 skipped**.
- **Environment limitation:** no resident Vulkan ICD or CUDA device is present
  on this host, so the device-only 100-launch/timing and on-device parity tests
  remain ignored here. No GPU performance claim is recorded; #280's device
  acceptance still needs a hardware-qualified run (the host build and guarded
  test are in tree).


### 2026-12-18T16:50:50+01:00 — #275 affine region proofs integrated

- **#275 — `db0c03225`** — *Prove affine state-array regions for worker writes
  (#275)*. Adds `analysis::array_regions` with context-sensitive finite
  arithmetic-progression regions `(root, base, stride, extent)` for bounded
  loops, constants/local affine bindings, pointer/slice argument offsets and
  exact CRT overlap; `ResourceEffects` carries write/read regions and
  completeness, and the thread/concurrency gates consume regions only when both
  summaries are complete while retaining name-granular fallback otherwise.
  Diagnostics name both worker ranges and the exact overlap. Ordered guard
  sampling and completion-guard publication are unchanged.
- **Worker-scoped storage:** deliberately not added. Typed `Ptr<T>`/`Slice<T>`
  views plus affine region proofs satisfy the shared-array acceptance criteria
  without a second allocation/initialization/lifetime model; the reason is
  recorded in the issue 275 plan.
- **Verification:** `analysis::array_regions` 7/7, `analysis::thread_plan`
  32/32, `analysis::concurrency_gate` 10/10, `thread_pin` native probe
  deterministically prints `10 11 20 21 30 31 40 41` from four workers writing
  one shared array; quick gate **4,607/4,607** (3 excluded), conformance sweep
  **1 passed / 4,328 skipped**, full workspace gate **5,173/5,173 passed, 22
  skipped**.

## Change history

- 2026-12-18T09:17:03+01:00 — Plan created before implementation; covers #274,
  #275 and the paired #280/#281 GPU leg in that order.
- 2026-12-18T14:45:00+01:00 — Recorded combined integration and full verification for #274, #280/#281.
- 2026-12-18T16:50:50+01:00 — Recorded #275 region-proof implementation and full verification.
