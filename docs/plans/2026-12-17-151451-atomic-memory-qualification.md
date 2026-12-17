---
schema: "codex-work-plan/v1"
created_at: "2026-12-17T15:14:51+01:00"
timezone: "Europe/Amsterdam"
status: "done"
baseline_commit: "fb6c5fd3cd0324b77f26ee6a2419c1d38aa9b310"
supersedes: []
superseded_by: []
related:
  - "docs/plans/2026-12-17-104750-next-native-stability-batch.md"
---

# atomic-memory-qualification

## Purpose

Qualify the atomic memory-ordering surface for #276: complete address, width and
ordering coverage in the front end and native emitters, and make the GPU
element-atom lowering honest on each target.

## Language decision (2026-12-17)

Briev lowers to what each target best handles. The default ordering remains
`seq` and is still the strongest ordering request. Each target maps it to its
own strongest correct form:

- native LLVM: native `seq_cst` instructions;
- PTX: the target's standard sequentially-consistent pattern — `fence.sc.sys`
  plus acquire/release atomics and stores (the same shape LLVM's NVPTX backend
  emits);
- Vulkan/SPIR-V, which has no sequentially-consistent atomic or fence:
  Device-scope `AcquireRelease | UniformMemory` atomics with a full
  `OpMemoryBarrier(AcquireRelease | UniformMemory)` for a `seq` request. This
  is the strongest ordering Vulkan exposes and is documented as a target bound
  rather than a cross-device C++ `seq_cst` guarantee.

Explicit `relaxed`, `acquire`, `release`, `bartered`, and `seq` map directly
where available. The element-addressed `AtomicAddAt#`, `AtomicSubAt#`,
`AtomicXchgAt#` and `AtomicCasAt#` accept the same optional trailing ordering
arguments as the pointer family. CAS success and failure orderings are
validated by the front end; SPIR-V carries both semantics, while PTX uses the
success ordering for its single atom instruction (never weaker on failure).
Native `Atomic*At#` remains explicitly diagnosed as unsupported checked
element addressing, as #276 permits.

## Approach and alternatives

Add ordering-position metadata for the `*At#` family, validate every optional
ordering argument in the typechecker (including CAS pairs), and route the
resolved order through shared helpers into the SPIR-V and general-PTX
emitters. Keep the native LLVM ordering mapping unchanged.

- Rejected: silently lowering `seq` to `relaxed` or `bartered` on Vulkan or
  requiring every GPU atomic to spell an explicit ordering. That would either
  weaken the source pin or make ordinary device atomics unusable.
- Rejected: emulating cross-device C++ `seq_cst` in Vulkan. Vulkan has no
  sequentially-consistent operation or fence; the generated bound is documented
  explicitly instead of being presented as a universal guarantee.

## Scope and documentation

Update `src/intrinsic_signatures.rs`, the typechecker, SPIR-V and PTX atomic
lowering, ordering tests and fixtures, and the atomic sections of
`spec/SPEC.md`, `docs/architecture/backend-contracts.md` and
`docs/architecture/gpu-offloading.md`. Record confirmed defects in `BUGS.md`.

## Verification

- AST/HIR parity for pointer-family and element-family atomics, including
  omitted and explicit orderings, invalid ordering words, illegal CAS pairs,
  width-parameterized load/store and a two-worker producer/consumer.
- Native LLVM IR checks for `atomicrmw`, `cmpxchg`, `load atomic`, `store
  atomic`, and `fence`, including matched and missed CAS.
- SPIR-V validation with `spirv-val --target-env vulkan1.3` for each supported
  ordering and CAS pairs, asserting the emitted semantics and the `seq`
  barrier; PTX assembly with `ptxas -arch=sm_86` for each ordering, including
  the `seq` fence pattern.
- Run `cargo nextest` focused atomic/thread tests, quick gate, complementary
  conformance, Praetor comparison against the baseline, and the full workspace
  gate before push. Report absence of a real GPU device honestly.

## Results and evidence

- **Implementation:** completed the ordering/width matrix for the
  address-based and element-addressed atomic families. `AtomicCasAt#` now
  accepts its legal six arguments; the native 8-byte `AtomicLoadN#` path no
  longer emits an invalid `zext i64 ... to i64`; widths are required to be
  literal 1/2/4/8 bytes; read-only and write-only orderings are validated
  before codegen.
- **Target lowering:** native LLVM keeps native orders. PTX `seq` emits the
  NVPTX pattern `fence.sc.sys` + acquire/sys atomic; explicit orderings map at
  GPU scope. Vulkan/SPIR-V maps `seq` to Device-scope
  `AcquireRelease|UniformMemory` plus `OpMemoryBarrier`; a `seq` CAS failure
  uses the legal `Acquire|UniformMemory` arm. The Vulkan form is documented as
  a target bound, not C++ `seq_cst`.
- **Tests:** `atomic_memory_matrix` (width/order matrix, diagnostics, native
  run), `atomic_cas_ordering`, and the two-worker publication test pass on
  AST/HIR modes. PTX and SPIR-V unit tests validate generated PTX with `ptxas`
  and SPIR-V with `spirv-val --target-env vulkan1.3`; explicit orderings and
  CAS pairs are asserted structurally.
- **Gates:** `scripts/gate.sh quick` passed **4562/4562**; the complementary
  conformance sweep passed **1 passed / 4285 filtered out**; full workspace
  gate passed **5082/5082, 21 skipped**. Praetor reported no new per-function
  findings for the new atomic helpers after grouping their operands; the
  existing project-wide warnings remain.
- **Documentation:** updated `spec/SPEC.md`,
  `docs/architecture/backend-contracts.md`, `docs/architecture/gpu-offloading.md`
  and `BUGS.md`. No GPU device was available; device execution is not claimed.
