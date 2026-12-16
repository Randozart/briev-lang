---
schema: "codex-work-plan/v1"
created_at: "2026-12-16T13:13:54+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "061d5a1b4c3ee663cea796960755632333a45a8c"
supersedes: []
superseded_by: []
related: []
---

# formatted-print-argument-order

## Purpose

Implement the approved #293 left-to-right argument capture semantics in native expansion and interpretation.

## Approach and alternatives

Integrate DeepSeek's capture plan using sequential expansion-local bindings and share format validation. Preserve trailing unused-argument rejection and Print# dispatch. The streaming alternative ties effects to placeholder order, including repeated placeholders.

- No alternative selected yet; record any material tradeoff before implementation.

## Scope and documentation

Identify affected files, contracts and documentation before implementation.

## Verification

- Baseline 061d5a1b4. Check nested output, positional repetition and reordering, invalid arguments, early exit, interpreter parity, quick gate, conformance, build and Praetor. Record the observable rule in SPEC and a runnable example.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-16T13:13:54+01:00 — Plan created before implementation.

Related decision: [#292 and #293](2026-12-16-121744-script-entry-and-print-decisions.md).

2026-12-16 implementation note: the baseline repeated the first nested
argument's output and interleaved nested output with the outer format.
An inline `endprogram` in an argument also exposed emission after the
terminator. Expression-block emitters stop at a terminated edge, and
shared let lowering returns before coercion or binding in that case.
Focused logs and gate results are under /tmp/briev-main-deepseek.ERmEqe/.
