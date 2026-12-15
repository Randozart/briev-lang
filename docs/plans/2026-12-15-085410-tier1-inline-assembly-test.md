---
schema: "codex-work-plan/v1"
created_at: "2026-12-15T08:54:10+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "aa125fd4a09b106c1d9ea92850a084b600952178"
supersedes: []
superseded_by: []
related: []
---

# tier1-inline-assembly-test

## Purpose

Turn the empty test_asm suite into a real compiler test for #242

## Approach and alternatives

Replace the unused generated Rust example in the test target with an inline-assembly compile assertion, and verify linked output on Linux x86-64. Keep the suite in Tier 1. Removing it would leave the intended coverage absent.

- Retain the suite rather than removing its coverage or allowing empty tests to pass.

## Scope and documentation

Update the empty tests/test_asm.rs target. Assert x86-64 LLVM emission on every host and link and execute on Linux x86-64. No compiler or language contract changes.

## Verification

- The complete Tier 1 run at aa125fd4a reported 154 suites, one red, zero timed out; test_asm ran zero cases. A source probe returned 42 for a runtime input of 41. Run the new suite, the repo gates, and Tier 1 again.

## Results and evidence

The old nextest target ran zero cases and exited with an error. The scratch source probe emitted the native assembly call and printed 42 for runtime input 41.

## Change history

- 2026-12-15T08:54:10+01:00 — Plan created before implementation.
