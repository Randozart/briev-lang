---
schema: "codex-work-plan/v1"
created_at: "2026-12-20T11:42:46+01:00"
timezone: "Europe/Amsterdam"
status: "active"
baseline_commit: "542462b978a87cc6e44d8beb8693e7688ebfff6f"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-20-080021-stability-batch-328-327-314-326.md"]
---

# stdlib-memory-native-stability

## Purpose

Reconcile #321 and #322 branch work and audit #323, #280 and the native stability gates.

## Approach and alternatives

Review the existing branch with DeepSeek, then integrate only validated issue work. Keep byte operations explicit and preserve layout freedom. Verify GPU residency against the existing import receiver and transfer evidence. Review proposed environment input alongside explicit generator arguments.

- A compiler intrinsic or syntax extension for memory helpers would duplicate existing operations. Hold GPU API changes until a real device test identifies a gap.

## Scope and documentation

Stdlib API, behavioral tests and memory-tier documentation, plus read-only investigations into compile-time inputs, GPU readiness and skipped tests.

## Verification

- HEAD 542462b97 with recorded full gate 5388 passed and 22 skipped. Run focused native memory tests with guards and nonzero offsets, inspect emitted copy IR, run quick and complementary conformance gates, cargo build and applicable diagnostics. Verify GPU device availability and distinguish smoke coverage from acceptance workloads.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-20T11:42:46+01:00 — Plan created before implementation.

## Parallel investigations

- DeepSeek V4.1 Flash reviewed #323 and recommended explicit generator inputs for reproducibility. Its suggested typed composite parameters mixed with `...Expr`, which current Briev rejects. A local probe passed four literals through `Expr` parameters. A second probe read an environment variable with `$const name = EnvGet$(...)` and `--allow-sys-query`, carried it through an explicitly typed top-level constant, built the program and demonstrated that a different runtime environment leaves the baked value unchanged. The denied invocation diagnosed the missing capability. An inferred string constant on this path produced invalid LLVM IR. Keep #323 open for actual generator migration and track the inference defect separately.
- DeepSeek V4.1 Flash audited #280. The existing prepared reduction passed on the RTX 3060 host and the explicit timing compile test passed. The reduction trace counts wait labels. It does not record every dispatch or array transfer. Acceptance still requires dispatch and transfer counts for 100 resident GEMV launches, a 20 MB weight probe and completed-launch timings at multiple work sizes. Extend observation at the existing runtime submission boundary, including recording replay, while keeping the receiver name caller-defined.
- The nextest inventory accounted for all 22 default skips. Eleven are GPU tests, nine are verifier checks selected by the explicit verifier gate, one is a real-Z3 protocol check, and one is an arena diagnostic probe. The GPU smoke test above ran explicitly. Existing `bv_stress` compares interpreter and native behavior, verifies emitted IR and samples optimization parity and ASan. Extend that harness for future stability work.

## Final checks

Run `bash scripts/gate.sh quick`, the complementary conformance sweep,
`cargo build`, Praetor on changed source directories, the positive and
negative memory fixtures, native `copy_block` IR inspection, and wasm32 IR
verification. Keep logs under `/tmp/briev-wave-542462b97` and the quick gate
manifest under `target/gate-results`.

- 2026-12-20T11:49:17+01:00 — Integrated the #321/#322 library and fixture from feat/midlevel-metaprogramming. DeepSeek V4.1 Flash reviewed width semantics and copy boundaries. Valid live ranges and non-overlap are caller obligations inherited from Copy#; signed integer inequalities do not prove memory validity or provenance. The statically refuted negative length is diagnosed. Coverage includes unaligned widths, signed values, copy adjacency, zero length and guards.
