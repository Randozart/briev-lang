---
schema: "codex-work-plan/v1"
created_at: "2026-12-15T14:41:36+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "5fcd81abdb23d416261ba518aa2271ee72de9463"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-15-140102-shared-typed-plugin-boundary.md", "docs/plans/2026-12-15-110926-software-hold-hir-activation.md"]
---

# software-hold-after-typed-edits

## Purpose

Enforce file-scope software hold on the program produced by Typed plugins.

## Approach and alternatives

Keep authored hold laws, initializers and writer bodies in the live Typed AST. Check a temporary elaborated copy when an authored law exists, so entry proofs can rely on its generated writes. Expose inferred signatures to Typed reflection and reuse the checked copy when callbacks make no edit. Otherwise derive from the edited AST and check the new result before consuming guard proofs.

- Moving elaboration entirely after Typed would break entry-goal proofs
  that rely on a generated transition, as the baseline reachability control
  demonstrates. Retaining generated assignments in the editable program
  could let an edit leave stale writes behind. A checked copy avoids both
  problems and is allocated only for programs with assignment laws.
- The local VITRIOL worker Lapis Occultus recommended retaining the law
  through callbacks. Keeping the original node needs no transient flag.
  The final program must rederive writes from edited bodies before checking.

## Scope and documentation

Share preparation and final elaboration in `src/pipeline.rs`. Keep the
HIR pass in `src/hir/software_hold.rs` and update its ordering comment,
the IR architecture guide, the agent reference, and BUGS.md. Move the
build's opt-in HIR audit to the resulting program. Preserve the electronics
lane. The boundary still returns a checked AST and the later plugin stages
keep their existing semantics.

## Verification

- Baseline 5fcd81abd accepts both the contradictory and guard-disjoint Typed replacement under build, check and test. Preserve the baseline entry-goal proof that depends on a generated write. Check Typed replacement, insertion and startup/activation outputs, HIR and AST emitter parity, quick and complementary conformance, locked build, and Praetor comparison. Evidence /tmp/briev-hold-typed.tMtktq.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-15T14:41:36+01:00 — Plan created before implementation.

## 2026-12-15 implementation record

The focused controls cover the conflicting replacement, the same write
under a closed-door guard, activation by an inserted writer, and an
observation-only callback that reflects an inferred output alongside a
hold-dependent entry goal. The insertion control observes the value in
the writer and returns it to both the interpreter and native callers.
The CLI tests use private output paths for parallel execution.

The first check's inferred outputs remain visible to Typed reflection.
A change discards the elaborated copy and its guard proofs. With no
assignment law, preparation does no copy. Final gates include the two
focused integration binaries, quick, complementary conformance, a locked
build, LLVM IR comparison against both native baselines, emitter parity,
determinism, and Praetor comparison under src and tests. Logs and source
hashes live in /tmp/briev-hold-typed.tMtktq.
