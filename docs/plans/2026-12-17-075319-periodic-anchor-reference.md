---
schema: "codex-work-plan/v1"
created_at: "2026-12-17T07:53:19+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "8e856fba999dddefeee50cf48b1a38aef832fb9f"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-17-074726-temporal-anchors.md"]
---

# periodic-anchor-reference

## Purpose

Specify periodic anchors and implement deterministic release counting.

## Approach and alternatives

Add staged SPEC section and a pure Briev reference counter with a virtual-clock fixture. Keep the existing guard, goal and host dispatch behavior.

- A host timer prototype would test callback behavior before establishing the release arithmetic. Compare exact 60 Hz and the documented monitor trace to falsify the reference.

## Scope and documentation

SPEC section 13.3, stdlib timing and tier-1 fixture. No grammar or backend edits in this slice.

## Verification

- Build and run native fixture, compare golden, check conformance, quick gate, build, and Praetor per repository rules.

## Results and evidence

The native fixture checks first release, one day at 60 FPS, the resumed monitor phase, malformed periods and signed overflow. Full release scheduling and source syntax are staged. Evidence is stored in ~/.cache/briev-periodic.

## Change history

- 2026-12-17T07:53:19+01:00 — Plan created before implementation.
