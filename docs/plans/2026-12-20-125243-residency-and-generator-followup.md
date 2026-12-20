---
schema: "codex-work-plan/v1"
created_at: "2026-12-20T12:52:43+01:00"
timezone: "Europe/Amsterdam"
status: "active"
baseline_commit: "3f5246b457d5cacf8dc62477e9b74d5e7ff3a37c"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-19-1530-issue280-hw-qualification.md", "docs/plans/2026-12-20-120901-inferred-string-constants-330.md"]
---

# residency-and-generator-followup

## Purpose

Make prepared CUDA GEMV acceptance repeatable and verify the existing compiler path for explicit build-time inputs.

## Approach and alternatives

Reuse the parity-clean striped GEMV and documented prepared receiver. Check numerical parity and actual device launch and copy counts at two work sizes. Establish whether the existing EnvGet stage path can supply a typed composite call. Check the existing playground deploy seam.

- A completion-label test cannot count cached graph launches. Nsight graph-node records observe completed GPU operations. Keep timing as a reported measurement until clocks and load can be controlled.

## Scope and documentation

Briev #280 fixture and profiler assertions, #323 compiler behavior, #289 integration inventory. No compiler lowering or benchmark optimization planned.

## Verification

- Baseline correct standalone 20.48 MB GEMV, with 101 CUDA launches and no array transfer during the sequence. Verify exact kernel and transfer counts, intentional failure on missing launch, positive source and target coverage, quick and complementary conformance gates.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-20T12:52:43+01:00 — Plan created before implementation.

- 2026-12-20T12:57:25+01:00 — DeepSeek V4.1 Flash proposed the CUDA trace checks and the compiler build-input regression. Adapted the proposals to actual graph-node records and Briev syntax. The harness passed both sizes with exactly 101 kernels each and rejected a real 100-kernel run. The build-input test passed capability denial and both baked outputs with a changed runtime environment. Logs are under /tmp/briev-followup. #289 implementation is already merged. The separate Learn site still needs embed integration and deployment qualification.
