---
schema: "codex-work-plan/v1"
created_at: "2026-12-28T13:18:03+01:00"
timezone: "Europe/Amsterdam"
status: "completed"
baseline_commit: "41bdf0d1d00cf2417215982269f1281f533a4ab2"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-28-115008-shared-vector-math.md"]
---

# graphics-helper-imports

## Purpose

Integrate Stage 1 (41bdf0d1d) with bb206d241 before introducing ordinary Briev helpers into WebGL2 draws. Preserve active HIR edits in main.

## Approach and alternatives

Resolve selective relative .bv imports from each source path. Keep lexical names separate and share evaluation limits. Reject cycles, state and unrepresentable effects. Avoid textual concatenation or interpreting arbitrary host code. Update graphics guide and compatibility ledger. Only merge main when its index is available.

- No alternative selected yet; record any material tradeoff before implementation.

## Scope and documentation

Identify affected files, contracts and documentation before implementation.

## Verification

- Fail on name capture, skipped contracts, wrong stage or mismatched native and browser lighting. Exercise CLI check, explain and build, native and WebGL readback, Rust tests, conformance, project gates and evidence under /scratch/briev-builds/shared-math/imports.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-28T13:18:03+01:00 — Plan created before implementation.

- 2026-12-28T13:43:23+01:00 — Stage 1 integrated on local main fd27fa41e. DeepSeek Flash suggested lexical isolation tests and wrapped lighting. Shared helper passed native and WASM, WebGL SwiftShader yielded 207. All 22 graphics tests, quick gate, conformance, IR determinism, changed-directory Praetor and local links passed on integration branch. Final combined validation logs under /scratch/briev-builds/shared-math/imports/evidence. No physical GPU test.
