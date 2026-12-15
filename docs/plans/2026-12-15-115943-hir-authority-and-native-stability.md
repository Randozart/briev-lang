---
schema: "codex-work-plan/v1"
created_at: "2026-12-15T11:59:43+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "2cc0f95e268f399c7fd0d38493a24c2f46a86b5f"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-11-02-typed-hir.md", "docs/plans/2026-11-04-typed-hir-h3-h5-execution.md", "docs/plans/2026-11-30-233021-plugin-scheduler-ownership.md", "docs/plans/2026-12-15-110926-software-hold-hir-activation.md"]
---

# hir-authority-and-native-stability

## Purpose

Finish the H3–H5 migration with one validated semantic program shared by build, check, test, and native emission. Maintain native correctness and performance throughout.

## Approach and alternatives

Inventory remaining AST dependencies, then transfer authority one consumer at a time. Use software hold as the first end-to-end migration. Preserve a parity oracle until each consumer has independent evidence of coverage.

- A single cutover would bundle fidelity, proof and emission failures. Keeping dual semantic implementations indefinitely would preserve drift. Transfer authority in slices, with a named compatibility boundary and an exit test for each slice.

## Scope and documentation

Compiler frontend, proof and effect consumers, interpreter, native LLVM emission and the remaining backend adapters. Update the architecture reference with each authority transfer. Update SPEC §9.4.2 only when additional hold behavior is implemented and verified.

## Verification

- Record the current coverage census and freeze fixtures. Run repository gates, applicable emitter and device checks, and compare performance against a source-bound baseline before retiring each compatibility boundary.

## Baseline

Local `main` is at `2cc0f95e2`. HIR is the default LLVM path, with an AST
opt-out and per-statement AST fallback. Backend analysis builds HIR from
the transformed AST. Build, check and test each call the software hold
pass. It reads HIR and projects edits back to AST before contract checking.
The test interpreter loads AST. The hold commit passed 4,498 quick-gate
tests, complementary conformance, and native hold controls in both modes.
These results establish the starting point for the migration. They do
not establish full HIR coverage or a performance baseline.

See the [original HIR design](2026-11-02-typed-hir.md), the
[H3–H5 execution record](2026-11-04-typed-hir-h3-h5-execution.md), the
[plugin scheduler plan](2026-11-30-233021-plugin-scheduler-ownership.md),
and the [software hold activation plan](2026-12-15-110926-software-hold-hir-activation.md).

## Implementation sequence

1. **Measure where AST still owns a decision.** Trace build, check and
   test through plugin expansion, contract checking, analysis, interpreter
   execution and LLVM emission. Record each semantic consumer's input,
   owner and reason for fallback. Reuse the HIR unsupported audit,
   statement counters and parity fixtures. For each target lane, record
   the number of successfully exercised programs and callables,
   native-HIR and fallback counts, and the reason for every exclusion.
   Prove the census detects a deliberately forced fallback. This inventory
   is the first handoff and determines the order of later ports.
2. **Establish one checked semantic boundary.** Share frontend preparation
   and HIR construction across the three entry points while preserving
   their existing project-resolution and test behavior. Resolve lexical
   binding identities and source locations. Make types, effects and proofs
   belong to the HIR revision that produced them. Inventory late plugin
   edits and check that each is either read-only or invalidates and
   rechecks the affected facts before consumption. Prove this with a
   positive early edit and a negative late edit that would otherwise leave
   a stale fact.
3. **Move software hold end to end.** First preserve the current Boolean
   subset. Give compiler-generated writes fresh identities, check them
   with the same contracts as authored writes, and make scheduling and
   observation consume the same lowered body. Retire the hold-specific AST
   projection when those consumers and the reference interpreter have
   parity. Then extend proofs for scoped locals, instance state, chained
   laws and convergent updates. Use call effects and alias evidence to
   distinguish writes that preserve the invariant from unresolved writes.
   Treat concurrent or host-visible observation as a separate proof
   obligation. SPEC §9.4.2 remains the acceptance contract.
4. **Retire native fallback by statement and expression family.** Resolve
   missing semantic facts in the frontend and keep physical layout in the
   target. First close each family under direct native HIR emission,
   including generic and member bodies. Then remove its duplicate AST
   analysis and emitter after the corpus has a positive coverage floor
   and zero fallback for that family. Use the same evidence to migrate
   the remaining target adapters. Retire the global AST opt-out only
   after the supported consumers meet their exit criteria.

Native correctness fixes advance in parallel with this sequence. Review
the contracted-call fix in PR #258 for issue #257, then prioritize #254,
which needs proof of initializer provenance and external escape. Keep
the confirmed signed-zero CLI bug as a separate regression. Avoid
coupling any of these fixes to a compiler-wide cutover.

## Evidence required for each transfer

- Match acceptance, rejection and diagnostic locations across supported
  entry points. Cover startup, an observed activation, close-then-clear,
  mutually exclusive paths, stale facts across calls, and a known
  contradiction for the hold slice. Keep a negative control for every new
  verifier or census gate.
- Run the quick gate, complementary conformance sweep, build and Praetor
  checks. Run full before pushes touching shared analysis. For emitter
  work, compare compatible LLVM IR using `benchmarks/hir_emit_ab.sh` while
  the AST oracle is available. Follow with observable-output parity and
  emitted-IR validation for the affected native and WebAssembly paths.
  Run the existing device checks for device-sensitive changes.
- Before a performance-sensitive implementation, record a clean release
  baseline for all runtime benchmarks under the repository protocol.
  Include compile time, runtime and binary size where the slice can
  affect them. Use the locked baseline worktree for controlled A/B.
  Explain any emission difference and attach same-geometry correctness
  checks before using timing to decide whether to flip a consumer.
- A consumer transfer is disproved by a diagnostic or output regression,
  stale HIR facts after an edit, unaccounted fallback, reduced corpus
  coverage, or a reproduced performance regression. Keep the existing
  authority until the failing case is addressed. Capture evidence per
  commit so unrelated failures remain distinguishable from regressions.

Delegate the read-only census and bounded fixture reviews through the local
VITRIOL provider. Use the reported model identity in the work record and
verify the findings against source and local commands. Parallelize only
independent consumers after the shared boundary is agreed.

## Results and evidence

This plan records the migration sequence. The first implementation
deliverable is the AST-dependency inventory and its coverage controls.

## Change history

- 2026-12-15T11:59:43+01:00 — Plan created before implementation.
