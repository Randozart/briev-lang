---
schema: "codex-work-plan/v1"
created_at: "2026-12-26T20:35:06+01:00"
timezone: "Europe/Amsterdam"
status: "active"
baseline_commit: "52a8761cf9ffacc3901df3ec9f841419bf9df4b8"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-26-195257-native-stability-hir-programme.md"]
---

# kintsugi-guard-and-contract

## Purpose

Use the refreshed local Kintsugi for guarded binding and contract work.

## Approach and alternatives

Verify the exact served model, bound helper calls by slot count, and test the two proposals independently.

- Retain the local model allowlist and coordinate two concurrent helper invocations with per-slot locks. Reject unexpected models. Compare proposed compiler changes against existing failing and passing controls.

## Scope and documentation

Update the installed vitriol-delegate helper and instructions. Prepare the guarded binding and contract work from the linked programme. Only integrate compiler changes that preserve lexical identity and contract provenance.

## Verification

- Two simultaneous bounded local completions, strict model validation, reproductions and repository checks for any integrated fix.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-26T20:35:06+01:00 — Plan created before implementation.
## Observations
The local endpoint identified Kintsugi-Inkling-2-Mini-12G and reported two slots. Both long requests reached the model and exhausted their output limits. A third concurrent invocation was correctly refused by the helper. The installed skill passed its metadata validator.

The debug compiler rejects both asymmetric contract forms and accepts a balanced precondition beginning with an array literal. The formatter dropped a valid single precondition. A round-trip regression compares the original and reparsed predicates and fails on the original formatter.

The formatter repair preserves the existing single-precondition form. The full contract migration needs per-side provenance through AST, HIR and serialization. A single explicit flag currently serves both formatting and proof admission, so changing it to accept the shorthand would alter those consumers.

- 2026-12-26T20:40:13+01:00 — Both short Kintsugi replies completed locally. The guard proposal identified distinct declarations and value generations. The parser suggestions did not preserve the demonstrated balanced array precondition. No worker patch was applied. All six formatter round-trip tests passed, including the red-then-green preservation regression. Praetor reports 15 inherited AST diagnostics and no test directory diagnostics.
