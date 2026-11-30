---
schema: "codex-work-plan/v1"
created_at: "2026-11-30T16:17:48+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "a280e47a1041d48fbd4371b78925490ca9f59dfe"
supersedes: []
superseded_by: []
related: []
---

# integrate-llvm-abi-fixes

## Purpose

Integrate PR 182 then PR 181 and verify both invalid-IR regressions on the combined tree.

## Approach and alternatives

Preserve upstream PR commit ancestry. Resolve the BUGS.md conflicts by keeping both PR entries and existing main entries. Gate the combined result before publication.

- No alternative selected yet; record any material tradeoff before implementation.

## Scope and documentation

Identify affected files, contracts and documentation before implementation.

## Verification

- Build and run both reproducers, run cross-target IR, quick, conformance and full workspace checks, then verify the published commit and PR merge states.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-11-30T16:17:48+01:00 — Plan created before implementation.

## Integration scope

The two pull requests fix malformed struct argument IR and boxed enum
payload decoding. The native ABI and cross-target emitted IR are the
public contracts under test. Preserve the exact PR merge ancestry and
both BUGS entries. The only expected conflict is at the top of BUGS.md.
Both reproducers failed on the baseline. Combined evidence will live
under the main checkout's ignored `target/llvm-182-181/`.
