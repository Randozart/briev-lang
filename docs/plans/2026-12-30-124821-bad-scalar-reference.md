---
schema: "codex-work-plan/v1"
created_at: "2026-12-30T12:48:21+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "2ae1f7bd2da09b5a040dddadc7f6b104a899f040"
supersedes: []
superseded_by: []
related: []
---

# bad-scalar-reference

## Purpose

Begin CORE-01 with an independent straight-line scalar execution model and differential tests of emitted code.

## Approach and alternatives

Reuse parsed BadInstr source operands and derive typed reads and writes independently of ISA recipes. Keep model test-side until grammar support is complete. Compare returned values and refusal cases instead of relying on assembly snapshots alone.


## Scope and documentation

Add tests/bad_scalar_reference.rs and record the coverage in [the roadmap](../ROADMAP.md) and [dialect reference](../architecture/bad-dialect.md). Related [CORE-01](2026-12-30-100347-bad-v2-implementation.md) and [scalar contracts](2026-12-30-124534-bad-script-register-width.md). No public API or compiler syntax change.

## Verification

- Run model tests, cross-CPU differential runs including high bits and aliasing, existing bad fixtures, quick, complementary conformance, IR determinism, build, scoped Praetor and local link checks.

## Results and evidence

Save local logs in bad2.l5TbQ2/stage2. Verify against all three available Linux toolchains, with unavailable targets explicit. The model must reject unknown effects instead of skipping them.

## Change history

- 2026-12-30T12:48:21+01:00 — Plan created before implementation.

- 2026-12-30T12:49:57+01:00 — Existing parser and BadInstr feed a test-only register effect model. Five tests passed including 29 full-width binary comparisons and a strict x86-64 overlap refusal. The initial comparison exposed a documented two-address restriction. Retained the original operand case and added the legal spare-register sequence on every target. Future work includes faults, widths and completion.
