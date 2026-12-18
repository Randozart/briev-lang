---
schema: "codex-work-plan/v1"
created_at: "2026-12-17T10:47:50+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "602b18d83370498eb2f2fb7ea0fce141cc7513c6"
supersedes: []
superseded_by: []
related:
  - "docs/plans/2026-12-16-093604-open-issue-roadmap.md"
  - "docs/plans/2026-12-17-082227-document-ordered-worker-phase-migration.md"
  - "docs/plans/2026-12-16-153840-gpu-guarded-write-eligibility.md"
  - "docs/plans/2026-12-16-223429-native-cas-ordering.md"
  - "docs/plans/2026-12-14-225220-process-global-ownership.md"
---

# next-native-stability-batch

## Purpose

Close the remaining correctness and qualification blockers after the explanation
reports and deterministic reactive-region chains landed. The batch prioritizes
issues that can reject a valid program, accept a wrong program, or hide a runtime
failure; feature expansion waits until these are closed.

## Ordered scope

1. **#270 and #273 — phased multi-worker reactors.**
   Verify the merged ordered guard sampling, phase-handoff proofs and
   deterministic HIR/AST region chains against the real q15–q18 workloads.
   Apply the documented migration protocol in the downstream `briev-infer`
   checkout rather than relying on scratch copies. Require release and debug
   native builds, source goldens, and a completed q18 runtime check. Keep #273's
   first-class phase/sync syntax as a separate design slice after the ordinary
   explicit publication path is fully qualified.

2. **#272 — GPU write ownership.**
   Re-probe the recorded collision cases before editing eligibility: two
   independently injective sites that alias an element (`y[i]` and `y[i + 1]`),
   a guarded projected write (`y[i >> 5]`), and cancelling or width-changing
   indices. Prove local affine aliases and active-item domains independently,
   then require pairwise disjointness across every potentially aliasing store
   site. Route rejection to the GPU eligibility diagnostic with the original
   source index. Require AST/HIR parity, structured SPIR-V validation, PTX
   validation where supported, negative collision controls, and on-device
   output checks when hardware is available.

3. **#276 — atomic memory qualification.**
   Exercise the complete address, width and ordering matrix through the AST,
   HIR and native emitters. Cover matched and missed CAS, omitted and explicit
   success/failure orderings, invalid pairs, mixed ordinary/atomic access, and a
   two-worker producer/consumer. Keep unsupported native element and device
   forms behind actionable capability diagnostics. Resolve or explicitly bound
   the Vulkan sequentially-consistent lowering limitation before closing.

4. **#254 — process-global reclamation and escape boundaries.**
   Carry allocation provenance from process-global initializers to managed
   exits on both emitters, and prove that externally retained or borrowed
   aliases are excluded. Cover normal return and early `endprogram`, verify a
   retained FFI pointer survives, and keep an old-behavior control that the new
   leak test catches. Diagnose unresolved ownership intent at the boundary that
   needs a strategy or ambiguity declaration.

5. **#278 — reactor trace and stall diagnostics.**
   Once the correctness issues above are qualified, add opt-in
   `--trace-reactor` / `--reactor-stall-ms=N` observability that distinguishes
   an idle scheduler from a worker that entered and failed to complete. Keep the
   default build quiet and preserve exit status and emitted IR.

Deferred until this batch closes: first-class phase/sync syntax (#273), mutable
views/thread-local storage (#274/#275), prepared GPU residency and byte ports
(#280/#281), and the RBV/publishing/playground features (#268/#269/#289).

## Approach and alternatives

The baseline is `origin/main` at `602b18d83`. A concurrent local checkout has
unpushed thermal-replay work and must be reconciled separately; it is not used
as the base for this batch. Each issue gets a focused implementation and
evidence slice, with independent analysis/review delegated to DeepSeek 4.1 Flash
over OpenCode Go where useful and local Kintsugi for private work. Proposed
symbols, paths, proofs and tests are reviewed against the repository before
execution; compiler behavior and hardware claims are verified locally.

For #272, the alternative of merely substituting local aliases into the old
`is_linear_in` predicate is rejected because it cannot prove a guarded domain or
pairwise disjointness across multiple stores. For #254, enabling initializer
tracking without an external-escape proof is rejected because it invalidates
retained FFI pointers. For #270, adding syntax before qualifying the explicit
publication protocol is rejected because it would hide a proof gap behind a
keyword.

## Affected contracts and documentation

Update the relevant architecture and specification text with each landed
behavior: `docs/architecture/concurrency-and-modifiers.md`,
`docs/architecture/gpu-offloading.md`, `docs/architecture/keyword-taxonomy.md`,
`docs/architecture/proof-vs-shape.md` where proof obligations change, and the
corresponding `spec/SPEC.md` sections. Record confirmed compiler defects in
`BUGS.md`. Preserve existing commentary and append results to historical plans
instead of rewriting them.

## Verification

- Run `bash scripts/gate.sh quick`, the complementary compiler-library
  conformance command, `cargo build`, Praetor on every changed source directory,
  and `bash scripts/gate.sh full` for shared-analysis changes. Use Kani for the
  safety-critical concurrency or reclamation predicates changed by this batch.
- #270: q15–q18 release and debug builds, byte-identical source goldens, and
  completed native runtime observations. Do not infer parity from LLVM emission
  alone.
- #272: negative collision controls, guarded-projection positive controls,
  AST/HIR parity, structured SPIR-V/PTX validation, and real device execution
  when the target is available.
- #276: full ordering/width matrix and a two-worker producer/consumer test on both
  native emitters; device lowering checked against the declared ordering.
- #254: normal and early managed exits on both emitters, retained-alias and
  borrowed-alias controls, and a control proving the old compiler fails the leak
  check. Report Memcheck availability honestly.
- Keep logs under `/tmp/briev-stability-batch-20261217/` while working, retain
  durable results in the plans, and remove disposable build targets and scratch
  copies before handoff.

## Results and evidence

Record actual outcomes, commits, affected contracts and evidence links as each
issue is completed.

### 2026-12-17T14:49:55+01:00 — #272 implemented and qualified

- **Implementation:** `50743c80e2363a892864359ec30c1cd6501112ae` — *Prove GPU
  write ownership and lower guarded kernels (#272)*.
- **Shared proof:** `src/analysis/gpu_write_proof.rs` is now the one proof used
  by both AST and HIR acceleration analysis. It substitutes immutable
  body-local `let` bindings, derives arithmetic-progression active work-item
  domains from dominating preconditions and guards, evaluates affine indices,
  and checks every pair of store sites to the same state array. Unsupported,
  mutable, cancelling, and nonlinear indices are rejected conservatively with
  the original source index in the diagnostic.
- **Soundness fix during qualification:** fixed-`foreach` offsets could make the
  loop-adjusted rhs interval zero-width while the unadjusted constant still
  differed. Passing that unadjusted constant let distinct work items collide
  undetected (for example `4*i+j` with `j = 4` and `2*i+k+1` with `k = 3` both
  write `y[8]` from items 1 and 2). The exact collision path now uses residual
  `0`; the regression test is
  `fixed_foreach_loop_offsets_cannot_hide_cross_work_item_collisions`, with a
  safe-offset control.
- **Guarded lowering:** SPIR-V emits structured selection
  (`OpSelectionMerge` + `OpBranchConditional`); the general PTX emitter emits a
  predicated skip and now lowers the index bitwise/shift operations needed by
  row/lane decompositions. The GPU capability table enables `guarded_stmt`.
  Architecture, SPEC and BUGS records were updated in the same commit.
- **Verification:** focused accel tests **69 passed**; targeted
  `abv_runner_parity` eligibility/validation tests **2 passed**; quick gate
  **4561/4561 passed**; complementary conformance sweep **1 passed**
  (4284 skipped); full workspace gate **5079 passed, 21 skipped**; Praetor
  reports **0 findings** in the new module and no new per-function findings in
  changed files relative to `7556deeed`; `spirv-val --target-env vulkan1.3`
  returned 0 and `spirv-dis` showed the guard selection around the store; the
  PTX build produced a ptxas-compiled CUDA ELF cubin. No GPU driver is present
  (`vulkaninfo` and `nvidia-smi` cannot create a device), so no on-device
  execution claim is made.
- **Model contribution:** a DeepSeek 4.1 Flash review through OpenCode Go
  confirmed the universal store-disjointness obligation, immutable-local
  substitution, guard-restricted domains, the shared AST/HIR proof, joint site
  checking, and conservative rejection. The implementation, refactor,
  regressions and verification were done locally in the repository.
- **#270 (downstream, still open):** `/home/randozart/Desktop/Projects/briev-infer`
  commit `daa3b3a` carries the q15–q18 completion-bit publication migration; no
  remote is configured there. Scratch qualification logs were removed with the
  interrupted `/tmp` worktree, so rerun q15–q18 qualification before closing
  #270. Issues #276, #254 and #278 remain the next planned work.

### 2026-12-17T19:44:24+01:00 — #276 and #254 implemented and qualified

- **#276 — `456c4bbda`** — *Complete atomic width and ordering matrix (#276)*.
  Atomic ordering validation and `AtomicOrder` mapping now cover the
  address-based and element-addressed families; `AtomicCasAt#` accepts its
  legal six-argument form and rejects a seventh; `AtomicLoadN#`/`AtomicStoreN#`
  require literal widths 1/2/4/8; read-only/write-only ordering constraints are
  enforced; native 8-byte load no longer emits an invalid `zext i64 -> i64`.
  PTX lowers `seq` to `fence.sc.sys` plus acquire atomics, and Vulkan maps `seq`
  to `AcquireRelease | UniformMemory` with a memory barrier (documented target
  bound, not C++ `seq_cst`). Verification: quick gate 4562/4562, conformance
  sweep pass, full workspace gate 5082/5082 (21 skipped); no GPU device claim.
- **#254 — `558a511f3`** — *Complete process-global reclamation and foreign
  ownership (#254)*. Direct process-global initializer allocations are proven
  process-private and reclaimed on normal and early managed exits; non-direct
  and destructured initializers keep the suspended boundary. The proof is
  implemented in both AST and HIR reclamation and checked by parity tests.
  `frgn` parameters accept `borrow`/`consume`; unannotated object-pointer
  parameters reached by initializer storage get a call-site diagnostic naming
  the parameter and both fixes. Direct/bridge foreign-call emission now uses
  recorded widths via `canonical_ptr` instead of a mismatched `inttoptr i64`.
  Verification: focused ownership/reclamation/parity suites pass; width-literal
  ratchet lowered to 433; quick gate 4564/4564; conformance sweep pass; full
  workspace gate 5087/5087 (21 skipped); Praetor reports no new or changed
  diagnostics on touched files. Memcheck was unavailable; leak evidence uses a
  malloc/free wrapper and an atexit retained-pointer control.

### 2026-12-17T20:05:35+01:00 — #270 and #273 qualified and closed

- `briev-infer` at `daa3b3a567af2154717d9525befa26206d5aee75` was qualified in
  the real checkout against release `brievc` from `558a511f3` (SHA-256
  `3c260246…`). `brievc check --validate` passed for `q15_reactor`,
  `q16_reactor`, `q17_mtp`, and `q18_chat`; all four `build`s linked and emitted
  the ordered sequence `briev_workers_start(4, …)` -> `briev_workers_release()`
  -> `briev_workers_wait()` exactly once. Native runs exited 0, wrote empty
  stderr, and matched the checked-in goldens byte-for-byte (q15 1913 bytes, q16
  1913, q17 1786, q18 5849). The pre-migration negative control remains
  rejected with 21 concurrent guard/write diagnostics. Evidence:
  `/tmp/briev-infer-daa3b3a.cOuuIL`.
- **#270** closed as resolved by ordered guard sampling and the documented
  completion-guard publication path. **#273** closed as not planned for new
  syntax: the user decision is no first-class phase/advance primitive; the
  sanctioned mechanism is documented in
  `docs/architecture/concurrency-and-modifiers.md` and covered by
  `tests/thread_pin.rs`.

### 2026-12-17T22:31:24+01:00 — #301 parallel LLVM lowering implemented

- **#301 — `d0758e06b`** — *Lower parallel iteration into LLVM loop licences
  (#301)*. Brings the standalone `parallel` keyword through lexer/parser,
  AST/HIR acceleration analysis, formatter, vocabulary and highlighter;
  adds `analysis::parallel_loop` with the affine write-disjointness and
  pure-callee proof; and consumes it in LLVM emission. Proven independent
  maps receive `llvm.loop.parallel_accesses` plus one `llvm.access.group` on
  state/global accesses and pure calls; float loops receive the
  `parallel -> approx` reassociation licence; `seq foreach` emits
  `llvm.loop.vectorize.enable = false`; plain `foreach` remains
  metadata-free. Nested loops restore the enclosing callable's numeric
  licence instead of leaking an outer loop's licence.
- Unprovable `parallel` bodies conservatively keep vectorization but are not
  marked memory-parallel; the spec documents this safe fallback rather than
  silently claiming memory independence. Q18's inner `q_row_dot` folds remain
  precise because they are separately defined callees; annotating them
  `parallel`/`approx` is required to reassociate them.
- Verification: quick gate **4574/4574** (3 excluded), conformance sweep pass,
  full workspace gate **5104/5104** (21 skipped), focused parallel tests,
  `opt -passes=verify`/`clang -O3 -flto`, real Q21 IR check (112
  `parallel_accesses`, 336 access-group markers), and Praetor no new
  diagnostics (three pre-existing findings resolved).

### 2026-12-17T23:00:00+01:00 — #278 reactor trace and stall diagnostics implemented

- **#278 — `fb96d4f32` (merged at `61984b3a9`)** — *Add opt-in native reactor
  tracing and stall diagnostics (#278)*. Adds compile-time `--trace-reactor`,
  `--reactor-stall-ms=N`, and `--reactor-stall-abort` flags to `brievc
  run/build/test`; default emitted IR and link inputs are unchanged. The
  separate opt-in C runtime owns node/tick tracing and a detached monotonic
  monitor that distinguishes `reactor idle: no node fired` from `reactor
  stall: worker=...` for a fired node that did not complete, with snapshot
  output and optional nonzero abort. Ordered workers sample trace operands
  before release; `brievc test` forwards traced child stderr while preserving
  stdout goldens.
- Verification after merging #301: focused reactor/thread/parallel/tooling
  suites pass (including 10 reactor-trace tests and the active blocking-worker
  stall test), width-literal ratchet passes, quick gate **4574/4574**,
  conformance sweep pass, full workspace gate **5114/5114** (21 skipped), and
  Praetor reports no new or changed diagnostics for touched files.


### 2026-12-18T08:00:00+01:00 — #300 WASM struct-handle boundaries fixed

- **#300 — `6c4399ade` + `b34140a37`** — *Preserve WASM struct handles across
  state and lists (#300)*. StaticStruct state slots now use the boxed
  `BOXED_WORD` (`i64`) carrier instead of deriving an `i128` from aggregate
  size metadata; collection/array element reads widen StaticStruct handles to
  that carrier before match joins, returns, and call boundaries. The wasm
  parity harness's `briev_bits_to_str` stub now preserves dynamic string
  length. Added `tests/issue300_wasm_struct_handles.rs` and the
  `struct_handles_issue300.bv` wasm-parity fixture.
- Verification: focused `issue300_wasm_struct_handles`, `wasm32_parity`, and
  `width_literal_ratchet` suites pass; quick gate **4574/4574** (3 excluded),
  conformance sweep pass, and full workspace gate **5115/5115** (21 skipped).
  Praetor reports no new diagnostic class on touched files.


### 2026-12-18T08:35:00+01:00 — #302 observable liveness through indexed state writes

- **#302 — `41589edf8`** — *Fix observable liveness through indexed state
  writes (#302)*. Generalizes AST/HIR transition-graph liveness across all
  assignment target shapes and lets loop-shape classification consult the
  global live set, so a field written in one transaction and read by another
  (including through `seen[1] = h; Print#(seen[1])`) remains loop-carried.
  Folded-loop exits publish machine-carried fields to `%State` before hoisted
  post-loop reads clear the phi map. The `float16_roundtrip` golden now prints
  `15015` instead of `1500`. Added AST/HIR parity regressions and a
  cross-transaction loop-shape test.
- Verification: focused transition-graph/parity/Float16 tests pass; quick gate
  **4587/4587** (3 excluded), conformance sweep pass, and full workspace gate
  **5128/5128** (21 skipped).
- Reconciliation: replayed the unique local-main commits onto current
  `origin/main` — periodic temporal anchors, conditional ownership/local
  shadowing fix, formatting commit for `tests/common/mod.rs`, and the
  integer-bound `foreach` shorthand; the superseded local parallel-iteration
  lineage remains replaced by origin's newer lowering.

## Change history

- 2026-12-17T10:47:50+01:00 — Plan created before implementation.
- 2026-12-17T14:49:55+01:00 — Recorded #272 implementation, soundness fix, guarded lowering and full verification.
- 2026-12-17T19:44:24+01:00 — Recorded #276 and #254 implementation and gate verification.
- 2026-12-17T20:05:35+01:00 — Recorded #270/#273 downstream qualification and closure.
- 2026-12-17T22:31:24+01:00 — Recorded #301 parallel LLVM lowering and verification.
- 2026-12-17T23:00:00+01:00 — Recorded #278 reactor trace/stall implementation and merged verification.
- 2026-12-18T08:00:00+01:00 — Recorded #300 WASM struct-handle implementation and full verification.
- 2026-12-18T08:35:00+01:00 — Recorded #302 liveness fix and local/remote reconciliation.
