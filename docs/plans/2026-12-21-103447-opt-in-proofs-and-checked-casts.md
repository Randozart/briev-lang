---
schema: "codex-work-plan/v1"
created_at: "2026-12-21T10:34:47+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "dea042ed64a6a5a8910fac335ae91db0832e8bf6"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-21-085316-compiler-correctness-by-stage.md"]
---

# opt-in-proofs-and-checked-casts

## Purpose

Make Kani explicit and advance the next compiler correctness batch from dea042ed6. One storage proof passed, two alias obligations remain unverified.

## Approach and alternatives

Keep regression checks automatic. Dispatch six independent DeepSeek reviews and integrate only changes supported by negative controls and parity tests.

- Removing proofs loses useful targeted checks. Broad eager conversion of the standard library risks ABI changes.

## Scope and documentation

Change AGENTS.md, verification script, ownership CI and Kani docs. Review HIR audit, cast checks, literal semantics, portable library constants, typed values and replay fixtures. Preserve rationale and update architecture guidance for changed contracts.

## Verification

- Check shell and workflow syntax, simulate opt-in, default and failure. Run changed tests, build, Praetor, quick and complementary conformance. Full before shared analysis push. Keep evidence in /tmp/briev-stage.SWp7PTy4.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-21T10:34:47+01:00 — Plan created before implementation.

## 2026-12-21 · Integration decisions

Six parallel DeepSeek V4.1 Flash assignments covered the raw cast audit,
verification gaps, literal handling, library portability, field widths and
native/wasm replay. The first verification response exceeded the output
limit. A narrower retry provided the two negative controls. Both failed
before the verifier change. Raw lowering found 761 casts, 115 with known
sources and 646 unresolved, across 275 inputs. This is before annotation.

Use a weighted field result for #314 instead of depending on register names.
The second parameter and second field must survive both emitters and both
targets. Keep the existing IR check. Carrying machine representation on
the value itself remains M3 work. Keep recursive decimal range checks for
non-cast expressions and preserve the current accepted width domain.

For M1, float_fmt.bv uses native Int for the 10^18 accumulator bound in
trunc and sscale, the 10^10 bound in frac_all_digits, and the 53-bit
significand in double_mantissa_val. Changing literals alone leaves narrow
parameters and results on wasm32. Migrate intermediate values and their
contracts together, check sign extraction from double_bits separately,
then compare both targets for signed zero, subnormals, decimal carries
and the largest finite values before enabling a general literal check.

Kani remains available explicitly. A shell simulation exercised the default,
opt-in, failing proof and invalid flag. The workflow retains push regressions.
The original sandboxed full run could not write the package cache or use
loopback sockets. Retest with host access. Logs are external as listed above.
