---
schema: "codex-work-plan/v1"
created_at: "2026-12-15T22:32:28+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "b495338d39019f43fbeb279078ad5d22f026a7b6"
supersedes: []
superseded_by: []
related: []
---

# worker-array-conflict-diagnostic

## Purpose

Deliver the diagnostic option in #262 while keeping the worker effect gate conservative.

## Approach and alternatives

Collect fixed-array identities with existing global resource discovery, then give shared-array collisions their existing storage separation and gather workaround. Accepting same-array writes needs location-sensitive proofs for guards, raw aliases, transitive calls and derived layout.

## Scope and documentation

Frontend resource and worker summaries, SPEC §12.1a and BUGS.

## Verification

- The split 0..8 and 8..16 example currently reports a whole-state conflict. Pin the array name and workaround. Keep the existing scalar, shared array, and disjoint-state controls.

## Results and evidence

The existing resource proof stays at binding granularity. The new test splits an array into two index ranges and requires the private-array and gather guidance.

Final verification logs are in `/tmp/briev-entry-259.pagY1Z/`. The quick and
complementary conformance gates use the frozen final checkout.

## Change history

- 2026-12-15T22:32:28+01:00 — Plan created before implementation.
