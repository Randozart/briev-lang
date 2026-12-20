---
schema: "codex-work-plan/v1"
created_at: "2026-12-20T12:09:01+01:00"
timezone: "Europe/Amsterdam"
status: "active"
baseline_commit: "542462b978a87cc6e44d8beb8693e7688ebfff6f"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-20-114246-stdlib-memory-native-stability.md"]
---

# inferred-string-constants-330

## Purpose

Fix LLVM emission for unannotated top-level string constants, including values supplied by compile-time bindings.

## Approach and alternatives

Have frontend constant handling preserve omitted annotations and resolve string types before consumers receive the constant. Use the existing typed string emission.

- A backend-only repair would leave the frontend and HIR with the wrong type.

## Scope and documentation

Identify affected files, contracts and documentation before implementation.

## Verification

- Baseline #330 emits invalid LLVM. Test literal and compile-time string constants, annotated strings, integer formulas, native execution, wasm32 LLVM, and required repository gates.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-20T12:09:01+01:00 — Plan created before implementation.

- 2026-12-20T12:13:24+01:00 — DeepSeek V4.1 Flash proposed tracking omitted annotations across compile-time resolution. Integrated that proposal with BEAST compatibility and formatter round-trip coverage. The pre-change compiler rejected the regression fixture because Greeting had type Int. Verification logs for this run are at /tmp/briev-330-bztzLE.
