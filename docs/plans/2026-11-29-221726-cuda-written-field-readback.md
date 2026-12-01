---
schema: "codex-work-plan/v1"
created_at: "2026-11-29T22:17:26+01:00"
timezone: "Europe/Amsterdam"
status: "completed"
baseline_commit: "0a603ae593feff32574ad26475481986d426543f"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-11-29-215210-abv-runner-parity-attention-performance.md", "benchmarks/results/2026-11-29-abv-decode-readback.md"]
---

# cuda-written-field-readback

## Purpose

Reduce synchronous CUDA device-to-host traffic at the existing resident path observability boundary, preserving every output and host-owned field.

## Approach and alternatives

Reuse is_write projection spans for an optional driver range callback. Coalesce overlapping or adjacent spans, synchronize once, validate ranges against the allocation, and preserve the existing host scatter in descriptor order. The non-range and image paths retain their current staging behavior.

- A compiler-generated transfer schedule would avoid per-readback span setup but would change the descriptor ABI. Larger work such as kernel fusion or moving the host observation boundary is independent.

## Scope and documentation

Rust resident runtime, internal C driver table, CUDA staging, regression checks, and GPU offloading architecture. Keep the existing descriptor-driven scatter rationale, entry points, shader and scheduler contracts, and all other drivers.

## Verification

- Compare full and range copies on the same RTX 3060, unchanged dispatch geometry and numeric oracle for every attention and row-dot output. Refute if output changes, transfer bytes do not fall, or repeated synchronized pull and end-to-end medians fail to improve. Prior probe evidence and all 44 native benchmark rows are in the linked result. Run clean release runtime baselines at HEAD and candidate as well, plus quick, conformance, cargo build, Praetor no new findings, determinism, and Vulkan resident runner parity. Keep raw evidence under /tmp/briev-readback-evidence.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-11-29T22:17:26+01:00 — Plan created before implementation.

- 2026-11-29T22:25:46+01:00 — The live transfer audit found that generated descriptor tables mark every touched array as written. The fused and row-dot paths therefore still copied nearly their whole projections. Use the schedule write set for ordinary compiler-derived kernels, and preserve conservative array readback whenever raw PTX overrides, split companions, or enabled fusion decisions make the node write set insufficient. Validate actual generated C descriptors and GPU output independently of byte-identical device images. A/B the actual emitted C with corrected flags before changing the emitter. The fallback control remains required for unknown write effects.

- 2026-11-29T22:37:57+01:00 — Precise emitted write sets and CUDA range staging pass the generated-runner device trials on the RTX 3060. The fused Briev step drops from 1,816 to 190 µs p50 with async dispatch. Read-only state, a deliberately failed transfer, and conservative fallback have separate controls. Fifteen embedded images match the baseline byte for byte. The measured report and exact native controls are in the companion benchmark result. Large artifacts are kept with target/abv-readback or the scratch build directory.

- 2026-11-29T22:50:26+01:00 — Both RTX 3060s reproduced the warm-device gains. The Vulkan numeric oracles and guarded runner passed. Quick passed 4,190 checks, conformance passed, 13 IR comparisons were deterministic, and all three clang matrix rows passed with the retained fixture. Praetor has zero new findings. The bounded exhaustive range test passed 262,144 combinations. Kani reached its limits without producing a proof. Both full native benchmark runs finished with identical verdicts across all 44 rows. The device timings and native before-and-after table are in the [readback results](../../benchmarks/results/2026-11-29-cuda-written-field-readback.md).
