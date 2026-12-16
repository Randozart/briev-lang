---
schema: "codex-work-plan/v1"
created_at: "2026-12-16T17:41:19+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "e594cafff89e7f1450c3d2949159013337619d1b"
supersedes: []
superseded_by: []
related: []
---

# reject-unsupported-ptx-local-expressions

## Purpose

Propagate errors for unsupported local expressions before building a PTX device image.

## Approach and alternatives

Use Result through emit_local and its existing callers; remove nonexistent fmod.f32 emission. Preserve supported integer and float emission. A typed and inferred remainder fixture must be rejected; the equivalent supported address arithmetic must produce a valid kernel.

- No alternative selected yet; record any material tradeoff before implementation.

## Scope and documentation

Identify affected files, contracts and documentation before implementation.

## Verification

- Record baseline acceptance and assembler output; run CLI negative controls, positive PTX assembly, PTX and runner tests, Praetor delta, quick, complementary conformance, and cargo build. No change to device address math on supported inputs. Run hardware controls if a usable device is present.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-16T17:41:19+01:00 — Plan created before implementation.

## Implementation boundary

DeepSeek 4.1 Flash proposed propagation through the only local initializer
caller and rejection of the nonexistent float remainder opcode. The
baseline accepted a typed array index derived from a remainder with
an undefined PTX register. The inferred form emitted `fmod.f32`, which
the assembler rejected. A control computes the same residue using
quotient, multiplication and subtraction. Retain the current lowering
and target selection for operators with supported emission.

No new language or ABI contract is defined. The bug register records the
diagnostic boundary. Evidence goes in `/tmp/briev-open-work/ptx-local/`.
