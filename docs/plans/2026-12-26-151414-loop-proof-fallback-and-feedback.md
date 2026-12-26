---
schema: "codex-work-plan/v1"
created_at: "2026-12-26T15:14:14+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "e8470a3a5c777027989234c94c9edfbf7f8a1a7f"
supersedes: []
superseded_by: []
related: []
---

# loop-proof-fallback-and-feedback

## Purpose

Close verifier return coverage, pursue shared counted CPU fallback lowering, and measure analysis edit feedback.

## Approach and alternatives

Independent slices, isolated from dirty main. Reuse typed verification and HIR loop decisions, and retain the existing CLI measurement.

- No alternative selected yet; record any material tradeoff before implementation.

## Scope and documentation

Identify affected files, contracts and documentation before implementation.

## Verification

- Run forced-failure and positive controls, project gates, same-work performance comparisons, and device checks for affected accelerator paths.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-26T15:14:14+01:00 — Plan created before implementation.

## 2026-12-26 scope and baseline

Base e8470a3a5. [Previous evidence](2026-12-26-142705-pe6-and-compiler-measurement.md) contains the failing verifier controls, measured CPU splice, and clean/analysis edit timings. Preserve unrelated edits and formatting. No syntax changes.

- **Verifier:** Check reachable early returns before and inside the loop against the callable's postcondition, using the precondition/invariant and path appropriate to each return. Keep induction obligations for paths that continue. Unsupported returns must not yield an authoritative proof. Explicit, inferred, and convergent loops require correct control flow, including gated txn semantics. Activate the existing disproof tests once fixed, retain a clean-loop control and cover valid early returns. Update BUGS and the proof inventory. PE-6 call-result optimization remains separate from this correctness fix and needs discharged dependencies.
- **Fallback:** Reuse generic counted lowering only with HIR evidence for induction, progress, state observation, effects, and stable bound. Retain the proven-safe existing fallback when the new path does not apply. Both lanes already emit loops. The earlier intervention with the same dispatch envelope reduced 0.902 s to 0.172 s user CPU at matched geometry. A fresh full baseline must precede any performance implementation, with an after table, reference outputs, a second shape and stall/observability controls. Verify IR and actual device at real geometry before push. Extend the existing architecture ledger.
- **Feedback:** Measure an analysis edit in addition to the CLI-only edit without modifying the checkout. Preserve existing JSON compatibility. Require a test showing that the analysis source really changes, that the timing is attributed to the right scenario and that all work stays inside scratch. Preserve readme/runbook wording where needed. Tests plus project tooling gates. This change only measures latency, so no runtime speedup is claimed.

## Implementation and baseline status

Agnes free tier reviewed the feedback patch. The isolated feedback patch (`605c3fe2d`) adds `analysis_module_rebuild_s` and retains `whitespace_rebuild_s`. All 113 Python tooling controls passed. A first run on a fresh worktree lacked `target/`, causing an existing gate fixture to stop before the mocked Cargo call. Creating the normal target directory restored the full tooling suite. The Rust quick gate is running separately on the isolated worktree.

Fallback tracing found that existing typed loop descriptors prove direction and a stable bound but do not establish an exact unit update on every continuing path. The current wrapper can also publish a negative bound after zero body iterations, while the shared loop would leave zero. Reusing the emitter requires a stronger progress/effect certificate and matching completion semantics. A conservative route keeps nonpositive bounds on the current lane, checks the original guard after the same zero seed, and batches only if the residual guard is proved stable and effect-free. The full pre-change runtime baseline is running after a clean release build in the fallback worktree. Keep compilation and probe timing separate where possible and record any load affecting comparisons.

### 2026-12-26 verification and follow-up

- Cargo feedback integrated locally as `7373f9714`. The identical tooling diff passed isolated quick 5019/5019, complementary conformance 1/1, and Python tooling 113/113. The focused Python control passed again after integration. The disposable Rust build cache was cleaned after preserving the gate evidence in `target/loop-proof-fallback-feedback-20261226/`.
- Clean release baseline from `e8470a3a5` completed using the full runtime harness with exit 0. `nbody_newton_accel` matched C checksums at smoke and timed bounds and measured 0.907160 s vs 0.105660 s user CPU (8.5855×). `bridge_multi` was explicitly unavailable because Node koffi is absent. Full row evidence is in `target/loop-proof-fallback-feedback-20261226/fallback-runtime-baseline.log`. The accelerator wrapper still uses its existing lowering pending implementation and proof.
- Both original verifier disproofs passed when run explicitly against the intermediate draft. Supplemental controls for prefix mutation and changed parameters passed. A weak invariant still allowed the draft to generate a hard violation on an abstract path never observed in the executable. Reject or qualify this form unless there is a concrete witness. Keep the patch isolated until the control passes. A second review also found an independent guarded-binding shadowing fixture with invalid SSA dominance. Preserve that diagnostic as a new triage candidate rather than extending this verifier slice into codegen.
