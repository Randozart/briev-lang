---
schema: "codex-work-plan/v1"
created_at: "2026-12-31T18:57:17+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "e61650c203cc347964c5987a4a1e371cbbba4e1c"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-31-182422-bad-vector-tails.md"]
---

# bad-vector-reductions

## Purpose

Extend e61650c20 with counted 32-bit array reductions to symbolic scalar registers.

## Approach and alternatives

REDUCE.OP.nx32 with associative wrapping ADD/MUL or AND/OR/XOR, identity for zero, unsigned result. Share array extent validation. Linux private leaves for baseline targets. Keep instruction selection rationale near lowering.

- SUB is order sensitive. Exclude it and defer masked or hardware-specific scalable operations.

## Scope and documentation

Parser and generated assembly, ledger, grammar, example, SPEC, architecture, Learn Briev, roadmap. Retain shared target and local preview for reuse. Private stage27 evidence.

## Verification

- Disprove by scalar differential checks, wrong high bits or identity, invalid extent, guard-page overread or missing trap. Cargo build, integration tests including ignored, allocator, conformance, quick gate, IR, matrix, wasm, browser, preview, Clippy and Praetor comparison, grammar, links and secrets.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-31T18:57:17+01:00 — Plan created before implementation.

- 2026-12-31T19:00:55+01:00 — Implemented five associative operations, shared extent checks, private Linux leaves and ledger entries. All 24 bad_script_data tests including cross_data and 15 protected reduction checks at lengths 0–33 passed in debug. Final logs in private stage27. Release checks use scripts/gate.sh quick, nextest conformance_sweep, cargo test, kernel_wasm_gate.py --disproof, playground browser-check, local site, ll_determinism_check and toolchain_matrix.

- 2026-12-31T19:01:40+01:00 — Praetor flagged nested test loops during validation. Compute the scalar reference prefixes in one pass per operation instead of repeatedly folding the same input. Refreeze before final checks.
