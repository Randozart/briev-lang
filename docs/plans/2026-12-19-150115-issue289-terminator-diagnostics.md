---
schema: "codex-work-plan/v1"
created_at: "2026-12-19T15:01:15+01:00"
timezone: "Europe/Amsterdam"
status: "completed"
baseline_commit: "f14bb854932574f8d1969e0d39b06989692f95d0"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-19-115739-learn-briev-playground-architecture.md", "docs/plans/2026-12-19-145500-issue289-implementation-wave.md"]
---

# issue289-terminator-diagnostics

## Purpose

Fix shared .bv EOF terminator source locations and add compiler parity fixtures for .bv/.f.bv greeting and blank-line behavior.

## Approach and alternatives

Centralize EOF span construction on Parser and route EOF fallback spans through it, preserve layout's preformatted semicolon diagnostic, and drive the real brievc binary from temporary self-contained fixtures.

- Could special-case playground diagnostics or patch recover_top_level_error alone; rejected because both leave other EOF paths at 0:0 and hide the shared frontend defect.

## Scope and documentation

Production edits only under src/parser/, src/layout/, and src/lexer/; focused parser/layout unit tests; new integration parity tests under tests/; no pipeline, interpreter, kernel, or UI edits.

## Verification

- Run focused parser/layout and new parity integration tests, cargo fmt --check for touched Rust, cargo build, and feasible quick checks; capture exact before/after diagnostics for .bv missing semicolon, .f.bv forbidden semicolon, greeting byte parity, and println!(); single newline.

## Results and evidence

Shared source-position calculation: `src/lexer.rs::source_position` computes
1-based line/character columns with UTF-8 boundary clamping; `Parser::eof_span`,
`Parser::current_span`, `Parser::make_span`, and `.f` layout spans consume it.

Diagnostics before → after:

- `.bv` `println!("Hello World")` without final `;`:
  - before: `line 1: expected Semicolon, found end of file at 0:0`
  - after: `line 1: expected Semicolon, found end of file at 1:24`
- `.bv` multiline missing final `;` (`let x: Int = 1;\nprintln!("x")`):
  - after: `line 2: expected Semicolon, found end of file at 2:14`
- `.f.bv` `println!("Hello World");`: preserved exactly
  `formatted-source error: invalid expression: semicolon terminators (';') are forbidden in formatted (.f) sources; delimit blocks with indentation instead at 1:24`.

Verification evidence:

- `cargo test --offline --locked -p briev-compiler --lib source_location_tests`:
  3 passed.
- `cargo test --offline --locked -p briev-compiler --lib forbidden_semicolon`:
  2 passed.
- `cargo test --offline --locked -p briev-compiler --lib source_position_counts_characters_and_eof`:
  1 passed.
- `cargo test --offline --locked --test issue289_terminator_parity`: 4 passed
  (greeting byte parity, single-newline empty print, diagnostics, corrected rerun).
- `bash scripts/gate.sh quick`: pass, 4687/4687 tests; manifest
  `target/gate-results/20261219T143432Z-b222bc862e3f/manifest.json`; log copied
  to `/tmp/briev-289-diag-gate-quick.log`.
- `cargo nextest run --offline --locked -p briev-compiler --lib -E 'test(~conformance_sweep)' --no-tests fail`:
  1 passed (`conformance_sweep_every_active_source_parses_and_checks`), 4399
  skipped; log at `/tmp/briev-289-diag-conformance.log`.
- `cargo fmt --all -- --check` passed.

Contracts/docs: no grammar or architecture contract changed, so no
`docs/architecture/` update was required. Cross-slice note: kernel/diagnostic
adapter should consume the shared parser/layout location result; this slice
does not edit `src/pipeline.rs`, the interpreter, the kernel crate, or UI
assets.

## Change history

- 2026-12-19T15:01:15+01:00 — Plan created before implementation.

## Baseline

- Baseline commit: `f14bb854932574f8d1969e0d39b06989692f95d0`.
- `.bv` `println!("Hello World")` without final semicolon: `line 1: expected Semicolon, found end of file at 0:0`.
- `.f.bv` `println!("Hello World");`: `formatted-source error: invalid expression: semicolon terminators (';') are forbidden in formatted (.f) sources; delimit blocks with indentation instead at 1:24`.
- Baseline compiled greeting output is `Hello World\n` for both formats; `println!();` emits exactly `\n`.

## Documentation maintenance

- Add rationale and provenance comments beside the shared EOF-span helper in
  `src/parser/helpers.rs`, stating when/why/how to undo the source-location
  fallback.
- Preserve existing parser/layout commentary; no grammar or architecture
  contract changes, so no `docs/architecture/` update is required unless the
  diagnostic shape changes beyond the existing line/column contract.

- 2026-12-19T15:50:52+01:00 — Implemented shared source-position origin, fixed .bv EOF spans, preserved .f.bv 1:24 diagnostic, and added parser/layout/real-compiler parity tests. Quick gate 4687/4687, conformance sweep 1/1, fmt clean.
