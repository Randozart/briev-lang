---
schema: "codex-work-plan/v1"
created_at: "2026-12-17T07:47:26+01:00"
timezone: "Europe/Amsterdam"
status: "completed"
baseline_commit: "da588240c24c5e3e4933b0130dea14fcc5b65004"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-16-214642-rbv-node-dispatch.md"]
---

# temporal-anchors

## Purpose

Preserve the temporal anchor proposal for joint language design.

## Approach and alternatives

Relate typed clocks and temporal opportunities to guards, existing triggers and watchdogs. Use the thermal monitor as the first witness.

- A timer API is smaller but cannot express device clock relationships. Separate syntax for each backend loses portable semantics.

## Scope and documentation

New architecture proposal only. No SPEC, syntax, compiler, host or example changes.

## Verification

- Check relative links, terminology, dimensions, derived rates and event traces. Mark illustrative code as proposed.

## Results and evidence

Recorded the non-normative proposal in docs/architecture/temporal-anchors.md. Review links, the virtual-clock trace and unit conversions before commit. No implementation or language decision is implied.

## Change history

- 2026-12-17T07:47:26+01:00 — Plan created before implementation.
