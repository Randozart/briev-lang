---
schema: "codex-work-plan/v1"
created_at: "2026-12-31T20:18:55+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "ab12f8a361997fd083e0436cc50c50c0381269a2"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-31-195926-bad-vector-comparisons.md"]
---

# bad-scalar-thresholds

## Purpose

Extend ab12f8a36 so counted comparisons accept one shared threshold without a repeated array.

## Approach and alternatives

Unbracketed comparison RHS is a 32-bit scalar, bracketed RHS remains an array. Distinct leaf ABI. Snapshot register low word, hoist SSE2/NEON splat and RV64 sign extension. Keep forward alias safety and bounds for actual arrays.

- Limit to comparison RHS. Left scalars are expressible by reversing the predicate. Avoid temporary arrays and scalar loads inside vector loops.

## Scope and documentation

Linux .bad script parser, code generation, ledger and rationale, regression tests, runnable example, SPEC, architecture, Learn Briev, syntax validation and roadmap. Retain shared target and local preview for reuse, private stage30 logs.

## Verification

- Disprove by unequal repeated-array results, high bits, mixed leaf collisions, alias errors, overreads or late traps. Native/QEMU guard pages and randomized checks, Cargo build, integration tests including ignored, allocator, conformance, quick gate, IR, matrix, wasm, browser, local site, grammar, links, secrets, Clippy and Praetor comparison.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-31T20:18:55+01:00 — Plan created before implementation.

- 2026-12-31T20:21:38+01:00 — Implemented RHS scalar selection, distinct leaves and ledger recipe. Initial debug run passed 27 script tests and 30 target/condition guard and differential cases. Final stage30 checks rerun after simplifying x86 register use, including scripts/gate.sh quick, nextest conformance, Cargo, IR determinism, Clang matrix, browser, examples and site.
