---
schema: "codex-work-plan/v1"
created_at: "2026-12-24T12:41:37+01:00"
timezone: "Europe/Amsterdam"
status: "active"
baseline_commit: "34d11132bdeb16c78791cba1a877996bd52388b4"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-24-102621-proof-efficiency-programme.md", "../AssemBLOCK/ISSUES.md", "../AssemBLOCK/docs/implementation/PROGRESS.md", "../AssemBLOCK/docs/plans/2026-12-24-124137-index-rbv-modularization.md"]
---

# rbv-test-scaling-and-view-fixes

## Purpose

Fix compiler and RBV defects exposed by AssemBLOCK DATA-001 and unblock the `index.rbv` modularization:

1. pathological `brievc test` compile-time scaling;
2. a clean compiler-upgrade gate against unchanged AssemBLOCK;
3. case-sensitive `b-each` iterable lookup that silently drops rows;
4. component/module-scoped reactive state with one writer per binding scope;
5. the remaining view-expression, reactive-iteration, and aggregate-result lowering gaps.

This is a compiler correctness and developer-experience plan. It must not special-case AssemBLOCK, weaken proof obligations, relax single-writer checks, or turn the suite into a timeout contest.

## Current evidence and guardrails

Known facts at plan creation:

- Compiler `main` is `34d11132b` with pre-existing uncommitted proof-efficiency work in `src/`, `docs/`, and new HIR files. That work is out of scope and must not be overwritten, staged, committed, or mixed into this plan's commits.
- `brievc check src/academy-store.bv` finishes in roughly four seconds.
- `brievc test tests/academy-store.bv` exceeded 50 minutes at roughly 100% CPU without useful output.
- An unchanged AssemBLOCK `a03954f` worktree also exceeded a 180-second timeout for that suite, so the blow-up is pre-existing and not caused by DATA-001.
- AssemBLOCK's `make build index.rbv` takes roughly ten minutes and about 1 GB RAM.
- The current development compiler can reject unchanged AssemBLOCK because the integer-division proof migration is unfinished. AssemBLOCK verification therefore uses the validated Dec 22 binary at `../briev-lang/target/release/deps/brievc-997cd94a0f8bef01` with `BRIEV_HOME=../briev-lang`.

Guardrails:

- Work in a new isolated worktree from the intended clean compiler baseline; never use the dirty proof-efficiency checkout for these changes.
- Never "fix" compile time by raising timeouts, skipping proof/codegen phases, disabling tests, or introducing a special path for `academy-store` or AssemBLOCK.
- Establish before/after evidence on the same host and workload. Keep raw logs outside the checkout and record portable evidence labels in this plan.
- Preserve deterministic diagnostics, output bytes, proof obligations, and root-scope `b-bind` semantics.
- Split fixes into small commits/worktrees; do not mix unrelated proof-efficiency edits with view fixes.

## Approach and alternatives

Fix the feedback loop first, then the concrete language/product gaps:

1. Measure check, test, and build modes by phase and find the superlinear work.
2. Remove the dominant repeated analysis/lowering cost while preserving semantics and diagnostics.
3. Add an explicit upgrade gate that compiles and smoke-tests unchanged AssemBLOCK with a candidate compiler.
4. Normalize `b-each` directive parsing without destroying identifier case; turn unresolved iterables into visible compile errors.
5. Re-probe each open view/RBV/aggregate issue on current code, then fix shared roots with native and Chromium regressions.
6. Design scoped reactive state before implementation, with lexical ownership and one writer per binding per scope, then implement analysis, diagnostics, and codegen while preserving existing root behavior.

Rejected alternatives:

- Raising test timeouts or merely parallelizing the existing work; this masks the pathology.
- Treating `memorySidecarCells` as a spelling mistake in AssemBLOCK; the language should not silently lowercase user identifiers or silently render an empty loop.
- Allowing multiple root writers to make extraction easier; this breaks the guarantee that motivated the feature.
- Special-casing AssemBLOCK symbols, job names, or files in the compiler.
- Fixing only direct symptoms (for example, precomputing a boolean in the app) while leaving the underlying `b-each`/aggregate lowering defect open.
- Rewriting the compiler's proof system or weakening obligations as part of a view fix.

## Ordered work packages

### C0 — Reproduce, instrument, and freeze baselines

1. Create a clean worktree from the chosen compiler baseline and verify the active proof-efficiency worktree remains untouched.
2. Build a release/development compiler and record exact binary hashes and build flags.
3. Measure the same workloads on a fixed host:
   - `brievc check src/academy-store.bv`;
   - `brievc test tests/academy-store.bv` with an external measurement cap (the cap is diagnostic, not the product gate);
   - `brievc check index.rbv` and AssemBLOCK `make build` on unchanged `75fcd13`;
   - the same `tests/academy-store.bv` workload against an unchanged AssemBLOCK `a03954f` worktree to confirm the regression is pre-existing.
4. Add or use opt-in compiler instrumentation to report wall time, peak memory, and work counts for parse/front-end, typecheck/ownership, proof generation or verification, RBV/txn lowering, aggregate lowering, LLVM emission, and WASM encoding. Default user output must stay unchanged.
5. Turn the largest case into a reduced compile fixture if possible, and record which phase repeats expensive work and at what frequency.

**Exit:** a repeatable benchmark command, frozen baseline numbers, and a phase profile identify the dominant superlinear cost. No timeout, test, or proof gate has been weakened.

### C1 — Fix pathological test-mode compile-time scaling

Optimize the dominant measured cost, not a guessed one. Likely shapes to test against the profile include repeated immutable-fact/proof recomputation across test targets, re-lowering of unchanged shared modules, or quadratic scans during transactional analysis. The profile decides the actual fix.

Requirements:

- Preserve compiled output and diagnostics for existing fixtures.
- Avoid global mutable caches that leak between compilations, break determinism, or retain unbounded memory. Scope caches to a compilation/request and key them by every input that affects the result.
- Do not optimize only the benchmark by bypassing proof or lowering phases.
- Add a deterministic regression for the structural cause (for example, an analysis call-count budget or a reduced large fixture), in addition to benchmark documentation. Do not rely only on a fragile wall-clock CI threshold.
- Measure peak memory as well as time; a fix that trades time for unbounded RAM is not acceptable.

Acceptance:

- The reduced workload's superlinear behavior disappears or is reduced to the low-order cost explained by the profile.
- `brievc test tests/academy-store.bv` completes within the normal test budget, with an initial target of 60 seconds on the validation host and no memory blow-up. If that target is not reachable without a larger architectural change, stop and record the measured lower bound and remaining bottleneck rather than silently relaxing the goal.
- `brievc check src/academy-store.bv` does not regress, and unchanged AssemBLOCK `make build index.rbv` is not slower or materially heavier.
- Full compiler tests and the existing proof/codegen gates pass unchanged.

### C2 — Clean compiler-upgrade gate against unchanged AssemBLOCK

Add a documented release/upgrade gate that accepts a candidate compiler and a clean AssemBLOCK checkout:

1. Resolve an explicit AssemBLOCK repository path and pinned commit (`75fcd13208d83b306ee6d83f2954423bf092cb2b` initially). Use a clean temporary worktree or clone; never mutate the developer's active checkout.
2. Run the candidate compiler on the unchanged application: check `index.rbv`, build the browser artifact, and run the full Chromium smoke with the normal prerequisites.
3. Report `passed`, `failed`, or `unavailable` with the missing prerequisite named. Missing browser/runtime prerequisites must never be reported as success.
4. Keep the gate outside ordinary compiler semantics. It verifies the candidate; it does not inject AssemBLOCK-specific compiler branches.
5. Coordinate with the active integer-division proof migration. A candidate that intentionally enforces new proof errors must complete the migration or fix the false positive; it may not be promoted while the unchanged baseline fails.

**Exit:** running the gate with the validated release binary passes unchanged `75fcd13`; running it with a candidate compiler yields a trustworthy pass/fail result. Promotion of a compiler that rejects unchanged AssemBLOCK is blocked with the failing phase and diagnostics preserved.

### C3 — `b-each` iterable case normalization and visible errors

Root cause observed in AssemBLOCK: the directive processor lowercased `memorySidecarCells` to `memorysidecarcells`, then performed a case-sensitive lookup and silently skipped the loop with only a warning.

Implementation:

1. Parse `b-each:<expr>` so the directive name is matched case-insensitively while the iterable expression/identifier keeps its source case and normal language lookup rules.
2. Remove the blanket lowercasing of the iterable payload. If a canonical form is needed for a directive name or attribute, canonicalize only that token, never user symbols.
3. Resolve the iterable through the ordinary lexical/type resolver and preserve exact source spans in diagnostics.
4. Treat an unresolved identifier, non-iterable value, or unsupported iterator type as a compile-time error pointing at the `b-each` directive. Do not silently emit an empty list or downgrade a broken loop to a warning.
5. Check adjacent directives that share the same normalization path (`b-show`, `b-class`, triggers, and string items) for the same bug, but keep behavior changes scoped to proven defects.

Tests:

- native front-end/lowering fixture with camelCase and snake_case list bindings;
- Chromium fixture rendering both, updating rows, preserving keyed nodes/focus, and rejecting a misspelled iterable at compile time;
- diagnostic-snapshot test proving the error names the unresolved symbol and source location.

**Exit:** camelCase and snake_case iterables compile and render identically; a typo fails compilation visibly; no silent empty `b-each` remains for an invalid iterable.

### C4 — Remaining view/RBV and aggregate fixes

First re-probe every listed issue on the current baseline and build a matrix: issue number, minimal fixture, current status, owning compiler phase, and closing regression. Close already-fixed issues with evidence; do not re-fix stale bugs. File an issue for any confirmed gap without one.

Groups and required regressions:

1. **`b-each` item semantics**
   - item-scoped expressions such as `cell.highlightKind == 'read'` inside `b-class`/`b-show`;
   - nested sibling `div`s inside an item being lost;
   - string item triggers and boolean `b-show` forms that historically failed;
   - per-item dynamic `b-style` and `b-attr` updates (issue #333), without replacing keyed nodes or losing focus;
   - reactive `foreach` whose iterable is a list-returning call.
   - Closing tests must assert the rendered DOM after updates, not just the emitted dispatcher text.

2. **Control and aggregate lowering**
   - nested struct-field list `foreach` in transactions (issue #327);
   - projected aggregate `Result` payload producing invalid wasm32 IR (issue #331);
   - RBV `unwrap`/aggregate path trapping in Chromium (issue #332);
   - grouped string `match` arms selecting the fallback; cover each alternative and the fallback in native and RBV output.

3. **Shared-root rule**
   - Fix the common lowering/type/ABI cause where possible rather than adding one-off backends for each symptom.
   - Each fix lands with a minimal native test where applicable, an RBV compile test, and a Chromium test for browser-visible behavior.
   - Preserve deterministic output, diagnostics, keyed DOM identity, and existing `b-bind` guarantees.

**Exit:** every listed item is fixed with its closing regression, confirmed already fixed with evidence, or explicitly deferred in a linked issue with a verified blocker. No confirmed defect may remain hidden behind a silent fallback.

### C5 — Component/module-scoped reactive state

This is the largest language change and needs an explicit design before code.

1. **Design record.** Add `docs/architecture/scoped-reactive-state-decision-record.md` specifying:
   - the lexical unit that owns state (component and/or module scope);
   - declaration, lookup, import/export, and shadowing rules;
   - how transactions in that scope are associated with bindings;
   - that root-scope behavior remains compatible;
   - that each binding/scope pair still has exactly one writer transaction;
   - how an explicit controller boundary exposes mutations to another scope without creating a second writer;
   - lifecycle when a component instance is created, reused, or removed;
   - diagnostics for unresolved names, ambiguous lookup, unauthorized cross-module writes, and multiple writers.
2. **Front end.** Represent and resolve scoped state with stable owner identity. Keep root declarations as the existing root owner.
3. **Writer analysis.** Enforce one writer per binding per ownership scope. Two writers in the same component/module must fail with both source locations. Imported private state is read-only; cross-module mutation must go through a single exported controller or owned state API.
4. **RBV/lowering and runtime.** Generate independently scoped state cells and rerender only the affected scope where practical. Ensure state is keyed by component identity, not merely by source name, so two instances of the same component do not share mutable state accidentally.
5. **Compatibility.** Existing root-level `b-bind` programs compile with unchanged behavior and diagnostics. Migration is opt-in per extracted component/module.

Required tests:

- fixture with two component instances that both declare `count`: updates to one do not affect the other;
- one writer accepted in each scope;
- two writers in the same scope rejected with both locations;
- cross-module write to non-exported state rejected;
- exported controller mutation accepted while direct second writer is rejected;
- component removal/remount starts clean or restores from an explicit store, as specified;
- root-scope compatibility and existing RBV smoke suites.

**Exit:** the design record, implementation, diagnostics, native/compile tests, and Chromium interaction tests all agree. AssemBLOCK can extract a stateful feature without placing all of its writes at root scope or creating duplicate writers.

## Sequence and dependencies

1. **C0 → C1** first: the test suite is not a usable feedback loop until scaling is fixed.
2. **C2** can be prepared after C0 and must be green before any candidate compiler is promoted; resolve the division-proof interaction independently of view fixes.
3. **C3** is a small, high-value fix and should land early; it removes a silent UI failure and confirms directive normalization.
4. **C4** can proceed issue-by-issue after C3. Re-probe first; prioritize the shared item-dispatch and aggregate-lowering roots because they unblock both AssemBLOCK UI cleanup and future components.
5. **C5** design may start in parallel, but implementation should follow C3 and the item-semantics portion of C4, since scoped components will exercise those paths heavily.

Each work package is a separate commit series with its own focused tests. Do not bundle the division-proof migration, view fixes, and scoped-state implementation into one integration branch.

## Scope and documentation

Compiler code and tests across front-end parsing, RBV expression/directive lowering, proof/fact reuse, aggregate/Result lowering, RBV codegen, and browser harness fixtures.

Documentation to update as semantics change:

- Briev specification/reference pages for `b-each`, scoped state, writer rules, and any corrected lowering semantics;
- `docs/architecture/backend-contracts.md` or the relevant ABI/aggregate contract when lowering changes;
- new scoped-state decision record;
- issue links in Briev and AssemBLOCK when defects close;
- this plan's results/evidence section.

Out of scope: AssemBLOCK UI refactoring itself, game features, new compilers/architectures, benchmark claims unrelated to the measured compiler path, and changes to the active proof-efficiency programme except the compatibility needed for the upgrade gate.

## Verification

Per work package:

- run the repository's normal Rust unit/integration tests, release build, and Briev/RBV test suites;
- run focused native regressions and RBV/Chromium fixtures for each changed language behavior;
- verify diagnostics and output determinism where they are part of the contract;
- run the compiler-upgrade gate against unchanged AssemBLOCK once available;
- record before/after timings, memory, command invocations, compiler binary hashes, and any unavailable prerequisites;
- keep raw logs and traces outside the checkout with a portable evidence label.

Do not claim a full green run if a formerly hanging suite was only skipped. If a gate cannot run, report the exact missing prerequisite and keep it open.

## Risks and rollback

- **Optimizing the wrong phase:** require the C0 profile and a reduced fixture before C1 changes; revert independently if semantics or memory regress.
- **Cache correctness:** scope and key every cache by all semantic inputs; add determinism/repeated-compile tests.
- **Proof migration entanglement:** treat the dirty proof-efficiency work as separate; the upgrade gate must remain honest if that work is incomplete.
- **Directive normalization:** test camelCase, snake_case, keywords, and malformed input; never silently lowercase user code.
- **Complex scoped-state semantics:** settle ownership, lifecycle, and diagnostics in the design record before code; keep root behavior untouched.
- **Aggregate ABI changes:** land each aggregate fix with wasm validation and browser execution, not only native IR tests.
- **Worktree confusion:** verify `git status` before creating each worktree and again before committing; never stage unrelated modified files.

## Results and evidence

- **C0–C4:** landed on `main` as the interpreter scaling fix, CSS-import support, `b-each` case/error fix, upgrade gate, aggregate regressions, and item-expression controls. Issue re-probes found #327/#331/#332/#333 and grouped string `match`/reactive `foreach` already fixed; closing regressions were added where still missing. Focused and browser evidence is recorded on the individual work-package commits.
- **C5 first slice (2026-12-24):** design record added at `docs/architecture/scoped-reactive-state-decision-record.md`; SPEC §21.3 now records qualified ownership, component member write scope, module controller boundaries, bound-scope one-writer rules, and explicit persistence. Enforcement added in `src/analysis/component_instances.rs` rejects a component member transaction that assigns outside its obj slots before emitting variants. Tests added for independent mount bind routes, same-mount ambiguity, module-private state identities, and browser-isolated two-mount updates. Follow-ups remain: source-facing owner diagnostics, exported-controller uniqueness beyond bindings, and general module public-state write barriers.
- **C5 follow-up slice (2026-12-24):** added source-facing bind-route owner labels (`module '<specifier>'::<original>` for compiler-private keys; component mount keys unchanged) through `pipeline::bind_route_label`, threaded resolver module metadata through codegen to `resolve_bind_routes` and the no-writer build diagnostic. Defined `export txn` as the explicit controller annotation and enforced at most one exported controller per non-exported module state at module resolution, independent of root `b-bind`; exported state remains an explicit shared cell. Added resolver controls, a bind-route diagnostic test, and an end-to-end no-`b-bind` controller-conflict build check. The general module public-state write barrier remains deliberately deferred as a breaking rule change.
- **Final reconciled promotion gate (2026-12-24):** after PE-2/PE-3 stabilization and the C4/C5 integration landed on compiler `main` `a03f6ae51`, rebuilt release `brievc` (SHA-256 `fbb9ba3a1d7a2dc3f73be0d124d484b2973163b41f0f327aa3f3d3ebd7d6f8dc`) passed the complete upgrade gate against migrated AssemBLOCK baseline `2c4c7506`: check 129.1 s, build 602.6 s, full Chromium smoke 408.7 s. Evidence is in `/home/randozart/briev-evidence/final-promotion-gate-20261224-run/logs/`. This supersedes the earlier candidate `5716a55a1` promotion run and closes the C2 dependency.

## Results and evidence (interim)

- **C0/C1 — done, commit `483b92498` (`Fix interpreter scaling for list-heavy test suites`).** The >50-minute stall was interpreter execution, not compile time: `tests/academy-store.bv` compiled in roughly 2–3 seconds, then repeated owned-`Vec` and binding-map clones dominated the reference interpreter. Product/Sum payloads now use copy-on-write `Rc<Vec<Value>>`; indexed field/reflection paths borrow live places; call frames and closure capture are dependency-scoped; pattern arms stop cloning the full binding map. Verification: `cargo test --release --lib interpreter::` 205 passed (2 ignored), `interpreter_indexed_product` + `unit_test_blocks` 12/12, `cargo check --release --all-targets`, `cargo fmt --check`, and `git diff --check` passed. A 1,000-row/100-round scan completed in 0.222 s after timing out at 20 s on the old binary; a 414-row migration-like scan completed in 0.290 s after timing out at 15 s. Under a temporary diagnostic build with only the unfinished division-proof check bypassed, the full `tests/academy-store.bv` suite passed 5/5 in 51.570 s at ~413 MiB RSS; no bypass was committed.
- **C2 — done, commit `54f1a7b71` (`Add AssemBLOCK compiler upgrade gate`).** Added `scripts/verify_compiler_upgrade.py`, guides/tests (8/8 controls), honest passed/failed/unavailable reporting, and clean `git archive` baselines. End-to-end with the validated Dec 22 compiler against unchanged AssemBLOCK `75fcd13`: check passed in 138.0 s, build passed in 617.3 s, and full Chromium smoke passed in 428.6 s. The current candidate compiler still rejects unchanged AssemBLOCK because the separate integer-division proof migration is unfinished; promotion remains blocked until that migration lands or the false positive is fixed.
- **C3 — done, commit `094cda70a` (`Fix b-each iterable case and reject invalid loops`).** Preserves iterable identifier case while matching directive names case-insensitively; unresolved/non-iterable iterables now raise `SRBV009`/`SRBV012` instead of silently rendering empty. Verification: 4,588 library tests passed, 12/12 `b_each_` tests passed, `rbv_camel_iterable_each` passed with bundled/split and Playwright browser assertions, and spec/iterable architecture docs were updated.
- **C4 — substantially done, closure in progress.** `60d0fc396` fixed item-scoped `b-class`/`b-show` comparison/conjunction/negation defects (`view_compiler::tests` 58/58, `web_generator::tests` 37/37, new Chromium regression and #303–#305 regression passed, quick gate passed). Re-probes confirmed #327, #331, #333, string triggers, nested siblings, grouped string `match`, and reactive `foreach` were already fixed; `7395d292f` added a hosted-machine #332 regression passed in Chromium. Permanent closing regressions for grouped string `match` and reactive `foreach` are the remaining C4 work.
- **CSS prerequisite — done, commit `9a56fb3d7` (`Wire imported CSS assets into RBV output`).** Discovered while starting AssemBLOCK R1: imported `.css` assets resolved but were dropped from emitted output. Imported CSS is now deduplicated by module origin, emitted before inline CSS, and covered for bundled/split builds.
- **Integration:** compiler `main` contains the merged work above. `cargo fmt --check`, imported-stylesheet, `b_each_`, `rbv_css_import`, and `rbv_camel_iterable_each` focused integration checks passed after merging.
- **Remaining:** C4 permanent closing regressions; C5 scoped reactive state design/implementation; division-proof migration/promotion gate and full AssemBLOCK `tests/academy-store.bv` run under the promoted compiler.

- **2026-12-24 — compiler promotion gate passed on migrated baseline.**
  Candidate main `5716a55a1` (binary SHA-256 `35132d6e...e2b65b28`) passed the
  complete upgrade gate against AssemBLOCK `2c4c7506` after the division-proof
  migration: check 134.1 s, build 625.8 s, full Chromium smoke 442.9 s. The
  gate default baseline now pins `2c4c7506`; this supersedes the earlier
  blocked C2 promotion note.

## Change history

- 2026-12-24T12:41:37+01:00 — Plan created before implementation.
- 2026-12-24T12:41:37+01:00 — Expanded into ordered compiler work packages C0–C5 with baselines, guardrails, acceptance tests, dependencies, and rollback criteria.
- 2026-12-24 — Recorded interim results for C0–C4, CSS prerequisite, integration verification, and remaining C5/proof-migration work.
- 2026-12-24T16:24:00+01:00 — Recorded C0–C4 landing/re-probe outcomes and C5 first-slice design/enforcement status.
- 2026-12-24 — Recorded C5 controller-uniqueness and owner-aware diagnostic follow-up implementation and tests.
- 2026-12-24T18:58:00+01:00 — Final reconciled candidate `a03f6ae51` passed the full upgrade gate against migrated AssemBLOCK.
