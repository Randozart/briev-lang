---
schema: "codex-work-plan/v1"
created_at: "2026-12-28T17:36:15+01:00"
timezone: "Europe/Amsterdam"
status: "implemented"
baseline_commit: "77345f71b3cb47d72d0b5348d5760881a388c965"
supersedes: []
superseded_by: []
related: ["2026-12-28-160722-hir-local-pointer-lifetime.md"]
---

# hir-branch-loop-borrows

## Purpose

Prove when a local scalar's final immutable pointer use ends across structured control flow.

## Approach and alternatives

Charge all nested uses to the enclosing statement. Retain exposure on unsupported effects or bindings.

Immutable copies allow a union of uses across arms and iterations. A path-sensitive fixed point could retire earlier but needs alias transfer for every backedge. Reject this approach if a later copy, one escaping arm or another iteration can observe a prematurely recovered range.

## Scope and documentation

Extend src/hir/fact_layer.rs and preserve the early checker boundary and existing rationale. Update hir-authority, ROADMAP and BUGS. No change to syntax, public effects, allocation or target lowering. Baseline only proves straight-line uses and Praetor reports 149 HIR diagnostics.

## Verification

- Run red and green HIR cases, native controls, pointer suite, Praetor delta, build, quick, conformance and full gates.

## Results and evidence

The baseline failed the guarded copy control (expected a proven 9). All 35 HIR fact tests passed during development, including a check of every intervening loop generation. The parser lowers statement-position match through an expression with block arms. Test that representation directly and keep the early dangling-return check straight-line. The review suggested earlier retirement within an always-taken arm. That requires an independent proof of reachability and path-specific exposure at joins. This delivery deliberately requires a fresh overwrite after the whole statement. Final gate evidence belongs to the tested tree and CI.

## Change history

- 2026-12-28T17:36:15+01:00 — Plan created before implementation.
- 2026-12-28T17:44:00+01:00 — Added lexical scopes, typed inputs and whole-statement retirement. Tests cover guarded match arms, nested addresses, zero trips, backedges, shadowing, retention and later reads.
