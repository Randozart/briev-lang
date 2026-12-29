---
schema: "codex-work-plan/v1"
created_at: "2026-12-30T00:02:32+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "70620b41162803a35d3645baf267c202b3110199"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-29-223304-hir-affine-region-joins.md"]
---

# lifetime-proof-dependencies

## Purpose

Constrain allocation-record elision at joins and casts, verify summary invalidation, and repair incremental dependency tracking.

## Approach and alternatives

Use final HIR identity, explicit dependency edges and differential full solves. Keep disk proof hits disabled.

Keep the bounded synchronous fallback for unstable summaries. Reverse reader edges permit precise replacement when evidence changes. Treat unresolved index conversions conservatively instead of guessing target widths. Persist explicit import sets, treating absent sets as unknown rather than deriving edges from hash inequality.

## Scope and documentation

Change src/hir/allocation_lifetime.rs and src/cache.rs with behavioral tests. Preserve rationale and document invalidation contracts in hir-authority, incremental-compilation, ROADMAP and BUGS. No syntax change or speed claim. A differential mismatch or false release rejects the design.

## Verification

- Red controls, lifetime and cache tests, emitted IR, build, quick, complementary conformance, full, Praetor delta, offline links and runtime comparison to 70620b411. Evidence in ~/.cache/briev-owners-70620.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-30T00:02:32+01:00 — Plan created before implementation.

### Integration · 2026-12-30T00:09:08+01:00

DeepSeek reviewed reverse scheduling and ownership. Retained the 64-wave
limit and replaced reader edges on each transfer. The suggested exit
defect did not reproduce because eval_optional already records terminals.
A full sweep must converge in the ordinary differential fixtures.

Before repair, red2 showed four failing controls. Dynamic publication
and a converted index each admitted two release sites instead of one.
The old native publication probe emitted two plain allocations. The
backend separately refused the out-of-range literal, so that control
only demonstrates a HIR error. The first focused run also found a
truncated address incorrectly licensed a release. The cache omitted an
equal-interface reader and serialized distinct interface groups alike.
Focused rerun passed 36 tests before extraction of the wave and hash
helpers and addition of the first-publication test.

Final checks in the evidence directory use cargo build, gate.sh quick,
nextest library conformance_sweep with --no-tests fail, gate.sh full,
the allocation_lifetime integration suite, Praetor for src/hir, src and
tests, offline lychee and release build_and_bench.sh --runtime. Compare
42 modules to the prior run. Performance and persistent proof replay
are outside this correctness claim.
