---
schema: "codex-work-plan/v1"
created_at: "2026-12-30T09:19:50+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "d63c9d8b58af725c04996b2a58d920e673f6272b"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-29-133617-graphics-hardening.md"]
---

# typed-graphics-host

## Purpose

Record G7 for typed graphics imports and checked submission following the Hall trials. Briev d63c9d8b5 currently exposes integer handles and string paths.

## Approach and alternatives

Keep one architecture proposal with the authoring example, evidence, proof boundaries, failure protocol and implementation gates. Link it from graphics architecture and V2. Preserve D32 and existing immediate APIs.

- Silently batching legacy calls can draw with stale uniforms. A new explicit result boundary permits staging and retry. Leave the normative SPEC change to G7.0 review.

## Scope and documentation

Documentation only. No compiler, syntax, library, game, release or scheduling change.

## Verification

- Check source and research results, links, G7.0–7.7 coverage, roadmap IDs and staged diff. Run verified-development on this documentation delta. Reject a speed claim if pacing fails to improve or correctness changes.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-30T09:19:50+01:00 — Plan created before implementation.
