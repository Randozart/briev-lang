---
schema: "codex-work-plan/v1"
created_at: "2026-12-30T19:15:54+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "5639791a5e57dc31e8fe71106c77166dadd0fd0b"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-30-185253-bad-private-control.md"]
---

# bad-call-selection

## Purpose

Spill-safe callable frames and bounded target-specific decision evidence for unqualified calls

## Approach and alternatives

Allocate pins, reload scratch and virtual saves before spill space. Keep links outside that frame. Compare whole-program candidate assembly per site and repeated callee group. Reject illegal alternatives. Preserve explicit boundaries.

Use static emitted instruction estimates with penalties for spills and calls instead of speculative CPU timings. Bound trials and keep ties inline. A mismatched result, misalignment, missing forced call or worse selected score falsifies acceptance.

## Scope and documentation

Allocator and private ABI, script invocation, source portability report, CLI, tests, sample, SPEC section 20, dialect guide, Learn and roadmap. Defer profile data, partial inlining and tail calls.

## Verification

- Test nested spills and saved registers, alignment and return propagation, automatic and forced forms, ledger parity on three CPUs. Run quick, allocator, conformance, clippy, Praetor delta, IR, matrix, web, links and secrets.

## Results and evidence

Clean 5639791a5 baseline. DeepSeek Flash reviewed stack order and cost-policy hazards. Private stage12 evidence.

## Change history

- 2026-12-30T19:15:54+01:00 — Plan created before implementation.

- 2026-12-30T19:23:34+01:00 — Implemented bounded whole-program scoring and --portability --calls. Ties keep the current decision, including accepted groups. A legal inline baseline remains required. Initial 18 pressure probes passed. The example returned 42 on all three CPUs despite different choices. Final evidence in private stage12 logs for cargo build, allocator, five integration suites including ignored cases, nextest conformance, clippy, Praetor delta, quick, full IR determinism, matrix, release probes, kernel and site qualification, grammar, links and secrets.
