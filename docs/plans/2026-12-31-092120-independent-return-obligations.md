---
schema: "codex-work-plan/v1"
created_at: "2026-12-31T09:21:20+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "727fed4ba0d3c61ab5c64bc2b171d2e129168007"
supersedes: []
superseded_by: []
related: []
---

# independent-return-obligations

## Purpose

Fix #339, audit proof skips and advance HIR authority, checker cost investigation, contextual lists and policy coverage.

## Approach and alternatives

Preserve independent reachable returns without treating an incomplete path as proven. Delegate six reviews and implementation slices. Compare counterexamples and controls, inspect collection and policy boundaries, and measure graph work separately before optimizing.

Keep declaration and contract admission intact. Cut blocked paths in a private refutation walk. Discard every partial success. Dropping unsupported statements would invent fall-through. Avoid changing the convergence model. Reuse scoped policy visitation for cells and retain contextual list facts at typed initializers. A stale type after reannotation or changed unannotated behavior refutes the approach. Profile the current graph in a private instrumented copy with a verdict oracle. No production performance change or timing claim is planned. Reject a traversal-first optimization if setup dominates.

## Scope and documentation

Verifier, typechecker, HIR typing, declaration policy parser, fixtures, BUGS, roadmap, architecture and policy subset in the SPEC. Preserve existing rationale and document the new verification boundary. No new keywords or changes to proof authority. Related work includes [call-site proof costs](2026-12-31-001102-proof-search-cost.md) and [list preservation](2026-12-31-083958-recursive-list-validation.md).

## Verification

- Red/green regression controls, frontend and verifier tests, optimized IR, build, Praetor delta, quick, complementary conformance, full, links and diff. Private logs in ~/.cache/briev-339-727f.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-31T09:21:20+01:00 — Plan created before implementation.

### 2026-12-31 09:29 CET · Cell formatting

The policy round trip failed because the canonical printer emitted a literal ellipsis in place of every cell body. Extend canonical rendering to include ports, metadata, pins, triggers and callable members. Exercise reparse, policy enforcement and idempotence. Preserve the debug display contract.

### 2026-12-31 09:33 CET · Integration and evidence

Six DeepSeek V4.1 Flash briefs covered path admission, proof audit, HIR,
graph profiling, method inference and policy scope. The integrator
adapted the proposals to immutable checking and subsequent elaboration.
The local baseline failed the independent-return test, rejected valid
empty arguments, left a typed list initializer unknown and rejected cell
policies. The new tests also deliberately remove a binding annotation
after HIR typing. Typed verification rejects that stale initializer,
then a fresh annotation clears it.

The #339 source case and the version without the predicate both reject
the feasible return of -1. A version returning zero stays skipped. The
audit found separate barriers for scalar domain admission, opaque handles
and generated loop obligations. Preserve those barriers. A mixed handle
postcondition would need a separate model before projecting conjuncts.
Generated loop return violations still require concrete replay and the
transaction gate veto remains intact. No unchecked result grants proof.

A private release probe copied the current call gate twice, inserting
timers only in the second copy. The prior 23-expression corpus pairs
each pair of facts with a third at index (i + 2j) modulo 23, then tries
every goal. Each of 12 passes compared all 12,167 verdicts to the
unmodified version and exercised 8,810 nonempty graphs. Setup from edge
collection through distance initialization took 100,905,875 ns total.
Closure took 14,916,245 ns. Setup includes lazy fact access. Small graphs
and clock overhead limit generalization. Measure construction frequency
per query on real projects before changing the algorithm. The separate
no-stdlib control at 767124455 covered 4,608 launches on two CPUs across
six layouts. The default paired medians were 1.89% and 1.62% slower.
Seeds 109 and 273 reversed the sign. No causal regression is established.

Final evidence goes in the private directory listed above. The focused
tests cover native output, explicit rejection, cell policy scope and
reparse, stale HIR, and feasible, blocked and unreachable paths.
