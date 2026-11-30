---
schema: "codex-work-plan/v1"
created_at: "2026-11-29T21:12:26+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "852bfa39f5a5d9d46a25505d96bbe090d5346472"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-11-29-203541-mermaid-reactor-export.md"]
---

# reactor-flow-proofs

## Purpose

Expose conservative reactor reachability, quiescence, progress and co-enabled state conflict proofs for checked native Briev.

## Approach and alternatives

Explore concrete states for a closed, explicitly supported scalar reactor fragment. Stop at unknown effects, scheduling ambiguity or a state limit and expose evidence rather than changing acceptance.

- A name-based graph can nominate checks but cannot prove reachability. Full symbolic execution or SMT can extend coverage later using the same distinction between a result and unknown.

## Scope and documentation

Read-only reactor-proof CLI, typed frontend, proof report, tests and architecture notes. Hosted quiescence is normal exit; explicit residency and external scheduling remain outside this first proof fragment.

## Verification

- Exercise a healthy exit, broken handoff, repeatable cycle, conflicting guards and writes, disjoint guards, unsupported effects, and state-limit exhaustion. Compile and execute a quiescent hosted fixture. Apply quick, conformance, build and Praetor gates.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-11-29T21:12:26+01:00 — Plan created before implementation.

## Implementation and verification record

The causal analysis already derives candidate handoffs from contracts. The new
inspection pass explores reachable values in a closed scalar fragment and
retains evidence when guards are co-enabled. A run stopped by an unsupported
effect or the state budget cannot prove that an unseen node is unreachable.

SPEC §11.5 and the hosted SSA loop already converge to process exit at
quiescence. SPEC §9.4.3 and the explicit-terminator diagnostic previously
implied that a missing explicit terminator always meant indefinite execution.
Clarify both and keep the existing runtime behavior. See the architecture note
for the admitted fragment and interpretation of results.

Final evidence uses logs under /tmp/briev-flow. Required checks include the
ordinary build, quick gate, library conformance, affected CLI and
cross-target-classifier tests, and before/after Praetor checks.
