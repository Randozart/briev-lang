---
schema: "codex-work-plan/v1"
created_at: "2026-12-16T14:50:56+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "89c16d3b09da2fadbed95f4baf84a135e69561d1"
supersedes: []
superseded_by: []
related: []
---

# fixture-timeout-directive

## Purpose

Implement #283 native fixture timeouts while preserving the existing ENV work.

## Approach and alternatives

Use a single deadline for the build and execution of native fixtures. Capture both streams in temporary files and terminate the child process group on Unix. This avoids blocking on inherited pipe handles. Fixtures without the directive keep their existing behavior.

- No alternative selected yet; record any material tradeoff before implementation.

## Scope and documentation

Identify affected files, contracts and documentation before implementation.

## Verification

- Test malformed and duplicate directives, wall time, process status and retained partial output. Update the CLI testing documentation, run fixture tests and required gates. Baseline 89c16d3b0 with the in-progress ENV changes.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-16T14:50:56+01:00 — Plan created before implementation.
