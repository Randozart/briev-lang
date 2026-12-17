---
schema: "codex-work-plan/v1"
created_at: "2026-12-17T07:22:04+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "da588240c24c5e3e4933b0130dea14fcc5b65004"
supersedes: []
superseded_by: []
related: []
---

# qualify-float-constant-widths

## Purpose

Restore the full-gate width ratchet after the raw float constant fix 2ff7ee277.

## Approach and alternatives

Use the existing LLVM width helpers to recognize the fixed 64-bit Data word and derive the emitted integer type from the destination floating representation. Preserve the existing supported input domain and bit output. Keep the existing width budget.

- No alternative selected yet; record any material tradeoff before implementation.

## Scope and documentation

Identify affected files, contracts and documentation before implementation.

## Verification

- Run the width-literal ratchet before and after the edit, then run float constant tests in both native emission modes, quick, conformance, build, and the full gate on the integrated native changes.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-17T07:22:04+01:00 — Plan created before implementation.
