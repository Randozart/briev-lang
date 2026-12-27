---
schema: "codex-work-plan/v1"
created_at: "2026-12-27T15:58:51+01:00"
timezone: "Europe/Amsterdam"
status: "completed"
baseline_commit: "7f89fea4c73d2ed04ca35fe30c6f5da84e072b5e"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-27-155328-abv-transform.md"]
---

# abv-matrix-layout

## Purpose

Repair shape-aware GPU buffer storage and host projections across native compute targets.

## Approach and alternatives

Trace shape through the shared lowering path. Prefer explicit array normalization at device ABI boundary over scattered matrix-specific fixes. Keep row-major indexing and type metadata through checking. Update accelerated-briev.md, BUGS and relevant layout comments.


## Scope and documentation

GPU field lowering, runner projection, regression fixtures, BUGS.md and accelerated-briev.md. The host uses a checked fixed array of the full element count.

## Verification

- Validate SPIR-V, PTX generation, shape mismatch diagnostics, device and host transform results, quick, conformance, build and Praetor.

## Results and evidence

The 16-component transform ran on Vulkan and CUDA. The rectangular and overflow probes passed. Local logs in the abv-graphics build directory include matrix3.log, vulkan.log, cuda.log and the subsequent verification run.

## Change history

- 2026-12-27T15:58:51+01:00 — Plan created before implementation.

- 2026-12-27T16:04:30+01:00 — Shape-aware GPU storage and fixed-size host transfers use the same element count. DeepSeek Flash drafted the fixture and reviewed the layout and tests. Retain the scalar host oracle and verify the actual device trace.
