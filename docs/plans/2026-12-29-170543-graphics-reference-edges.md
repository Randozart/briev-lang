---
schema: "codex-work-plan/v1"
created_at: "2026-12-29T17:05:43+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "5b8228d3529fe4ebde7817c5759aef961ac8a78b"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-29-133617-graphics-hardening.md"]
---

# graphics-reference-edges

## Purpose

G4. Qualify conservative structured shader lowering on 5b8228d35 beyond the two G2 sample centres.

## Approach and alternatives

Exercise nested pure helpers with uniform Float32 and raster inputs, exact dyadic references, signed zero, adjacent values, covered edge pixels and deliberately incorrect boundaries. Check emitted branch scope independently of pixel results.

- Avoid a no-op compiler switch. Use the existing unoptimised WebGL path as the reference and isolate the harness invocation for later G5 comparisons.

## Scope and documentation

Graphics CLI tests, WebGL acceptance, fixture and graphics architecture. No expanded numerical guarantees or driver performance claims.

## Verification

- Wrong pixel, eager branch arithmetic or undetected predicate mutation refutes the reference. Run graphics_plan, WebGL software/hardware/draw, build, quick, complementary sweep, Praetor and verified-development against 5b8228d35. Evidence outside tree in ../g4.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-29T17:05:43+01:00 — Plan created before implementation.
