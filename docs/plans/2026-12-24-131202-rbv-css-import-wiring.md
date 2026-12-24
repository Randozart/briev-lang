---
schema: "codex-work-plan/v1"
created_at: "2026-12-24T13:12:02+01:00"
timezone: "Europe/Amsterdam"
status: "completed"
baseline_commit: "34d11132bdeb16c78791cba1a877996bd52388b4"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-24-124137-rbv-test-scaling-and-view-fixes.md"]
---

# rbv-css-import-wiring

## Purpose

Make existing .css imports emit stylesheet output so RBV applications can externalize inline CSS without losing cascade or add a new language feature.

## Approach and alternatives

Extract resolved TopLevel::Stylesheet items after import resolution and append them before any inline RBV style into PreprocessedSource.style_css, removing stylesheet pseudo-items before type checking; cover raw extraction and built bundled/split output.

Concrete behavior: stylesheet provenance ids identify resolved physical modules, so aliases and diamond imports contribute once at the first import site while distinct CSS files with identical bytes both remain. CSS loading now uses the resolver's canonical physical-file cache as well as its exact-specifier cache, so `theme.css` and `./theme.css` share one origin. The extraction removes matching entries from `items` and `resolver.item_origins` in lockstep, appends inline `<style>` content last, and returns an internal error on a provenance desync instead of emitting partially indexed CSS. Existing bundling and split writers consume the same `PreprocessedSource.style_css` path; no backend-specific CSS source is added.

- Leave stylesheet imports as inert resolved items and keep an inline style block, rejected because it cannot satisfy CSS asset reuse or split builds. Teach the backend a second CSS source path, rejected because BuildOptions.style_css already owns bundled/split output.

## Scope and documentation

Compiler import pipeline, focused unit/integration tests, and the related AssemBLOCK R1 externalization dependency; no selection semantics, CSS processing, or unrelated RBV lowering.

## Verification

- Run focused cargo tests for imported CSS extraction and output, then build the AssemBLOCK worktree with the candidate binary using both bundled and split modes and compare CSS bytes/order and smoke behavior.

## Results and evidence

- `src/import_resolver.rs`: `load_css_import` now resolves CSS paths to canonical physical identity before reading, reuses an already-loaded module's items/origins on alias and diamond hits, and records the canonical identity for later imports.
- `src/pipeline.rs`: `take_imported_stylesheets` removes resolved `TopLevel::Stylesheet` items before resolved-stage plugins and type checking, removes the parallel `item_origins` entries in lockstep, de-duplicates by resolved module origin in first-import order, appends inline `<style>` content last, and errors on a provenance desync. `prepare_frontend` stores the combined CSS in `PreprocessedSource.style_css`.
- `tests/rbv_css_import.rs`: end-to-end `.rbv` fixture imports `theme.css`, `override.css`, and `./theme.css`, then checks bundled HTML and `--split` CSS/HTML: first-import order, inline-last precedence, one copy of the aliased theme, one link, and no inline style in split mode. Existing build output consumed the same CSS path in both modes.
- `docs/architecture/features/rendered-briev-wasm.md`: documents imported CSS order, dedupe-by-module semantics, and bundle/split behavior.
- Checks:
  - `cargo test --lib stylesheet -- --nocapture` — 3/3 pipeline tests passed.
  - `cargo test --lib test_css_alias_imports_share_one_module_origin -- --nocapture` — 1/1 resolver regression passed.
  - `cargo test --test rbv_css_import -- --nocapture` — 1/1 end-to-end bundle/split regression passed.
  - `bash scripts/gate.sh quick` — pass, 4921/4921 selected, 5 excluded; manifest `target/gate-results/20261224T124453Z-47eba3a6be65/manifest.json`; `benchmarks/RUNS.md` record appended.
  - `cargo nextest run -p briev-compiler --lib -E 'test(~conformance_sweep)' --no-tests fail` — 1 passed, 4591 skipped, confirming the quick-gate-excluded conformance sweep.
  - `cargo build` — success; emitted warnings are pre-existing baseline warnings, with no new warning from the changed files.
  - `cargo fmt --check` and `git diff --check` — passed.
  - `praetor validate --warn` — full `src` and scoped temp-copy runs exit 1 on the repository's existing diagnostics; no diagnostics were reported for the new/changed helper functions or touched line regions. No exception or config change was made.

## Change history

- 2026-12-24T13:12:02+01:00 — Plan created before implementation.
- 2026-12-24T13:55:00+01:00 — Implemented canonical CSS caching, stylesheet extraction/dedupe, split/bundle regression, and documentation; focused tests, quick gate, and conformance sweep passed.
