---
schema: "codex-work-plan/v1"
created_at: "2026-12-29T11:50:05+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "1884fd927ccf5f9c28e73ca3193a155f83e10a5a"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-29-113438-control-liveness.md"]
---

# conformance-roots

## Purpose

Conformance failed its floor with zero sources under a parent named compiler.

## Approach and alternatives

Apply the existing exclusion policy to repository-relative paths and retain original discovery paths.

- Moving this checkout would hide the failure for other developers.

## Scope and documentation

Source inventory, BUGS and regression coverage. No language changes.

## Verification

- Exercise compiler, glue and bad ancestors and in-tree exclusions. Run quick and the complementary sweep here.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-29T11:50:05+01:00 — Plan created before implementation.
