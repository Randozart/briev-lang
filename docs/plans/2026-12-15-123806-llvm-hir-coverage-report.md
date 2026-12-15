---
schema: "codex-work-plan/v1"
created_at: "2026-12-15T12:38:06+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "20dd249957de36339c0985847e6fdf0881a0efb3"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-15-115943-hir-authority-and-native-stability.md"]
---

# llvm-hir-coverage-report

## Purpose

Expose which LLVM emission paths still consume AST, using distinct counts for paired statements, missing and rejected body pairs, AST emission, operand adapters, and pure inserts.

## Approach and alternatives

Add opt-in module-level counters at existing decisions and emit one report through LLVM generation. Keep reporting out of IR and preserve codegen order. Compare output with reporting enabled and disabled.

- Reconstructing coverage from HIR nodes or emitted IR misses legacy emission and optimized-out work. Count the decisions while they occur and document the scope of each metric.

## Scope and documentation

LLVM generation shared by native, Webstack and GPU host. Update the architecture reference with the flag and limits.

## Verification

- Baseline 20dd24995 has zero paired fallbacks for iter_chain_multi but positive AST adapter visits. Run forced native, fallback, missing-pair, rejection, adapter and insert controls, CLI output comparison, quick, complementary conformance, build, and Praetor. Keep full logs under /tmp/briev-hir-coverage-validation.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-15T12:38:06+01:00 — Plan created before implementation.

## Implementation boundary

The flag `BRIEV_HIR_COVERAGE` enables per-module counters that reset for
each liveness round. The public LLVM generator reports only the returned
round. The metric labels describe the exact call sites counted.
They overlap and are unsuitable as a coverage percentage. The nested guard
pair check runs before condition emission, so a rejected pair reaches the
AST path without partial HIR condition output.

The former compiler builds the generic fixture with the flag but emits no
report. The new CLI control requires one report, positive HIR and AST work,
and byte-identical LLVM IR with reporting on and off. Unit controls force
paired refusal, absent pairing, length mismatch and insert skip.

The local VITRIOL provider reported Lapis Occultus. Its review emphasized
distinguishing insert skips from fallback and making the AST dispatcher
visits explicit. The corresponding counters are checked at their emission
sites. Evidence and full logs are under `/tmp/briev-hir-coverage-validation`.
