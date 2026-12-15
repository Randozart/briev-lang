---
schema: "codex-work-plan/v1"
created_at: "2026-12-15T16:50:12+01:00"
timezone: "Europe/Amsterdam"
status: "active"
baseline_commit: "81e079ab6ddcffb6ff9df31cf39cc1de8ba7a317"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-15-115943-hir-authority-and-native-stability.md"]
---

# checked-hir-handoff

## Purpose

Build the final native HIR once through one checked constructor and pass that exact semantic program to backend analysis.

## Approach and alternatives

Centralize checked HIR construction (lower, reject frontend gaps, annotate types, verify structure and typed invariants). Construct it immediately before backend analysis from the final AST revision, pass it into AnalysisResults instead of re-lowering, and validate the same constructor on check and test entry points. Keep Typed diagnostics as an explicit Typed-revision snapshot because late AST transformations produce a new revision.

- Keeping the types and invariants inside every ad-hoc lowering duplicated the
  contract and allowed check/test to skip HIR validation. Returning a Typed HIR
  from the Typed boundary and reusing it after late AST mutations was rejected:
  layout optimization, web component expansion and late plugin stages can all
  rewrite the AST, so a final revision must be rebuilt rather than reused.

## Scope and documentation

`src/hir/lower.rs`, `src/hir/mod.rs`, `src/backend/mod.rs`, `src/compile.rs`,
`src/pipeline.rs`, `src/test_engine.rs`, `src/target.rs`,
`tests/plugin_pipeline.rs`, `tests/hir_verify_negatives.rs`, `config/targets.dbvl`,
`docs/architecture/ir-layers-and-naming.md`, `docs/architecture/agent-reference.md`
and `BUGS.md`.

## Verification

- Run focused HIR negatives and plugin pipeline tests, quick gate, complementary conformance, locked build, Praetor, LLVM determinism and AST/HIR parity. Prove a mismatched prebuilt HIR is rejected in debug analysis, and confirm final build/test/check acceptance and IR remain identical.
- Final evidence location: `/tmp/briev-checked-hir.bFTsuM`.

## Results and evidence

`hir::lower_checked_typed` now lowers, rejects unresolved frontend nodes,
annotates expression types and cast paths, and verifies structural and typed
invariants. Build constructs one checked HIR after its final AST mutation and
passes it to `backend::analyze_program_with_hir`; check and `briev test`
validate their final typed revisions through the same constructor.

In debug builds, `analyze_program_with_hir` re-lowers the current AST and
panics if the supplied HIR differs. A unit test mutates a prebuilt callable
name to prove that rejection, while a matching control confirms acceptance.
The plugin pipeline test edits a definition at Normalized and observes `41`
in the emitted body, proving the final HIR is built after late AST mutations.

`compile_to_typed_checked` returns a `CheckedProgram { items, universe, hir }`
for the test/VM-style entrypoint while `compile_to_typed` preserves its
existing tuple API. Check-mode HIR validation exposed an unexpanded
`println!` in `examples/gpu/saxpy.abv`: the `.abv` frontend omitted the
`print` plugin. Enabling print expansion for `.abv` keeps the same checked-HIR
contract on accelerator sources and fixes default builds of that fixture.
The frozen targets-TOML parity golden follows the intentional plugin-list
change.

The final gate manifest, logs, determinism/parity output and Praetor baseline
comparison are stored under `/tmp/briev-checked-hir.bFTsuM`.

## Change history

- 2026-12-15T16:50:12+01:00 — Plan created before implementation.
