---
schema: "codex-work-plan/v1"
created_at: "2026-12-16T10:29:22+01:00"
timezone: "Europe/Amsterdam"
status: "implemented"
baseline_commit: "1b2dea6d5d39dc232ec3ea89410b81c61bdff9b8"
supersedes: []
superseded_by: []
related: []
---

# electronics-hold-contract

## Purpose

Express a named board constraint without an empty transaction body.

## Approach and alternatives

Verify existing bodyless txn syntax, line-break the wiring and document the proof boundary. Track hold as a proposal.

- Plain hold facts bypass transaction postcondition checks.

## Scope and documentation

SPEC electronics and generated site

## Verification

- Compare board netlists and failing current bound with and without braces, rerun site checks.

## Results and evidence

Both forms emitted the same three-component schematic and rejected the same 1 mA limit at 4.4 mA. The SPEC edit was included concurrently in 9e2bc6249. GitHub issue 290 tracks the language proposal and missing prelude components.

## Change history

- 2026-12-16T10:29:22+01:00 — Plan created before implementation.
2026-12-16T10:32:26+01:00 — #290. Include the gallery LED example and SPEC. Explicit imports and a modeled 5 V port avoid a header-only BOM. Check three components, identical schematics and rejection at 1 mA. Evidence in ~/.cache/briev-idioms.
