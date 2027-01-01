---
schema: "codex-work-plan/v1"
created_at: "2026-12-30T16:52:33+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "b1d102c9e3f2da09297270c6745b6d5ec4ad6cdc"
supersedes: []
superseded_by: []
related: ["2026-12-30-161531-playground-and-bad-placement.md"]
---

# bad-placement-lifetimes

## Purpose

Continue CORE-04 with timed physical ownership, additional CPU registers and lexical pin restoration.

## Approach and alternatives

Pass closed instruction ranges only for the scalar entry, retain global exclusion for ABI and scratch hazards. Use shared registry names for additional CPU locations. Restore the current value on scope exit and reject unsupported control transfers. Whole-entry reservation remains the baseline.

Use a script-only side table to leave strict assembly and ordinary BLD allocation unchanged. Keep spill scratches clear of all pinned locations. New integer rows R16–R25 map to x19–x28 and s2–s11.

## Scope and documentation

Script placement and scope parser, BLD scan, register registry, generated ledger, SPEC, Learn and syntax grammar. Scalar entry has one fallthrough edge per scope. Arbitrary branches and joins await a script CFG.

## Verification

- Reject any overlap, altered native result or missed restoration. Run BAD reference and allocator tests, CPU/QEMU examples, kernel and site, quick and conformance, clippy, Praetor delta, full IR determinism and toolchain matrix, staged links and secrets.

## Results and evidence

Private evidence in BAD stage7. Check physical allocation across endpoints, cross-CPU results and pressure. DeepSeek Flash reviewed boundary tests and candidate register ranges.

## Change history

- 2026-12-30T16:52:33+01:00 — Plan created before implementation.

- 2026-12-30T16:58:47+01:00 — Scoped pins restore the current value on fallthrough. Closed ranges permit reuse and protect transfers. Preserve whole-entry scratch exclusions. Pad odd x86 entry saves before CALL even without spills. All 20 scalar tests passed during implementation. Final evidence in stage7 via run, kernel, gates.sh, end, grammar, hygiene and comparative Praetor. Branch joins require a later CFG.
