---
schema: "codex-work-plan/v1"
created_at: "2026-12-16T16:53:21+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "227bd632e98227650ab187296635f6c879ecc992"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-16-163907-concurrency-gpu-first-integration.md"]
---

# native-element-atomic-qualification

## Purpose

Qualify the native AtomicAddAt# boundary for #276 without changing pointer atomics.

## Approach and alternatives

Reuse checked array element address derivation and the pointer atomic ordering mapper. Carry the array binding, element width and bounds proof through checked lowering. Reject unsupported shapes before LLVM emission; implement one RMW as the first slice.

- No alternative selected yet; record any material tradeoff before implementation.

## Scope and documentation

Identify affected files, contracts and documentation before implementation.

## Verification

- The positive runtime test must return the old element, update only the selected element, and pass LLVM verification with relaxed and default orderings in both modes. Reject invalid operand shapes and trap negative and upper-bound runtime indices before an access. Check that the pointer atomic and worker tests still pass.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-16T16:53:21+01:00 — Plan created before implementation.

## 2026-12-16T17:08:44+01:00 — Checked address preconditions

DeepSeek reviewed the interpreter and current native emitter. When both
operands can have effects, the index is evaluated once, then the update
value is evaluated, then the binding and bounds are checked. Checking an
address before the update expression can change the first observable
failure. Include a negative index with a failing update expression.
Require verified element alignment in addition to width before native
atomic emission. Reuse the chosen native layout rather than assuming
every vector state field is an aligned flat i64 array.

The AST and HIR address-of arms handle identifiers as lvalues. Their
fallback for an indexed operand emits the value. The native control
`&cells[1]` compared with the base address advanced by one Int slot
printed false. Do not express checked element atomics by rewriting the
operation to `AtomicAdd#(&cells[i], value)` through this fallback.
