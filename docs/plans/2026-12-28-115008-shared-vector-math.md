---
schema: "codex-work-plan/v1"
created_at: "2026-12-28T11:50:08+01:00"
timezone: "Europe/Amsterdam"
status: "completed"
baseline_commit: "ab64683ff580537fb921d1ca419f956f7a1f35f1"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-28-112637-intrinsic-interpretation.md"]
---

# shared-vector-math

## Purpose

Stage 1 of intrinsic compatibility on ab64683ff. Add usable spatial mathematics on host and graphics lanes with explicit boundaries.

## Approach and alternatives

Use Briev stdlib for CPU/WASM fixed three-component values and column transforms, graphics primitives for matching GLSL functions. Keep the existing declared numeric reductions intact. Avoid changing tensor buffer representation or pretending to import arbitrary modules. Reject if noncommuting transforms, negative shape checks or shared numeric cases disagree. Update ledger and guide.

- No alternative selected yet; record any material tradeoff before implementation.

## Scope and documentation

Identify affected files, contracts and documentation before implementation.

## Verification

- Exercise native and WASM fixtures, graphics CLI and emitted GLSL, project gates and evidence under /scratch/briev-builds/shared-math. Check resource availability before builds.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-28T11:50:08+01:00 — Plan created before implementation.

- 2026-12-28T11:55:57+01:00 — At the spatial fixture the ordinary contract checker rejected even the constant proof 0.0 <= 1.0 at a clamp call. Use an explicit bounds guard while preserving the ordered-bounds requirement. Reactive rendering also requires a one-shot completion flag. DeepSeek Flash supplied contract and fixture alternatives. Verified Float is Float32 and retained the GLSL unit normal rule. Native and Chromium WASM fixtures, WebGL2 SwiftShader pixel readback (76,8,0) and 20 graphics tests passed.

- 2026-12-28T12:09:53+01:00 — Scoped to named Float32 Vec3 and Mat3 helpers plus graphics primitives. See BUGS.md for Add# result type panic. Native release and browser WASM passed, WebGL SwiftShader tested all six generated pairs. Quick gate passed (4728 compiler library and 245 integrations plus verifier), conformance passed, Praetor on changed directories, opt verification and IR determinism passed. No hardware GPU claim. Final logs under /scratch/briev-builds/shared-math/evidence.
