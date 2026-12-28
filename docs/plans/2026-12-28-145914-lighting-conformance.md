---
schema: "codex-work-plan/v1"
created_at: "2026-12-28T14:59:14+01:00"
timezone: "Europe/Amsterdam"
status: "completed"
baseline_commit: "b768dda646e83823830f8b019bf4876b9dedf0b2"
supersedes: []
superseded_by: []
related: []
---

# lighting-conformance

## Purpose

Stage 4 of docs/architecture/intrinsic-compatibility.md. Compare shared lighting on native, browser WASM and WebGL2 at b768dda64 after the Stage 3 diagnostics plan.

## Approach and alternatives

Extend the WebGL harness and compatibility ledger. Use fixed closed-form references and floating point readback to expose errors hidden by RGBA8. Keep raster coverage separate. Prefer real hardware with explicit renderer evidence, retain a portable software run.


## Scope and documentation

Extend examples/geometry/spatial.bv and tests/graphics_webgl.mjs with paired values and a separate interpolated draw. Document the contract in the graphics guide and compatibility ledger. No compiler or language changes.

## Verification

- Reject wrong shape, illegal interpolation, software in hardware mode, or wrong brightness outside bounds. Run node harness on both modes, check docs and project gates with evidence under /scratch/briev-builds/shared-math/numeric.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-28T14:59:14+01:00 — Plan created before implementation.

- 2026-12-28T15:05:31+01:00 — Native, browser WASM, SwiftShader and ANGLE Vulkan RTX 3060 passed five lighting cases. Host Float lowered to float. At 0.5 both renderers agreed before byte conversion (128 vs 127). Confirmed rejection of mismatched shapes, screen-linear interpolation, SwiftShader fallback and a vertex-normalisation mutation (0.82421875 vs 0.890165). Final checks via numeric/verify include both devices, cargo build, graphics_plan, conformance_sweep, Praetor, gate.sh quick and evidence runner under /scratch/briev-builds/shared-math/numeric. No compiler source change.
