---
schema: "codex-work-plan/v1"
created_at: "2026-12-16T21:24:45+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "aef52521bea2131433bbb37a503d208937064d82"
supersedes: []
superseded_by: []
related: []
---

# constant-float-reinterpretation

## Purpose

Fix the typed const reinterpretation bug reproduced on aef52521b. The expected binary32 word 0x3f800000 becomes 0x4e7e0000.

## Approach and alternatives

Retain the typed representation cast before dimension folding erases it. Render exact bit patterns and use the same rendered value for global deduplication and initialization. Preserve existing numeric conversions. A general typed constant evaluator would cover more expressions but must carry target width and source-defined types consistently. Falsify the scoped fix with an alias to Data, signed zero, or signaling NaN payload if any accepted form still changes bits.

- No alternative selected yet; record any material tradeoff before implementation.

## Scope and documentation

Identify affected files, contracts and documentation before implementation.

## Verification

- Reproduce the failed executable on baseline, qualify HIR and AST, verify LLVM and test widths, signed zero, subnormal and payload preservation, numeric conversion, and dedup. Run quick, conformance, build, changed-directory Praetor; retain logs in /tmp/briev-next-batch.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-16T21:24:45+01:00 — Plan created before implementation.

- 2026-12-16T21:28:26+01:00 — DeepSeek confirmed that the shape folder loses cast identity and suggested raw-word deduplication. Reused the casting graph and LLVM widths, and retained integer encodings in both global creation passes. Both emitters produced the expected six values after the change. The prior release fails five outputs while the numeric conversion control passes. This lane covers binary32/binary64 Data integer words and same-width const aliases; general typed constant evaluation is outside this fix.
