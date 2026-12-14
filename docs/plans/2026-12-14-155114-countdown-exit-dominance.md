---
schema: "codex-work-plan/v1"
created_at: "2026-12-14T15:51:14+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "e478e5e77b4d8ad450ccb53b85c40d80d7a9a864"
supersedes: []
superseded_by: []
related: []
---

# countdown-exit-dominance

## Purpose

Repair invalid LLVM on nbody_newton_soa where exit prints body-only %t2134 despite storing header %cdf238.

## Approach and alternatives

End the lifetime of iteration-only pending values at exit, keeping header phis and guard updates intact.

- Reloading all state adds traffic and bypasses valid header facts. Refute the diagnosis if clearing iteration facts does not fix verification.

## Scope and documentation

Counter exit in loop_engine, behavioral regression, BUGS and local rationale comment. No syntax or layout change.

## Verification

- Reproduce via opt, test small and original loops, preserve guard results, compare unaffected binaries, run build, Praetor, quick and conformance.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-14T15:51:14+01:00 — Plan created before implementation.
- 2026-12-14 15:55 CET — Zero trips printed 0 despite a false entry guard. Guard only the hoisted effects using the carried counter and its initial value. Verify negative, zero and positive bounds.
- 2026-12-14 16:28 CET — Combined with #245/#247. Build, conformance, 4,226 library tests and 179 quick integrations passed. ABV passed serially after two failures under contention. Praetor still reports complexity debt. Three matched-stdlib binaries unchanged (ws_frame, fsm_dispatch, ring_buffer_runtime). Full validation remains separate.
