---
schema: "codex-work-plan/v1"
created_at: "2026-12-28T10:20:25+01:00"
timezone: "Europe/Amsterdam"
status: "completed"
baseline_commit: "66f822226490fc399938324334b0f2e30b4755aa"
supersedes: []
superseded_by: []
related: ["2026-12-28-085350-semantic-transparency-wave.md"]
---

# reactor-qualification-record

## Purpose

Reconcile the current roadmap with compiler 66f822226, its hosted jobs and device coverage.

## Approach and alternatives

Update docs/ROADMAP.md H2 and V1–V5 using the existing wave, test and application evidence. Keep historical plans intact. Partial results cannot certify entire targets. No source, language contract, pin or rationale comment changes.

Retain the original application measurements as history. Replacing those measurements with a single success label would hide differences between the GPU projection, a full decode and cross-driver parity.

## Scope and documentation

Only the current summary, queue and qualification rows of the [roadmap](../ROADMAP.md) change. The [first wave](2026-12-28-085350-semantic-transparency-wave.md) owns the runtime table.

## Verification

- Check all 66 stable IDs, queue references, offline links, diff and upstream SHA. Cross-check results against logs and hosted jobs.

## Results and evidence

The [compiler commit](https://github.com/Randozart/briev-lang/commit/66f822226490fc399938324334b0f2e30b4755aa) passed 5,064 quick tests, the separate conformance sweep and 5,900 workspace tests with 26 skipped. All 44 runtime checks passed. The 42 generated LLVM modules were byte-identical to the baseline. Concurrent builds limit timing comparisons.

The [hosted quarantine job](https://github.com/Randozart/briev-lang/actions/runs/52260415435) could not initialize CUDA or Vulkan. Locally, running the 13 ignored cases from [ABV runner parity](../../tests/abv_runner_parity.rs) serially passed 12. The first CUDA arm of `prepared_cuda_restores_a_real_scalar_read` passed before the forced Vulkan arm failed at instance creation. Standalone `vulkaninfo --summary` also failed with ERROR_INCOMPATIBLE_DRIVER. The installed NVIDIA userspace version was 620.85.02 and the loaded kernel module was 620.73.04. Rerun the whole paired case after driver reconciliation. No driver or system changes made.

## Change history

- 2026-12-28T10:20:25+01:00 — Plan created before implementation.
- 2026-12-28T10:37:10+01:00 — The four workflows for 66f822226 completed successfully, including required workspace and cross-target checks. The nonblocking quarantine failure above remains visible. Roadmap review found 66 unique IDs and 16 queue rows with no unresolved objective references.
