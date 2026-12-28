---
schema: "codex-work-plan/v1"
created_at: "2026-12-28T19:34:09+01:00"
timezone: "Europe/Amsterdam"
status: "implemented"
baseline_commit: "96bec2593d3f2882cc45303d9a1c80b39bf2335b"
supersedes: []
superseded_by: []
related: ["2026-12-28-173615-hir-branch-loop-borrows.md"]
---

# typed-return-provenance-batch

## Purpose

Accept proven scalar returns across structured control flow while rejecting escaping addresses. Advance the parallel HIR, cost, syntax and qualification tracks.

## Approach and alternatives

Share the HIR transfer with the checker, pass actual parameter types and keep unsupported cases conservative. Isolate independent investigations and test designs from compiler changes.

A dereference can itself return an address. Never drop taint at every load or trust the declared output alone. A cast, escaping match arm, nested return, rebind or shadow that hides an address disproves the exemption. Avoid a second AST proof and retain declaration checks.

## Scope and documentation

Update pointer_safety, HIR fact_layer, pointer_slice_mutation, BUGS, hir-authority and ROADMAP. Preserve existing rationale. Baseline Praetor counts are 389 analysis, 149 HIR and 0 tests. No language or optimization change. Parallel briefs cover declaration identity, exclusive paths, interprocedural summaries, direct merges, root deltas, proof consumers, contract-side parsing and native controls. Record implementation boundaries and falsifiers before any independent production optimization.

## Verification

- Disprove on baseline, run positive and escape controls, native probes, build, Praetor delta, focused, quick, conformance and full suites.

## Results and evidence

On 96bec2593 the loop returned a false dangling-pointer error. Conversely the checker accepted both a direct cast in a match result and a cast through an arm-local copy. The first fixed-point implementation also tainted an outer integer through a pattern binding. With occurrence-local keys the remaining failure was a leaked pointer type. Reusing the lexical frame resolved it. Both native modes produced 10, 12 and 14, and a separate shadow probe printed 77. The 23 pointer and four contract controls passed before integration with BAD-005. Final evidence is retained outside the checkout under the batch prefix.

### Parallel findings and follow-up gates

Ten DeepSeek Flash briefs and two review briefs contributed designs and controls. The following limits distinguish experiments from shipped behavior.

* Declaration identity now distinguishes pattern and direct expression-block declarations. Durable IDs for guarded and loop locals across all phases still require H1. Preserve the initializer’s preceding binding and reject address returns through a colliding binder.
* An exclusive join needs retirement on every continuing edge. Test one surviving edge, both retired, neither retired and a terminating arm. Never carry retirement from the first arm into the second. The current proof keeps retirement at the whole statement.
* Returning an address and retaining an argument are independent effects. Before widening call coverage, compare a borrowing helper, a state-storing helper and a forwarded parameter through a void call. Require a retention contract for opaque calls where intent is unavailable.
* Keep the existing root-specific retirement consumer and contract/watchdog gates. A closed scalar return cannot authorize removal of a range check.
* For direct field merges compare raw plus matching field against contents_since, including the base equalling its destination. Self-load cannot be skipped. For raw loads exclude container storage only from incoming facts. Compare all plans and IR before timing. The proposed copy-only experiment does not model these loads.
* The root subscription shortcut already uses extend_pending on monotone sets. Equal-size replacement is outside its invariant. Test late growth and old-root writes against the independent sweep before proposing deltas. No speed claim or production solver change.
* The contract control protects an indexed list precondition. Ordinary bracket parsing must win before an omitted-side fallback. Carry authored sides through AST, HIR, verifier, formatter and BEAST before enabling new syntax. The current explicit bit cannot distinguish every form.
* Qualification includes the original loop, a pointer-dependent guard, the cast and nested-block rejections, and overflowing offset controls. No device, Kani or benchmark qualification is claimed.

## Change history

- 2026-12-28T19:34:09+01:00 — Plan created before implementation.
- 2026-12-28T19:47:45+01:00 — The adversarial arm-local shadow control still failed after fixing escape provenance. The expression block overwrote the outer type during inference. Extend scope to src/typechecker/mod.rs (65 existing Praetor findings), reusing lexical frames for inference and elaboration. Keep the final expression inside the frame and restore on errors. Qualify against both native routes.
- 2026-12-28T20:45:09+01:00 — Fast-forwarded to 289c8a02e before final verification. Added the contract ambiguity control, match origin checks, scope restoration and checked offset arithmetic.
- 2026-12-28T21:57:57+01:00 — Two further DeepSeek reviews followed the first full suite. The nested loop disproof succeeded against that candidate. A let under a loop shadowed its arm binder but the declaration and use had different keys. Re-index nested statement scopes after the enclosing bindings and add guard and loop counterexamples. Repeat the gates on the corrected tree.
