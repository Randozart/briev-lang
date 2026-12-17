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

## Change history

- 2026-12-17T10:47:50+01:00 — Plan created before implementation.
