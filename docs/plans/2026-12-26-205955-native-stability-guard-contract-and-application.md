---
schema: "codex-work-plan/v1"
created_at: "2026-12-26T20:59:55+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "e77cbc91bc29a48a8b7ae948973fe76c1e93cd51"
supersedes: []
superseded_by: []
related: ["2026-12-26-195257-native-stability-hir-programme.md", "2026-12-26-160023-native-guard-shadowing.md", "2026-12-26-203506-kintsugi-guard-and-contract.md"]
---

# native-stability-guard-contract-and-application

## Purpose

Advance guarded binding correctness, one-sided contracts, fallback evidence and AssemBLOCK qualification.

## Approach and alternatives

Resolve lexical binding identity in the shared frontend before selecting native storage. Require facts at joins to hold on both continuing paths, and union possible consumption. Preserve balanced expression parsing before trying the asymmetric form. Keep explicit contract sides through AST, HIR and serialization. Gather evidence on the application with Boolean equality restored in an isolated copy. Keep the existing fallback unless the full proof licenses batching.

Start with proof state at a guarded join. Keeping a fixed-length prefix can retain facts introduced by the taken branch after an older fact is killed. Carry facts across the join only when they remain valid on both paths. Preserve the skipped environment when the taken path always exits. Straight-line facts that survive both paths should remain available. This slice addresses fact propagation for assignments and leaves declaration identities and native storage to the next slice.

A guarded assignment that can invalidate a previously proven bound must make a subsequent check fail. The same mutation followed by an unconditional return must preserve the bound on the skipped path. A bound restored by both continuing paths must still be usable.

## Scope and documentation

The first slice affects the source typechecker, operator elaboration and guarded binding tests. Record the failure in BUGS.md and keep the lexical identity limitations in the guard review. The one-sided syntax work affects callable contract grammar, provenance, formatting and verification. The HIR certificate needs runtime bound stability, array extent, external interference and observability before it can guide emitter selection. Keep the existing interpreter and target behavior as controls.

Use the local cache directory briev-205955.2P4PZR for evidence. The AssemBLOCK probe starts from ecd96d1 and restores direct Boolean equality in the alignment controller. Run its four browser cases if the build emits a usable artifact.

## Verification

- Run the guarded binding and contract controls against the baseline and changed compiler. Keep the full application build and browser behavior as separate acceptance checks for #335. Use quick, conformance, Cargo build and Praetor for source changes. Run full before pushing shared analysis changes.

## Results and evidence

The saved release baseline accepted a taken-path postcondition after the
join even though the skipped path contradicted it. It also rejected a bound
valid after an early return. The debug implementation reversed both results.
The checker fixtures use the deny policy and cover rejected branch facts,
a discarded expression, an early return and a common bound across two paths.
The four lexical identity controls remain pending.

Kintsugi's router returned HTTP 503 at model discovery and both upstream
ports refused connections. Agnes was rate-limited, Mistral rejected the
request and the first GLM and DeepSeek briefs hit output limits. GLM later
reviewed the array-region walker. Its proposed move would discard the
caller's loop domain and its recursive fixture would hit the existing
cycle check. The integrator implemented the fact join.

The isolated AssemBLOCK build timed out after 240 seconds without a bundle.
Debugger samples with and without the comparison workaround landed inside
array-region analysis. A generated acyclic call graph with two identical
calls per definition took a median 4.078 s at depth 20. The single-call
control took 0.111 s. All three checks per shape succeeded with the same
saved release compiler. These are exploratory timings on a shared host.

Measure actual callee expansions and identical analysis contexts before
implementing summary reuse. Compare states with different parameter
offsets, pointer roots, active loop domains and recursion paths. Summary
reuse must preserve access regions and completeness, including fallback
behavior when disjointness cannot be proven. The hypothesis fails if
identical contexts are rare or removing duplicate expansion leaves the
application bottleneck intact. Keep #335 open until the build and browser
cases pass.


## Change history

- 2026-12-26T20:59:55+01:00 — Plan created before implementation.

## 2026-12-26T21:10:00+01:00 — Conformance and exit classification

Conformance found one shared obligation in the evented reader. Publishing the
new buffer length invalidates facts about the source buffer, including the
capacity facts required by the recursive call. Move the capacity guarantee
onto the existing prefix-view function's result using the scalar byte count.
Keep the existing contract and publication ordering, then exercise the live
evented reader. A second probe showed a discarded expression at the end of
a guard was being mistaken for a function exit. Use explicit exit detection
for the guarded join. Keep callable tail validation separate.

The complementary conformance sweep and native evented smoke passed after the contract change. The focused guarded tests passed with the four lexical identity controls still pending. The separate [#336 slice](2026-12-26-211354-rbv-336-postcondition-dominance.md) uses the same final gate run.
