---
schema: "codex-work-plan/v1"
created_at: "2026-12-16T13:32:08+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "061d5a1b4c3ee663cea796960755632333a45a8c"
supersedes: []
superseded_by: []
related: []
---

# rbv-lifecycle-replay-after-boot

## Purpose

Fix #294 by replaying missed Rendered Briev lifecycle events after state initialization and listener registration.

## Approach and alternatives

Use DeepSeek's lifecycle handoff as a starting point. Keep view effects registered before the initial state flush. Queue only missed load and DOMContentLoaded callbacks, then replay them once on the published state. Preserve repeatable custom window events. Check hot-reload listener ownership separately before changing it.

- No alternative selected yet; record any material tradeoff before implementation.

## Scope and documentation

Identify affected files, contracts and documentation before implementation.

## Verification

- Baseline 061d5a1b4. Drive generated JS with a WASM/browser test double and verify early startup, late startup, seeded fields, exactly-once lifecycle dispatch and request completion guarded by the handle. Run the existing RBV suites and document the lifecycle ordering in the SPEC.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-16T13:32:08+01:00 — Plan created before implementation.

- 2026-12-16T14:50:53+01:00 — At 89c16d3b0, scope the change to generated JS initialization and lifecycle registration, the SPEC and a generated-shim Node regression. Pass a local queue into layout setup, drain it after __web_boot, and retain repeatable custom events. The hot-reload layout refresh should not register a second lifecycle listener. Verify both ready and pending events, boot writes and the completion listener in the same run. Evidence lives in /tmp/briev-followups-89c16d3b0.
