---
schema: "codex-work-plan/v1"
created_at: "2026-12-15T15:37:23+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "c134da319b8c31943139829cace7a5407ba207c9"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-15-131227-hir-operand-port-and-frontend-inventory.md", "docs/plans/2026-12-15-150921-shared-hir-hold-input.md"]
---

# shared-resolved-syntax-expansion

## Purpose

Give build, check, test and checked HIR lowering one ordered post-Resolved syntax pass sequence.

## Approach and alternatives

Extract only the six duplicated syntax passes into pipeline.rs and preserve the entry-specific import handling and BEAST snapshot ordering. Reuse the helper from hir/frontend.rs. Avoid moving later type-dependent passes into source preparation.

- No alternative selected yet; record any material tradeoff before implementation.

## Scope and documentation

Identify affected files, contracts and documentation before implementation.

## Verification

- Baseline c134da319. Prove a Resolved callback contributes a variadic call before specialization. Compare exact LLVM IR for that fixture and a native generic fixture. Run plugin pipeline, quick, complementary conformance, locked build, Praetor, AST/HIR parity and determinism. Evidence /tmp/briev-resolved.Erq3IJ.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-15T15:37:23+01:00 — Plan created before implementation.

## 2026-12-15 implementation record

Keep the Resolved callbacks and BEAST snapshots at the entry points. Share
only the ordered syntax expansion after the callbacks. Sharing import
handling here would couple package resolution modes, the build's ABV
callback, and the standalone HIR helper's already-resolved inputs. No
compiler optimization or language semantics change. The architecture guide
describes the boundary and the helper preserves each pass's rationale.

The local VITRIOL worker Lapis Occultus recommended making the callback
inject the only call with a new arity and checking its observable result.
The positive control replaces an Int-returning helper with a two-argument
variadic call. Baseline build emits the specialized sum__2 call, while check
and test accept the fixture and the test returns 9.

Final verification uses plugin pipeline, quick, complementary conformance,
locked build, Praetor, release LLVM parity and determinism, and exact IR
comparison for the ordering control and the native generic fixture.
Drift in acceptance, output, or either IR module falsifies this extraction.
Evidence is retained under /tmp/briev-resolved.Erq3IJ.
