---
schema: "codex-work-plan/v1"
created_at: "2026-12-29T16:45:41+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "0515a0b6715c5366c432449678f18357f249c7b3"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-29-133617-graphics-hardening.md"]
---

# graphics-control

## Purpose

G3. Distinguish value rate, legal stage and inherited control in graphics decisions on 0515a0b67.

## Approach and alternatives

Intersect legal domains over data and predicate edges, track active guards across helpers, validate consumer placements before WebGL publication. Show evidence in explain and diagnose illegal crossings at the helper.

- Rate alone misses uniform tests nested in varying control. Keep derivatives and barriers unsupported until their requirements can be proven.

## Scope and documentation

Shared graphics plan, CLI tests, SPEC 9.9 and graphics architecture. Preserve interfaces and host semantics.

## Verification

- Rebind draw to vertex, vary predicates and nested controls, reject illegal stage and capability use. Refuted by wrong stage or escaped divergence. Run graphics_plan, build, quick, sweep, Praetor, WebGL software/hardware/draw, determinism and matrix, verified-development against 0515a0b67. External evidence in sibling g3 directory.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-29T16:45:41+01:00 — Plan created before implementation.
