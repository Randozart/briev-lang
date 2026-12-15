---
schema: "codex-work-plan/v1"
created_at: "2026-12-15T19:22:38+01:00"
timezone: "Europe/Amsterdam"
status: "completed"
baseline_commit: "8f4f574b5b30cfffe3ab8f4fd36648eceeb9d6c7"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-15-115943-hir-authority-and-native-stability.md", "docs/plans/2026-12-15-165012-checked-hir-handoff.md"]
---

# shared-frontend-preparation

## Purpose

Run one frontend preparation sequence from source through the Typed boundary for build, check and test, while preserving entry-specific resolver, ABV, target and test policies.

## Approach and alternatives

Add pipeline::prepare_frontend and small FrontendConfig/PreparedFrontend types. Move the module-config pass and BEAST snapshot helpers into the library, and perform lockfile handling, preprocessing, parse, Parsed/Resolved stages, import resolution, syntax expansion and Typed boundary in one place. Preserve BEAST ordering and build-only root captures in the returned data; pass each entry's existing ISR-mechanism inference and package resolution mode explicitly. Keep post-Typed acceptance gates in their current entry points.

- A smaller prepare_core without module config or snapshots would leave entry points duplicating ordering around the core and preserve the check/test module-config divergence. A callback observer for BEAST would be more generic but adds a wider abstraction for one caller.

The build-only bad-GPU-target guard stays as one boolean in FrontendConfig and
runs at its original pre-import point; moving it to a post-preparation adapter
would change which error wins when a project also has a bad import. Module
config runs in the shared path for every entry point so check and test cannot
accept a module that build rejects.

## Scope and documentation

src/pipeline.rs, src/compile.rs, src/target.rs if required, tests/plugin_pipeline.rs and focused pipeline/entrypoint tests. Update docs/architecture/ir-layers-and-naming.md and docs/architecture/agent-reference.md where the shared frontend contract is described.

## Verification

- Compare build, check and test acceptance and diagnostics on module-config, lifecycle, Typed plugin, package/import and ABV fixtures. Preserve BEAST snapshot filenames/ordering, diff snapshot, user_txns/own_decl_names timing, pre_macro capture, and lockfile behavior. Run focused plugin/pipeline/hold tests, quick gate, complementary conformance, locked build, Praetor and LLVM determinism; verify IR parity for a representative native fixture.

## Results and evidence

`pipeline::prepare_frontend` now owns the complete source-to-Typed sequence.
`FrontendConfig` carries only package mode, ABV compiler, ISR inference and
the build-only bad-GPU guard; `PreparedFrontend` returns the AST, universe,
plugin manager, resolver, preprocessed source, post-PreLex source, diff
baseline and pre-import root facts. Build, check and test call this helper and
no longer duplicate the stage sequence. Module-config enforcement and BEAST
snapshot helpers live in `pipeline.rs`; Parse/Resolve/TypeCheck snapshots
bracket the same plugin stages as before, with no file I/O unless requested.

The module-config parity test proves build, check and test all reject the same
`warn: deny` module with an `irr` node. The emitted-artifact test proves Parse
Before/After snapshots are still produced. The existing plugin-pipeline,
accelerator-runner and HIR suites continue to exercise entry ordering.

Verification on the final working tree:

- `cargo check --locked --offline --all-targets`: passed.
- Focused tests (`plugin_pipeline`, `emitted_artifacts`, `abv_runner_parity`,
  `hold_law`): 46 passed, 0 failed, 9 hardware-dependent ignored.
- `bash scripts/gate.sh quick`: 4,506 passed, 0 failed.
- Complementary conformance sweep: 1 passed, 4,243 skipped by the filter.
- `cargo build --locked --offline`: passed.
- Praetor: `src` 2,126 warnings (one below the 2,127 baseline) with no
  diagnostic in the new shared-frontend methods after splitting
  `prepare_frontend`; `tests` 0 warnings.
- `benchmarks/ll_determinism_check.sh --quick`: all 5 fixtures byte-identical.
- `benchmarks/hir_emit_ab.sh --quick`: all 4 fixtures AST/HIR byte-identical.
- Local VITRIOL review (`Lapis Occultus`, `Kintsugi-27B-12G.gguf`): no
  concrete regression found. Its only substantive residual note was that
  direct `compile_to_typed` consumers now enforce module config; that is the
  intended parity fix recorded above.

Final evidence location: `/tmp/briev-shared-frontend.CeRhY3`.

## Change history

- 2026-12-15T19:22:38+01:00 — Plan created before implementation.
- 2026-12-15T19:59:00+01:00 — Shared preparation, parity tests, refactor
  under Praetor's 100-line limit, final gates and local review recorded;
  marked completed.
