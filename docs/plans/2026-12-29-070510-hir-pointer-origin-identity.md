---
schema: "codex-work-plan/v1"
created_at: "2026-12-29T07:05:10+01:00"
timezone: "Europe/Amsterdam"
status: "completed"
baseline_commit: "13dcb8439d860caab6093fb60e7654ef90ffb65f"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-29-002220-full-hir-declaration-coverage.md"]
---

# hir-pointer-origin-identity

## Purpose

Carry HIR declaration identity into early pointer escape diagnostics and retire competing match-arm lookup where covered.

## Approach and alternatives

Use a single body revision and structured declaration keys for escape propagation. Probe statement match and lexical shadows, compare against existing acceptance tests and inject missing or swapped evidence. Keep scalar discharge separate and conservative.

- Moving diagnostics only to final HIR would lose library and pre-guard checks. Never pair independent lowerings by ordinal.

## Scope and documentation

Baseline 13dcb8439. Pointer analysis, HIR binding producer, regression tests, architecture, BUGS and roadmap. Preserve diagnostic intent and prior rationale. No syntax or layout change.

## Verification

- Baseline disproof, focused pointer and HIR tests, native modes, build warnings, quick and conformance, Praetor changed directories, roadmap and offline docs, full before push.

## Baseline disproof

Two controls added before the migration failed on baseline `13dcb8439`:

- `guarded_pointer_shadow_does_not_escape_as_outer_integer`: checker reported
  `dangling pointer error ... local 'x'` after the guard-local `r`; expected
  native output was `7 7`.
- `expired_shadow_cannot_hide_a_state_escape`: the guard, `foreach` and match
  shadow forms were accepted before `saved = q as Int;`; expected a dangling
  state diagnostic in each case.

Evidence: `$HOME/.cache/briev-identity.1BqLLJka/red` (2 failed, 23 filtered).
The pre-change diagnostic sets were also saved as `before-analysis`,
`before-hir` and `before-tests`; no new Praetor finding was accepted.

## Implementation

- `src/hir/fact_layer.rs` projects expression uses from one already-lowered
  body to `HirValueKey`s. Scratch versions, effects, ranges and ownership are
  discarded. `body_parameter` uses a private standalone sentinel and is never
  compared across bodies. `closed_scalar_borrows` consumes that same body.
- `src/analysis/pointer_safety.rs` no longer contains `ArmBindings`, AST
  occurrence maps, `OriginKey` or the name-based `collect_taints` and
  `expr_taint` implementations.
- `src/analysis/pointer_safety/escapes.rs` checks origins with the projected
  declaration keys. It migrates address expressions, copies, assignments,
  declarations, guarded/block/mutex/defer/foreach bodies and statement and
  expression match bindings. Scalar discharge is evaluated lazily on the same
  body and is limited to direct top-level returns.
- A prior review identified one migration regression: `&arr[0]` on a local
  aggregate carrying pointer elements was classified as the element's pointee
  rather than the local array storage. A conservative pointer-binding shape
  pass now distinguishes pointer/slice roots from value roots; unknown shapes
  keep both origins. Regressions distinguish `&arr[0]`, `&h.p`, `&p[0]`, and a
  copied pointer `q = p`.
- Diagnosed statement IDs are tracked once so a block expression that is also
  reached from a statement walk cannot duplicate a diagnostic.

## Review and limits

Three external review prompts used `deepseek-v4.1-flash` via the VITRIOL
delegation script (`~/.codex/skills/vitriol-delegate/ask.py`). The reviews
surfaced the aggregate address regression and asked whether `DefId(0)` could
alias a real callable parameter. The regression was fixed and covered. The
sentinel now avoids ordinary callable IDs; HIR lambdas are opaque to the
standalone fact projection and cannot mint `Param` keys in that body. This is
a same-body identity only. Alias-overlap and call-overlap checks remain
name-based, closures are not independently checked by this pass, and
version-sensitive effects remain in the shared fact layer.

## Verification evidence

- Baseline red: 0 passed, 2 failed (`pointer_slice_mutation`, 23 filtered).
- Focused controls after the change: `cargo test -p briev-compiler --test
  pointer_slice_mutation` passed 26/26; the same-body shadow key test passed
  1/1 in the library suite.
- `cargo build` succeeded. No warning referenced the changed files; the
  existing `briev-verify` and binary warning sets remained.
- Praetor after normalization: `src/analysis` 389 findings (same as baseline),
  `src/hir` 149 (same as baseline), `tests` 0. No new diagnostic remained.
- Offline link check: 216 links checked, 0 errors, 6 excluded.
- Quick gate: pass, 5109/5109 tests, 5 excluded
  (`target/gate-results/20261229T075806Z-23a6f8a8e23e/manifest.json`).
- Conformance complement: 1 passed, 4774 skipped.
- Full gate: pass, 5962 passed, 26 skipped, 728.797 s.
- Preserved unrelated user edits by SHA-256: `benchmarks/RUNS.md`
  (`873ee11f…`) and `fuzz/Cargo.lock` (`27ac3047…`). The gate's automatic
  run-record append was removed to restore the pre-existing edit exactly.

## Change history

- 2026-12-29T07:05:10+01:00 — Plan created before implementation.
- 2026-12-29 — Added same-body HIR binding projection, escape migration,
  review-informed pointer-shape handling, and regression controls.
