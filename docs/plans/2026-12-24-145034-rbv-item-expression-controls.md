---
schema: "codex-work-plan/v1"
created_at: "2026-12-24T14:50:34+01:00"
timezone: "Europe/Amsterdam"
status: "completed"
baseline_commit: "34d11132bdeb16c78791cba1a877996bd52388b4"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-24-124137-rbv-test-scaling-and-view-fixes.md", "../AssemBLOCK/ISSUES.md"]
---

# rbv-item-expression-controls

## Purpose

Fix the remaining RBV item-evaluation gap found by re-probing C4: item-scoped expressions in `b-class`/`b-show` currently reject valid string literals and boolean forms even though the browser item renderer can evaluate typed item fields. Confirm the other reported C4 view/RBV issues are already fixed and add only evidence-backed changes.

## Baseline and re-probe

Baseline commit `34d11132b`, branch `fix/rbv-item-controls`, clean worktree before implementation.

Confirmed on this baseline:

- `b-each` item `b-class="{ 'read': row.kind == 'read' }"` fails with `item-scoped expression ... is unsupported in b-each`.
- `b-each` item `b-show="!row.visible"` and `b-show="row.visible && row.otherVisible"` fail for the same reason.
- Direct item boolean visibility (`b-show="row.visible"`), boolean comparisons (`row.visible == true`), nested same-tag sibling extraction (#305), global `b-show` negation/conjunctions (#304), string item-trigger marshalling (#303), grouped string `match` arms, and reactive `foreach` over a list-returning call now compile and pass the existing/constructed browser probes.

The item validator in `src/view_compiler.rs::check_item_expr` duplicates a narrower grammar than the shared `parse_view_condition` and the generated item evaluators only handle one binary comparison. This is the defect to fix.

## Approach and alternatives

1. Replace the bespoke item validator with the shared bounded view-condition grammar (`field`, `field <op> <literal>`, literal, `!condition`, conjunction with `&&`), then verify every referenced field is the current item or a direct field of it (`row` / `row.field`). Reject non-item state fields with the existing explicit diagnostic instead of silently dead DOM.
2. Extend the generated item evaluators in both the vector and collection `b-each` paths to evaluate the same grammar: quoted string/number/bool literals, negated conditions, top-level conjunctions (quote-aware splitting), and item-field-to-literal comparisons. Use strict scalar equality and preserve the existing item root/key behavior.
3. Update the view compiler/API tests and add a Chromium regression covering a real `b-each` over struct rows with string-literal class conditions, negated visibility and a conjunction. Assert the rendered classes/visibility after an update and no page errors.
4. Verify and record the already-fixed items rather than reworking their implementations: run the existing #303/#304/#305 suite, a grouped-string-match browser probe, and a reactive-foreach-over-call browser probe.

Rejected alternatives:

- Precomputing booleans on row objects in every app; this is the workaround the compiler gap created and would leave the language limit in place.
- Accepting expressions that the generated runtime cannot evaluate; unsupported expressions must stay hard compile errors, never dead DOM.
- Evaluating with arbitrary JavaScript `eval`; keep the bounded parser/evaluator deterministic and injection-safe.
- Broadening item expressions to arbitrary state fields or function calls; those require a component-scoped state design and are out of this fix.

## Scope and documentation

Files expected to change: `src/view_compiler.rs`, `src/glue/web_generator.rs`, focused view-compiler unit tests, new/updated RBV fixture + browser harness under `tests/`, and task-appropriate documentation/spec wording if the supported item-expression grammar needs to be explicit.

Preserve existing keyed reconciliation, item key expressions, trigger parameter marshalling, `b-text`/`b-style`/`b-attr` behavior, and global `b-show`/`b-hide` semantics. Do not touch the dirty `/home/randozart/Desktop/Projects/briev-lang` checkout or AssemBLOCK.

## Verification

- Unit tests for the shared item-expression validator: accepted string/bool/field comparisons, negation, conjunction, item-rooted fields; rejected state fields, calls, disjunction and malformed expressions.
- Generated-JS assertions for both vector and collection item renderers (string literal, negation, conjunction).
- Existing `cargo test --test rbv_issue_303_305` (with browser available) confirms #303/#304/#305 still pass.
- New Chromium regression renders string-based classes and toggled visibility from `b-each` rows.
- Browser probes for grouped string `match` arms and reactive `foreach` over a list-returning call confirm those are already fixed on baseline.
- `cargo fmt --check`, focused `cargo test` targets, and `git diff --check`. Record any unavailable browser/harness prerequisite explicitly.

## Results and evidence

### Re-probe matrix

| Gap | Baseline result | Disposition |
|---|---|---|
| Item `b-class` string literal (`row.kind == 'read'`) | Rejected by `check_item_expr`; runtime already knew how to decode quoted literals after validation. | Fixed and covered by unit + Chromium regression. |
| Item `b-show` negation/conjunction (`row.kind == 'read' && !row.hidden`) | Rejected by `check_item_expr`; global #304 grammar passed but item path had a narrower copy. | Fixed with the shared bounded condition grammar and generated evaluator. |
| `b-class` condition ending in a string literal | `parse_class_expr` stripped the closing quote from the condition, corrupting it even after validation. | Fixed with a raw pair parser; legacy class-expression behavior retained separately. |
| String item triggers (#303) | Existing regression passed, including typed String marshalling/browser probe. | Already fixed; no new code change. |
| `b-show`/`b-hide` negation and conjunctions (#304) | Existing regression passed. | Already fixed; no new code change. |
| Nested same-tag siblings in `b-each` (#305) | Existing regression passed. | Already fixed; no new code change. |
| Grouped string `match` arms | Temporary RBV fixture built; Chromium rendered `3` for the grouped arm with no page errors. | Already fixed; permanent native + RBV/Chromium closing regression added. |
| Reactive `foreach` over a list-returning call | Temporary RBV fixture built; Chromium rendered `2` after iterating the returned list with no page errors. | Already fixed; permanent native + RBV/Chromium closing regression added. |

### Implementation

- `src/view_compiler.rs`: item-rooted scalar validation now uses the shared bounded condition grammar; `b-show` accepts `!`/`&&` while `b-class`/`b-text`/trigger arguments retain the single-field comparison grammar. Non-item/global fields remain explicit errors. `parse_class_expr_raw` preserves condition string literals for `b-class`.
- `src/glue/web_generator.rs`: one bounded item evaluator is shared by vector and collection `b-each` renderers; it supports quoted literals, quote-aware comparison/conjunction parsing, leading negation and item-field reads without JavaScript `eval`.
- `spec/SPEC.md` and `docs/architecture/features/rendered-briev-wasm.md` document item-scoped expression semantics.
- New regression: `tests/fixtures/rbv_item_expression_controls.rbv`, `tests/rbv_item_expression_controls.rs`, and `tests/rbv_item_expression_controls_browser.mjs`.
- Closing C4 regressions: `tests/fixtures/grouped_match_and_reactive_foreach.bv`, `tests/fixtures/rbv_match_and_reactive_foreach.rbv`, `tests/rbv_match_and_reactive_foreach.rs`, and `tests/rbv_match_and_reactive_foreach_browser.mjs`. The fixtures exercise grouped string alternatives and fallback from runtime state, plus `foreach` directly over a list-returning call in initial and update transactions.

### Verification

- `cargo test --lib view_compiler::tests` — **58/58 passed**.
- `cargo test --lib web_generator::tests` — **37/37 passed**.
- `PLAYWRIGHT_MODULE=... cargo test --test rbv_item_expression_controls -- --nocapture` — **1/1 passed** (bundled build, keyed node retention, string `b-class`, negated/conjoined `b-show`).
- `PLAYWRIGHT_MODULE=... cargo test --test rbv_issue_303_305 -- --nocapture` — **1/1 passed** (existing #303/#304/#305 browser regression).
- `bash scripts/gate.sh quick` — **passed**; manifest `target/gate-results/20261224T142007Z-00c36ccb8e5b/manifest.json` (the gate recorded its pass in `benchmarks/RUNS.md`).
- `cargo nextest run -p briev-compiler --lib -E 'test(~conformance_sweep)' --no-tests fail` — **1 passed, 4591 skipped** (complementary selection).
- `PLAYWRIGHT_MODULE=... cargo test --test rbv_match_and_reactive_foreach -- --nocapture` — **2/2 passed** (native fixture 2/2 tests plus bundled RBV Chromium initial/update assertions).
- `cargo build` — passed; warnings are the repository's pre-existing warning baseline. `cargo fmt --check`, `node --check tests/rbv_item_expression_controls_browser.mjs`, `node --check tests/rbv_match_and_reactive_foreach_browser.mjs`, and `git diff --check` passed.
- `praetor validate --warn --target src` — repository-wide baseline reports many pre-existing diagnostics (exit non-zero); no new diagnostic named the added item-evaluator/validator helpers. Existing `emit_collection_each` parameter-count warning predates this change.

No blockers remain for the confirmed item-expression gap. The grouped-match and reactive-foreach items now have permanent native and RBV/Chromium closing regressions in addition to the original probe evidence.

## Change history

- 2026-12-24T14:50:34+01:00 — Plan created before implementation.
- 2026-12-24T14:50:34+01:00 — Expanded with confirmed repro matrix, bounded grammar decision, scope and verification.
- 2026-12-24T14:50:34+01:00 — Implementation and evidence recorded; item expression fixes verified by unit, browser, quick gate and complementary compiler tests.
- 2026-12-24T15:58:30+01:00 — Added permanent grouped-match and list-returning reactive-foreach closing regressions; native fixture 2/2 and Chromium regression passed.
