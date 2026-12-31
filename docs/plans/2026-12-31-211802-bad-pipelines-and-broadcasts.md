---
schema: "codex-work-plan/v1"
created_at: "2026-12-31T21:18:02+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "2bec6709adb99e55cb1b6cd41c19eea58053ca44"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-31-201855-bad-scalar-thresholds.md"]
---

# bad-pipelines-and-broadcasts

## Purpose

Record the proposed .bad value pipeline before extending the comparison broadcasts at 2bec6709a to counted binary and masked operations.

## Approach and alternatives

Keep core §4.4 unchanged. Stage destination-first pipelines separately from shipping arithmetic. Reuse checked array loops with a scalar third argument, splat outside SIMD loops, preserve masked faults and all overlap checks for real arrays.

- Dotted chains overload width and property notation. Explicit data flow decouples source clarity from instruction selection. Defer parser changes and cross-stage fusion until boundary tests exist.

## Scope and documentation

SPEC and roadmap first. Then Linux script arrays, ledger, architecture, Learn Briev, syntax validation, example, tests. Retain shared target and local preview for reuse. Private stage31 evidence.

## Verification

- Disprove via wrong wrap or lane masks, missing bounds, alias divergence, repeated scalar pointer accesses or changed array behavior. Native/QEMU guard pages, randomized scalar references, Cargo build, integration tests including ignored, allocator, conformance, quick gate, IR, matrix, wasm, browser, local site, grammar, links, secrets, Clippy and Praetor comparison.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-31T21:18:02+01:00 — Plan created before implementation.

- 2026-12-31T21:20:30+01:00 — Pipeline proposal committed first as e005296e1. Arithmetic and masked scalar lowering implemented. Initial 28 tests and 36 operation/target guard and randomized suites passed. Stage31 final logs cover scripts/gate.sh quick, nextest conformance, Cargo, IR determinism, Clang matrix, browser, examples and site.
