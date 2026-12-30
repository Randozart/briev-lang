---
schema: "codex-work-plan/v1"
created_at: "2026-12-30T12:46:09+01:00"
timezone: "Europe/Amsterdam"
status: "active"
baseline_commit: "845eeecd912d644ca8b1fd809c4b64252866bc49"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-30-095510-checked-uniforms.md"]
---

# graphics-host-descriptor

## Purpose

G7.2 on 845eeecd9. Derive a deterministic typed WebGL2 host descriptor from the same resolved plan as the three existing outputs.

## Approach and alternatives

Publish a fourth sidecar with typed leaves, rates, source positions, liveness, layouts and dependency and artifact identities. Rebuild in memory for explicit read-only bundle verification.

- Embedding dead fields in bindings would break the live-only ABI. Trusting bundled hashes alone misses stale dependencies.

## Scope and documentation

Graphics loader, plan, publication, CLI, architecture and roadmap. Preserve dynamic API. No direct RBV imports yet.

## Verification

- Graphics plan CLI tests including relocated builds, matrices, dead fields, changed helpers, mismatched files and publication failure. Any stale acceptance or path-dependent bytes refutes the design. Run builds, quick gate, sweep, Praetor, WebGL devices, IR and toolchain matrix, verified-development run and status. External sibling g72 evidence.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-30T12:46:09+01:00 — Plan created before implementation.

- 2026-12-30T12:52:00+01:00 — 43 graphics plan tests passed, including relocation and reorder, inactive and implicit parameters, rectangular layout, a helper edit with identical shaders, mixed or missing artifacts, and blocked descriptor publication. Added --check-bundle and documented its stable-directory requirement. Final gates and source-bound reviews retained externally in g72.
