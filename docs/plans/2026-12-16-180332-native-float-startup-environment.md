---
schema: "codex-work-plan/v1"
created_at: "2026-12-16T18:03:32+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "8c1ad6681e4b7915df053cc1f0bea51d04ec1579"
supersedes: []
superseded_by: []
related: []
---

# native-float-startup-environment

## Purpose

Preserve subnormal operands for exact and default native floating-point operations in #285.

## Approach and alternatives

Prevent fast-math startup code from setting a process-wide denormal mode. First compare the exact same IR and link inputs using -mno-daz-ftz, then choose a driver spelling available for all supported Clang targets. Keep the per-instruction contract/reassoc flags and the existing arithmetic semantics.

- No alternative selected yet; record any material tradeoff before implementation.

## Scope and documentation

Identify affected files, contracts and documentation before implementation.

## Verification

- Use a runtime f32 input with bit pattern 1, plus exact and approx contraction controls. Inspect Clang driver arguments and linked code, check target portability, and run quick and complementary conformance. Treat any performance claim as requiring the repository baseline protocol.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-16T18:03:32+01:00 — Plan created before implementation.

## Driver experiment

DeepSeek 4.1 Flash proposed disabling the `crtfastmath.o` startup
configuration while preserving instruction-local licenses. Clang 23's
`-###` includes that object for x86-64 and AArch64 Linux with
`-ffast-math`. Adding `-mno-daz-ftz` removes it. RISC-V Linux includes
no such object in either command. Check availability against the oldest
supported toolchain before using a new driver option.

Relinking identical emitted LLVM IR with `-mno-daz-ftz`, keeping the
other flags, changed the runtime bit-pattern output from 0/0 to 1/1 for
the smallest f32 subnormal multiplied by 1. The mixed-callable fixture
did not distinguish FMA in its selected link. Use the existing separate
exact and approx variants for the instruction-level control. No
compiler code changes are included here. Evidence is under
`/tmp/briev-open-work/285-fp/`.
