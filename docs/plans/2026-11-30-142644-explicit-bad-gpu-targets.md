---
schema: "codex-work-plan/v1"
created_at: "2026-11-30T14:26:44+01:00"
timezone: "Europe/Amsterdam"
status: "active"
baseline_commit: "67646b3e119a0a8e4fbc178ad6e4c726a15d6df4"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-11-30-105725-reactor-fusion-four-way.md"]
---

# explicit-bad-gpu-targets

## Purpose

Make GPU target selection use the correct BAD variant and refuse unsupported variant targets.

## Approach and alternatives

Keep the portable packaged default. Route explicit PTX through the same authored override and geometry validation. Add an explicit Vulkan-only selection for standalone .abv without changing the existing spirv package behavior. Require a runtime driver with a compatible image.

Keep the existing spirv backend as a portable package. The vulkan CLI selection strips CUDA and OpenCL images. Explicit PTX uses the shared override and places the resulting bytes in the CUDA descriptor. Runtime ignores drivers that cannot consume any image.

## Scope and documentation

Affects standalone accelerator builds, target validation for marked BAD declarations, runtime image selection, and the BAD device fixture. Host imports retain their known-write safety contract. PTX currently targets sm_86.

## Verification

- Reproduce direct PTX skipping authored BAD. Test explicit NVIDIA and Vulkan package images, a BAD body excluded on Vulkan, unsupported target names, existing dual packaging, device results, and repository checks.

## Results and evidence

Local verification and image evidence are under `target/bad-target-selection/`.

## Change history

- 2026-11-30T14:26:44+01:00 — Plan created before implementation.

- 2026-11-30T14:32:16+01:00 — The first direct hardware run selected the authored CUDA unit and exposed stale fixture offsets. Correct the addresses and require the full device oracle. NVIDIA-only builds must carry the PTX in the CUDA descriptor. Vulkan-only builds cannot invoke the PTX assembler. When ptxas rejects authored PTX, preserve its diagnostic. A portable package cannot advertise CUDA for an incomplete reactor. Verify quick, conformance, build, BAD device gate, release IR determinism and Clang matrix, plus per-target compiler tests.
