---
schema: "codex-work-plan/v1"
created_at: "2026-12-21T12:37:48+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "bc235fcff44cd21e73b8f2762914cb8e8d1b8270"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-21-120055-checked-hir-first-integration.md"]
---

# checked-proof-delegation

## Purpose

Commit pending records and delegate the next compiler batch at bc235fcff. The isolated audit lacks 101 source types.

## Approach and alternatives

Preserve the metaprogramming proposal and gate history. Request independent DeepSeek drafts for checked body proof identity, adversarial tests, expanded cast coverage, compilation timing and interpreter measurement. Keep candidates outside the tree pending review.

- Avoid caching proofs before checking revision boundaries. Reject reuse on stale specialization, scope drift or a changed proof result. Reject performance hypotheses without repeatable controlled gains.

## Scope and documentation

Documentation and delegation only. Preserve rationale and formatting. No SPEC, API or code change. Update backend contracts with any future implementation.

## Verification

- Check pending run entries against available manifests, offline Markdown links, staged diff and clean status. Inspect returned drafts against source and record limitations. Subsequent integration requires negative controls, build, quick, complementary conformance, Praetor and full before shared analysis push.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-21T12:37:48+01:00 — Plan created before implementation.

### 2026-12-21 · Dispatch and review

The seven pending gate records agree with their local manifests on commit,
outcome and counts. Keep the interrupted and failed runs alongside the
passes. Preserve the December 19 metaprogramming proposal as historical
research. Its presence does not adopt new syntax or a stdlib API.

Five parallel DeepSeek V4.1 Flash briefs used the compiler at `bc235fcff`.
These are draft assignments. No worker has write access to the checkout.

| Assignment | Review before integration |
| --- | --- |
| Checked proof inputs | Keep the AST, universe, checked program and target width together. Rechecking unresolved forms alone still leaves the AST prover in charge. Require a verified fact to inform an actual proof and a negative control that fails without it. |
| Independent proof tests | Vary a callee or width with names fixed. Distinguish a violated obligation from an unproven one and from a missing report. Separate CLI runs cannot establish in-process cache correctness. |
| Expanded cast census | Count final checked inputs separately from isolated files. Replace recursive Debug formatting with stable expression categories. Reconcile totals with a positive floor. |
| Compilation timing | Separate lowering, annotation and verification under the existing timing switch. Distinguish pre-proof and final layout invocations. Compare emitted IR with timing disabled and enabled. |
| Interpreter measurements | Compare direct index lookup with whole field evaluation on alternating product schemas. Assert values before timing and retain missing-field errors. |

Use the [previous integration results](2026-12-21-120055-checked-hir-first-integration.md)
for baseline measurements. Review returned drafts against the compiler revision
before testing. No compiler behavior or benchmark improvement is claimed here.
