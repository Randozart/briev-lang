---
schema: "codex-work-plan/v1"
created_at: "2026-12-16T19:42:34+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "f81779d128831a6ac3a25eb1074e0257eb2e7d6e"
supersedes: []
superseded_by: []
related: []
---

# float-bit-roundtrips

## Purpose

Close GitHub #285 with width-specific standard-library bit round trips and the existing exact arithmetic guarantee.

## Approach and alternatives

Wrap the existing Data reinterpretation in std/bits.bv. Interpret incoming Data directly at the destination Float width, derived from the type universe. Keep the existing precise default and exact defn instead of introducing a superseding keyword. The baseline interpreter fails 1.0 at 0x3f800000 while 11 native bit pairs pass including NaN and signed-zero controls. If either native emitter or constant evaluation changes bits, repair the shared cast before publishing the wrappers.

- No alternative selected yet; record any material tradeoff before implementation.

## Scope and documentation

Identify affected files, contracts and documentation before implementation.

## Verification

- Exercise signed zeros, normals, subnormals, infinities and NaN payloads, with separate signed carrier checks and a numeric conversion control. Run interpreter, AST and HIR, and existing exact/approx linked tests. Run quick, complementary conformance, cargo build and changed-directory Praetor. Keep evidence in /tmp/briev-open-work/float-bits.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-16T19:42:34+01:00 — Plan created before implementation.

- 2026-12-16T19:47:13+01:00 — DeepSeek V4.1 Flash proposed using the existing Data lanes and deriving the interpreter cast width from metadata. The baseline runtime probe preserves 11 paired bit patterns, including signed zeros and signaling NaNs. Use Int64 for the carrier because Int follows the target width. The interpreter fails the 0x3f800000 round trip. A typed const separately reproduces the known constant-folder defect in BUGS.md and returns 0x4e7e0000. Scope the library contract to value calls and record the constant gap explicitly; extend the compiler fix to constant evaluation only after tracing the shared fold. Update SPEC section 15.6, the Data cast regression fixture, and BUGS.md.

- 2026-12-16T19:50:31+01:00 — Implementation exports f32_bits/f32_from_bits and f64_bits/f64_from_bits with explicit Int64 carriers. The interpreter consults the existing casting graph and type metadata and creates a binary32 value directly. The prior release fails the new fixture in the interpreter and passes the two native controls. The focused result was six tests passed. Praetor reports the same 30 interpreter-directory findings as baseline, with the normalized diagnostic multisets equal. Final runs use the float-bits evidence directory and include the crate build, quick gate, complementary conformance, and focused float/Data tests.
