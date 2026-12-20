---
schema: "codex-work-plan/v1"
created_at: "2026-12-20T08:35:10+01:00"
timezone: "Europe/Amsterdam"
status: "completed"
baseline_commit: "69b3f842d75980fa66b4bed3024b7e9531019618"
supersedes: []
superseded_by: []
related:
  - "docs/plans/2026-12-20-080021-stability-batch-328-327-314-326.md"
---

# issue318-verify-parameter-shadowing

## Purpose

Fix GitHub #318: `--verify-bodies` currently rejects or skips a pure definition
whose parameter shadows a same-named top-level global. The verifier's state-free
admission gate scans every identifier as a possible global read without applying
the declaration's lexical binders, so a parameter such as `position` is mistaken
for the global `let position: Int = 0`.

## Scope and approach

Make the verifier's global-read admission scope-aware. Parameter bindings are in
scope for the precondition, body, and postcondition; `let` bindings shadow
same-named globals after their initializer within the enclosing statement list;
guard bodies and `foreach` bodies introduce their own nested scope and do not
leak bindings outward. Keep genuine global reads rejected with the existing
diagnostic and retain the final skip behavior.

Add focused API regressions in `briev-verify` for the exact parameter/global
collision, a local `let` shadow, genuine reads in contracts/body, and ordering
(the initializer of a shadowing `let` still sees the outer global). Also exercise
the compiler CLI `--verify-bodies` report path for the issue reproducer.

Alternatives rejected:

- Special-casing parameter names only would leave local/guarded shadowing and
  genuine global-read detection stale and would not be a general scope rule.
- Suppressing the global check for any name that appears as a local anywhere
  would be unsound: a read before the local declaration still reads the global.

## Affected contracts and documentation

- `briev-verify/src/domain.rs` admission gate.
- `briev-verify/tests/` focused verifier regressions.
- `tests/verify_report.rs` or a focused compiler CLI regression.
- `docs/architecture/verifier-arithmetic.md` and `BUGS.md` records.

## Verification

- Pre-fix reproduction: the #318 pure defn with a same-named global is skipped
  as `global position is outside the state-free model`.
- Post-fix: focused `briev-verify` tests and `tests/verify_report.rs` pass;
  genuine global reads still skip; negative controls fail closed.
- `cargo test -p briev-verify` and the focused compiler regression pass.
- Record `git diff --check` and any gate/build limitations.

## Change history

- 2026-12-20T08:35:10+01:00 — Plan created before implementation.
- 2026-12-20T08:41:30+01:00 — Completed #318. `briev-verify::domain` now resolves
  parameter and local lexical binders before checking for genuine global reads,
  with sequential `let` visibility and nested guard/block/foreach scopes. Verified
  with 7 new `briev-verify/tests/parameter_shadowing.rs` regressions and the
  compiler `tests/verify_report.rs` positive/negative regression. The exact
  issue reproducer now reports 26 proven (1 own, `echo_value`), with `run` still
  skipped for its genuine global read; `cargo test -p briev-verify --lib --tests`
  reported 99 passed and 9 ignored, and `cargo test --test verify_report` reported
  5 passed. Praetor reports the same two pre-existing `unsupported_declaration`
  diagnostics in `domain.rs` and no new diagnostics. `git diff --check` clean.
