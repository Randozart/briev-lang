---
schema: "codex-work-plan/v1"
created_at: "2026-12-26T16:49:12+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "31efbc0b0aeb61f394cb17589a041e91ae8d3082"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-26-155304-native-readiness-and-proof-roadmap.md"]
---

# auxv-range-failure-triage

## Purpose

Record a valid discriminator for the native auxv failure seen by the full gate.

## Approach and alternatives

Compare the initialized two-slot control with the real stdlib auxv fixture. Preserve the existing failure until the proof or lowering that causes it is identified.

- Attribute both outputs to Load# range facts based on a one-slot reproducer. Reject that inference because the second read lies outside its allocation.

## Scope and documentation

Read-only execution and documentation evidence for the existing measurement_primitives failure.

## Verification

- Check reproduction results, affected file links and diff.

## Results and evidence

The workspace debug compiler built both cases. The report's minimal
control allocated only eight bytes and loaded eight bytes at offset eight.
After allocating 16 bytes and writing −1 to both slots, native execution
printed `neg` and `-1`. The unmodified auxv fixture still exited with
SIGILL (132). The valid contrast is now recorded in the [bug ledger](../../BUGS.md).
[Full-gate fixture](../../tests/fixtures/load/auxv_gate.bv)

Trace the failing fixture through the guard proof, emitted comparison
and branch, and linked call chain. Hold the allocated bytes and the
ABI constant while changing one suspected proof consumer at a time.
An unchanged result when the suspected consumer is disabled would
refute that attribution. A successful fix must pass the original
fixture, the initialized control, and cases where the upper-bit value
must remain negative. Retain the full-gate obligation.

## Change history

- 2026-12-26T16:49:12+01:00 — Plan created before implementation.
