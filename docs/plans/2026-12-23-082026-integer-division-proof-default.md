---
schema: "codex-work-plan/v1"
created_at: "2026-12-23T08:20:26+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "20f9f48047aac2e5868ca0ad22e38a9144636d1c"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-21-085316-compiler-correctness-by-stage.md"]
---

# Integer division default — proof obligation

## Purpose

Change the normative default for integer `/` and `%`: the divisor must be
proven nonzero on every path where the operation executes. An unproven dynamic
divisor is a compile-time error, not a runtime trap. `trap` remains an explicit
opt-in for intentional abort. Float division keeps IEEE-754 semantics.

## Approach and alternatives

State the proof obligation, the accepted fact sources, the proven lowering
(no runtime guard), and the unproven diagnostic. The author can discharge the
obligation with a guard, contract, bound or other checked fact.

- **Runtime trap (current):** internally defined, but a compiled program can
  still break at runtime and the guard costs a branch in every dynamic division.
- **Silent total fallback:** removes a crash but invents a mathematically
  invalid quotient; rejects Briev's proof-first default.
- **Result-returning `/`:** makes every arithmetic expression fallible and
  changes the operator's type; an explicit checked helper remains available for
  callers who want total results.

## Scope and documentation

Normative documentation only. Update [SPEC](../../spec/SPEC.md) §2.4 and remove
the contradictory line in the proof-support table that treats division by zero
as a folding-only question. No compiler, runtime, syntax or test changes land in
this slice; implementation and migration remain a follow-up against the updated
contract.

## Verification

Prose-only change: inspect the SPEC diff, check affected local links/anchors,
and confirm no other normative sentence still promises a default runtime trap or
a silent fallback for integer division by zero.

## Results and evidence

- 2026-12-23T08:20:26+01:00 — Plan created before editing the SPEC. The default
  changes from runtime trap to proof-or-reject; explicit `trap` remains opt-in.
- 2026-12-23 — Updated SPEC §2.4 and the proof-support table. The SPEC now
  states the proof obligation, accepted discharge facts, compile-time error,
  explicit fallback and the IEEE float contrast. No other normative occurrence
  of the old default remains; compiler implementation and migration remain the
  follow-up.
