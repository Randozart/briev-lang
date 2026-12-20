---
schema: "codex-work-plan/v1"
created_at: "2026-12-20T08:40:19+01:00"
timezone: "Europe/Amsterdam"
status: "completed"
baseline_commit: "69b3f842d46bd12063c92cba0a6e092d89d5023b"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-20-080021-stability-batch-328-327-314-326.md"]
---

# issue319-txn-loop-verification

## Purpose

Verify convergent txn loop exit contracts for supported pure-integer bodies like std/string is_alpha_loop and is_numeric_loop without weakening the full exit contracts

## Approach and alternatives

The current body prover walks a callable `txn` body once and checks its
postcondition as if one pass had to end the loop. That is unsound as a
completeness claim for convergent loops: `std/string.bv`'s `is_alpha_loop`
and `is_numeric_loop` advance `i` one byte per pass and only satisfy
`i == s::Length` at loop exit, so path 2 is reported unproven despite an
inductive invariant.

Approach:

- Infer an inductive invariant for unannotated, callable, non-reactive `txn`
  loops from the relation structure in the active precondition and exit
  postcondition (for example, weaken `i < s::Length` to
  `i <= s::Length`), then run the existing convergent init/preserve
  obligations instead of treating the first pass as the exit.
- Make SMT discharge understand the length atoms the encoder already emits:
  accept `::Length`/`CharCount#` in the verifier's encodability gate and
  declare the generated length symbols in VC queries. This is a general
  encoding gap, not a string-specific rule.
- When no invariant can be inferred, retain the sound one-pass proof when it
  succeeds; otherwise report an explicit skip explaining that the exit
  contract needs loop reasoning, rather than a misleading single-pass
  "could not prove" warning.

Alternatives considered:

- Add explicit third-bracket invariants to the two stdlib loops only. Rejected:
  it would close the reproducer without teaching the verifier the general
  markup/proof, and every future convergent txn would refresh the same false
  warning.
- Weaken or remove the stdlib exit contracts. Rejected by the issue and the
  contract-first rule: the contracts are correct.
- Full termination/variant inference for every txn. Deferred: the existing
  convergent obligation design deliberately proves invariant entry and
  preservation without a progress obligation, and the issue permits reporting
  an explicit limitation. The inference here matches that documented scope
  rather than inventing a progress claim.

## Scope and documentation

- `briev-verify/src/verify.rs`: candidate invariant inference for unannotated
  callable `txn` loops, explicit skip when loop reasoning is unavailable,
  `encodable` alignment for length atoms.
- `briev-verify/src/smt.rs` and `briev-verify/src/smt/encoding.rs`: declare
  generated length symbols in VC queries and expose the structural length key.
- `src/analysis/verify_bodies.rs` and/or `tests/verify_report.rs`: regression
  tests pinning the full `i == s::Length` exit contracts, inferred invariant
  obligations, and the explicit unsupported-loop limitation.
- No language or SPEC change: this implements the existing `txn` contract and
  loop-invariant semantics.

## Verification

- Focused briev-verify and compiler unit tests for inferred txn invariants, length atoms, and negative controls; issue #319 reproducer report; cargo build; quick gate and conformance sweep; praetor validate on changed source dirs

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-20T08:40:19+01:00 — Plan created before implementation.

- 2026-12-20T11:14:07+01:00 — Completed #319. The verifier now infers an inductive invariant for undecided unannotated callable txn loops from weakened pre/post comparisons, runs the existing convergent init/preserve obligations, admits `::Length`/`CharCount#` in the VC gate and declares their synthetic SMT length symbols; uninferable loops report an explicit limitation. Evidence: `tests/verify_report.rs::string_classifier_loops_keep_their_exit_contracts_and_prove`, `briev-verify/tests/smt_encoding.rs`, `analysis::verify_bodies::convergent_invariant_tests`, quick gate 4726/4726, full gate 5388 passed / 22 skipped.
