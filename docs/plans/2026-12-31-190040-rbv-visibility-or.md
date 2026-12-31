---
schema: "codex-work-plan/v1"
created_at: "2026-12-31T19:00:40+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "73df4f74f1f2a3f56fb04e951093ccf66beabf91"
supersedes: []
superseded_by: []
related: []
---

# rbv-visibility-or

## Purpose

Allow pure alternatives and grouped conditions in reactive visibility directives.

## Approach and alternatives

At 73df4f74f the Hall cannot express school <= 2 || school == 5 and has to mirror permissions in state. Extend the bounded condition tree for top-level and item visibility, retaining scope, quoting, comparisons, negation, validation and dependency discovery. Avoid arbitrary host expression evaluation. Update SPEC, Learn, architecture and roadmap. Reject if a branch goes stale, invalid syntax escapes validation or precedence differs between item and root.

- No alternative selected yet; record any material tradeoff before implementation.

## Scope and documentation

Identify affected files, contracts and documentation before implementation.

## Verification

- Exercise the Hall example, groups, literals, malformed operators, subscriptions and list rows. Targeted compiler and Chromium checks, quick plus conformance, build, determinism, Praetor, evidence.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-31T19:00:40+01:00 — Plan created before implementation.

- 2026-12-31T19:13:03+01:00 — The shared parser and compiled predicates replace browser string splitting. Scoped item visibility now includes b-hide. Constant expressions initialize once. Revised the SPEC, reactive tutorial, architecture, syntax grammar, bug ledger and roadmap. The initial Chromium probe exercised school values 0 through 6 and a second study field. Recheck after simplifying row marker detection. Final checks include cargo build, scripts/gate.sh quick, complementary conformance_sweep, both focused RBV integrations with Chromium, Hall probe, grammar validation, Praetor delta and benchmarks/ll_determinism_check.sh --quick. Retain private logs under /scratch/briev-builds/rbv-or with the evidence runner record in evidence/. No native lowering, device or timing claims.
