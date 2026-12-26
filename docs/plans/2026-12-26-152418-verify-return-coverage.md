---
schema: "codex-work-plan/v1"
created_at: "2026-12-26T15:24:18+01:00"
timezone: "Europe/Amsterdam"
status: "implemented"
baseline_commit: "e8470a3a5c777027989234c94c9edfbf7f8a1a7f"
supersedes: []
superseded_by: []
related: ["2026-12-26-151414-loop-proof-fallback-and-feedback.md"]
---

# verify-return-coverage

## Purpose

Close the PE-6 verifier boundary defect recorded on 2026-12-26: a loop
invariant proof (`_init`/`_preserve`/`_exit`) must cover every normal return
that can produce the callable's result. Today a `term` before or inside the
body is either ignored or checked only against the loop invariant, so a body
that returns a postcondition-violating value is still reported proven.

## Scope and approach

- `briev-verify/src/verify.rs`: decompose early returns out of the continuation
  obligations (entry/preservation) and check them against the callable's
  postcondition with the precondition, loop invariant and path guard that hold
  at that return. Keep induction obligations for continuation paths.
- Preserve callable-kind semantics: in a `defn`, `term` returns from the
  callable; in a convergent `txn`/`node`, `term` ends the current pass and the
  loop repeats, so pass-end states continue to be checked against the
  invariant, not the exit postcondition.
- Veto loop-obligation proofs for transactions with a source convergence gate:
  the gate retry bypasses the postcondition check. Preserve concrete
  violations, report the existing convergence-gate limitation otherwise.
- Keep reports honest: a decomposed proof with any non-proven obligation must
  not also report sibling obligations as proven (the existing PE-6 control
  asserts this).
- Update `spec/SPEC.md` §10.4, `docs/architecture/verifier-arithmetic.md`,
  `docs/architecture/proof-efficiency-inventory.md`, and `BUGS.md`.
- Activate the two ignored PE-6 disproof tests and add controls for valid
  early returns, unsupported returns, inferred invariants, and gated
  convergent transactions.

Alternatives: checking early returns as a separate postcondition obligation
keeps the Hoare decomposition honest and reuses the existing symbolic/SMT path
walker; folding them into `_preserve` with a disjunctive postcondition was
rejected because the obligation DSL has one postcondition per obligation.

## Verification

- Existing PE-6 controls (positive floor, early return inside loop, early
  return before loop) plus new valid/unsupported/inferred/gated controls.
- `cargo test -p briev-verify` and the compiler verify-body suites.
- Forced-failure disproof: temporarily disable early-return collection and
  confirm the new/activated refutation tests fail; restore before commit.
- `bash scripts/gate.sh quick`, the complementary conformance test, and
  `praetor validate --warn` on changed source directories.

## 2026-12-26 results and evidence

- `briev-verify/src/verify.rs`: loop obligations now separate returning paths
  from `_init`/`_preserve`, add `<fn>_return_prefix` and `<fn>_return_loop`
  postcondition obligations for `defn` returns, keep convergent `txn`/`node`
  `term` as a pass end, suppress sibling `proven` report entries when any
  obligation in the bundle fails, veto loop-obligation proof credit for gated
  transactions, and scan foreach bodies/expression blocks for gates. `infer_invariant`
  filters candidates on return-stripped entry and step paths.
- `tests/pe6_verify_return_coverage.rs`: activated the two ignored refutation
  controls and added valid-return, inferred-invariant, unsupported-return,
  condition-table, and gated-transaction controls (9 tests total).
- Disproof (restored before commit): forcing `early_returns_end_callable =
  false` failed 6 of 9 PE-6 tests (the two original refutations, both valid
  return controls, inferred refutation, unsupported return, condition table);
  forcing `statement_contains_gate` to ignore `Foreach` failed the nested-gate
  control. Both restorations are verified by `grep FORCED-DISPROOF` returning
  nothing.
- Verification: `cargo test -p briev-compiler --test pe6_verify_return_coverage`
  (9/9), `cargo test -p briev-compiler --test verify_report` (8/8),
  `cargo test -p briev-verify` (all), `cargo test -p briev-compiler --lib
  analysis::verify_bodies` (78/78), `cargo build` (existing warnings only),
  `praetor validate --warn --target briev-verify/src` (no findings on changed
  functions; pre-existing file findings remain), `bash scripts/gate.sh quick`
  (pass, `target/gate-results/20261226T145711Z-80e3ee93419d/manifest.json`),
  and the complementary conformance sweep (`1 passed`, 4684 skipped).
- Docs updated: `spec/SPEC.md` §10.4/§10.5, `docs/architecture/verifier-arithmetic.md`,
  `docs/architecture/proof-efficiency-inventory.md`, and `BUGS.md`.
- Remaining boundary: PE-6 call-result consumption still needs independent
  callee discharge and the default-build invalid-body boundary; no consumer was
  wired here.

## 2026-12-26 reviewer follow-up: concrete return witnesses

The reviewer control `verify-backup-weak.bv` showed that a weak invariant
(`[i <= n]`) could still admit `acc == 1` and make `_return_loop` a hard
violation even though the executable never reaches that state. The fix now:

- Executes the real prefix (`_init`) and snapshots the loop's lower/end
  endpoints after that prefix, rejecting an endpoint that still depends on a
  loop-written variable (`frozen_endpoint` / `FrozenRange`).
- Stops re-assuming the entry precondition in `_preserve` and `_exit`; a
  parameter written by the loop can no longer prove the result from its entry
  value.
- Qualifies `_return_loop`: an abstract invariant failure becomes a hard
  violation only when bounded concrete replay from the executed prefix (16
  iterations / 64 paths, failing closed beyond either budget) reaches a
  failing return. Otherwise the obligation is `unproven`.
- Keeps result-less `term;`, `endprogram`, and transaction retry semantics out
  of the value-return postcondition check (`return_check_body` deadens them);
  only `term <value>`/tail returns are checked against the postcondition.

New permanent controls in `tests/pe6_verify_loop_entry.rs`:
`abstract_invariant_state_is_not_a_concrete_counterexample`,
`init_executes_the_full_prefix_before_checking_the_invariant`,
`exit_cannot_reuse_an_entry_precondition_on_a_written_parameter`,
`loop_endpoints_are_snapshotted_after_the_prefix`,
`unconditional_early_return_is_not_a_false_violation`.

Forced-failure disproofs (each restored before commit):
- Bypassing `qualify_return_loop` failed the weak-invariant control.
- Bypassing `frozen_endpoint` failed the snapshotted-bound control
  (`moving_preserve` became unresolved).
- Forcing `concrete_loop_return_violation` to `false` failed
  `foreach_early_term_inside_loop_must_be_refuted`, `changing_return_loop`
  and `moving_return_loop` controls.

Reviewer fixture results with the rebuilt binary: `weak` → no violation,
`weak_return_loop` unproven; `prefix` → `prefix_init` violated; `changing` →
`changing_return_loop` violated and `changing_exit` unproven; `moving` →
`moving_return_loop` violated, preserve resolved; `unconditional` → no
violation (preserve unproven).

Latest verification after the follow-up: PE-6 coverage 9/9, loop-entry 5/5,
verify_report 8/8, `analysis::verify_bodies` 78/78, `briev-verify` suite pass,
`gate quick` pass (5019/5019, manifest
`target/gate-results/20261226T155129Z-6832b5112336/manifest.json`),
complementary conformance 1 passed / 4684 skipped, praetor no findings on the
changed functions.
