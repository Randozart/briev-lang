---
schema: "codex-work-plan/v1"
created_at: "2026-12-24T22:43:56+00:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "fb3ba7538"
supersedes: []
superseded_by: []
related:
  - "docs/plans/2026-12-24-102621-proof-efficiency-programme.md"
  - "docs/architecture/proof-efficiency-inventory.md"
  - "docs/architecture/narrowing-by-proof.md"
  - "docs/plans/2026-12-24-185307-pe4-region-lifetime-consumption.md"
---

# PE-5 — Range-fact consumers

## Purpose

Consume the producer-side PE-5 HIR range domain (`src/hir/range.rs`,
`src/hir/fact_layer.rs`, per `ValueVersion`) in the emitter, so type/width,
guard, and access decisions use HIR facts instead of relying on LLVM.

## Scope

Four consumers, each with its own forced-failure control and IR evidence:

### C1 — Bounds-check elision
Prove index `v ∈ [0, len)` and eliminate the bounds check. Guard: an index
not proven in range must keep its check. Observable ABI/`::StorageClass`
pins must remain unlowered.

### C2 — Division/remainder strength reduction
`v % k` / `v / k` strength-reduced when divisor is constant and congruent /
power of two / negative-sign facts proven (masks, multiply-shift, no
signed normalization). Preserve signed semantics — emit `srem`/`sdiv` only
when semantics are preserved; otherwise narrow and reduce.

### C3 — Private-width narrowing
Narrow a non-observable slot to the smallest proven integer width
(`i8`/`i16`/`i32`/`i64`). Respect `::StorageClass`, ABI pins, raw-access
observations, state slots and FFI boundaries.

### C4 — Array-size formulas
`const N = foo(...)` and `let a: T[N]` should accept constant/constant-formula
values when all inputs are literals and other constants (perhaps keyed off the
same range facts). Verify against any remote issue first.

## Verification

- IR A/B: IR diff showing checks/branches removed, width reduced, IR
  emitted on the same commit; then timing.
- Forced-failure controls: disable a premise, record the failure; positive
  floor on the work observed.
- No benchmark-specific tuning; general passes.
- Full gate before push.

## Non-goals

No semantics changes; source guards stay; no stdlib match-arm special-casing.
Producer module is not edited except for test gaps in it.

## Evidence to gather per slice

- `@benchmarks/linked_list` / `arena_bump` style fixtures with proven loops;
  IR diff lines proving the elision/reduction.
- Proof-census deltas (`src/backend/llvm` checkpoints) if a census hook exists.
