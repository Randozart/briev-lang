---
schema: "codex-work-plan/v1"
created_at: "2026-11-30T12:21:36+01:00"
timezone: "Europe/Amsterdam"
status: "active"
baseline_commit: "8831aca0355336c86b6ef8795aa4cdfad329edd5"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-11-30-112751-callable-prepared-abv.md"]
---

# native-scripting-prepared-reactor

## Purpose

Run prepared accelerator imports from a flat native script and restore the synthesized call to a zero-argument Briev main.

## Approach and alternatives

Reuse ordinary statement parsing and one-shot script synthesis. Separate the authored callable from the native process entry symbol while preserving normal Briev callable semantics. Keep the accelerator graph and lifecycle unchanged.

Keep parsing and synthesis in their existing stages. The explicit-node example remains the baseline for executable results. Leaving both the flat statements and the synthesized body in the AST would expose the same operations to two initialization paths.

## Scope and documentation

Cover the parser, script plugin, LLVM callable symbol and exit-effect handling, CLI regressions, and the prepared host example. Update control flow and static law wording in the spec and the native scripting explanation in the language reference.

## Verification

- Baseline 8831aca03 rejects bare foreach and when and produces invalid IR for the prepared host in defn main. Verify native script ordering and early exit, check/build/run of a stateful main, both 3060 backends and repository gates. Update the spec, language reference, host guide and BUGS ledger. Keywords already highlighted.

## Results and evidence

Local logs and final gate manifests are under `target/native-scripting/`.

## Change history

- 2026-11-30T12:21:36+01:00 — Plan created before implementation.

- 2026-11-30T12:28:18+01:00 — The flat host compiled after moving executable statements and later local bindings out of global initialization. Keep the first declarations as program state, and set the one-shot guard before statements that may exit. Compiling the authored main with its own symbol exposed a further LTO failure: the linked executable lost the process entry body because a defn containing endprogram was emitted willreturn. Classify EndProgram through the existing transitive exit-effect predicate, and verify both forms on hardware. Evidence remains under target/native-scripting. Run quick, the complementary source sweep, native build, the targeted CLI and ABV regressions, grammar validation, Praetor, IR determinism and the toolchain matrix.
