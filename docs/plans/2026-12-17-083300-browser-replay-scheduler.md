---
schema: "codex-work-plan/v1"
created_at: "2026-12-17T08:33:00+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "83e7b09530a4ece1bc0d9cf1593b0bfd3132a639"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-17-075319-periodic-anchor-reference.md"]
---

# browser-replay-scheduler

## Purpose

Drive thermal replay with a Briev scheduler and the browser monotonic clock.

## Approach and alternatives

Reuse cancellable window wake-up events. Compute integer-millisecond release counts and the next phase-aligned delay in Briev. Coalesce missed releases, reset on Play and keep manual stepping independent.

- A repeating host interval hides the release policy and drifts when callbacks run late. Reject the design if fake-clock and Chromium tests disagree about timing or duplicated samples.

## Scope and documentation

stdlib timing helpers, existing browser host adapter, thermal monitor, WASM regression and related docs. No new syntax or compiler semantics.

## Verification

- Test early, late, pause, restart, manual step and clock range with generated WASM and a virtual clock. Check Chromium, quick, conformance, build, determinism and Praetor. Logs ~/.cache/briev-replay.

## Results and evidence

The first WASM fixture passed. The browser supplies a wrapping millisecond counter and cancellable wake events. Briev owns the carried phase, release count, pause, restart and coalescing. A single named replay uses this window event. Consecutive clock observations must be under one wrap apart. Final logs are under ~/.cache/briev-replay.

## Change history

- 2026-12-17T08:33:00+01:00 — Plan created before implementation.
