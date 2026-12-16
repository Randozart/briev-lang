---
schema: "codex-work-plan/v1"
created_at: "2026-12-16T18:36:28+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "15c222adf39023d6ae7317ce35d485790182207d"
supersedes: []
superseded_by: []
related: []
---

# preserve-native-float-subnormals

## Purpose

Preserve the default native floating-point environment for #285.

## Approach and alternatives

Remove the executable link-driver fast-math flag so Clang does not install a global flush-to-zero initializer. Preserve optimization, LTO, the C compilation profile and existing instruction flags. Considered -mno-daz-ftz, which is target and Clang-version dependent. The hypothesis fails if the ordinary optimized link still flushes the test operand or loses the separate exact and approximate instruction contracts.

- No alternative selected yet; record any material tradeoff before implementation.

## Scope and documentation

Identify affected files, contracts and documentation before implementation.

## Verification

- Run the CLI optimized x86_64 regression against baseline and candidate for both emission modes. Check Clang driver output and separate exact and approx machine code. Run quick, complementary conformance, cargo build, and changed-directory Praetor comparisons. Look for new link warnings and preserve existing comments.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-16T18:36:28+01:00 — Plan created before implementation.

## Implementation and evidence

The earlier [startup experiment](2026-12-16-180332-native-float-startup-environment.md)
used DeepSeek's driver proposal and demonstrated that avoiding the startup
object preserves subnormals. Use the existing instruction flags and omit
the global driver opt-in on executable links. The new CLI control starts
from a runtime binary32 value with bit pattern 2 and multiplies by 1.5.
The baseline printed 0 in both native modes. The expected bit pattern is 3.

Update the linker rationale, SPEC, architecture reference and bug log.
Final logs are under `/tmp/briev-open-work/next/`.
