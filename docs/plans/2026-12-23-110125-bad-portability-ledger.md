---
schema: "codex-work-plan/v1"
created_at: "2026-12-23T11:01:25+01:00"
timezone: "Europe/Amsterdam"
status: "completed"
baseline_commit: "28d6556d0b3874bda9c9b855344ee7cf333ee8fc"
supersedes: []
superseded_by: []
related: ["docs/architecture/bad-dialect.md", "docs/plans/2026-10-19-bad-assembly-plus.md", "docs/plans/2026-12-16-121033-bad-portable-selection.md"]
---

# bad-portability-ledger

## Purpose

Make the `.bad` portability contract inspectable from one generated, compiler-backed Portability Ledger: semantic intent, strict target lowerings, edge/default selection, register bindings, target capability gaps, allocator policy and declared canonicalisation rules. The ledger must come from the same config data the compiler uses, so the document cannot silently drift.

## Approach and alternatives

- Add `config/bad-portability.dbvl` for facts not already represented by `bad-isa.dbvl`/`bad-registers.dbvl`: per-op category + semantic contract + flag/width note, declared rewrite rules, global selection policy, and target backend/allocator evidence notes. The two existing registries stay the sole source for concrete lowerings and register mappings.
- Extend `src/backend/bad/registry.rs` with deterministic introspection (sorted op descriptors and lowerings, sorted register rows) and one `LoweringForm` classifier (`Reg`, `Imm`, `Materialized`) used by both the lowerer and the ledger. This makes immediate/register/scratch selection executable and reportable from one implementation. No output changes are permitted.
- Add `src/backend/bad/portability.rs` with a validated `PortabilityLedger` model and deterministic Markdown + JSON renderers. Validation requires every core op to have metadata, every metadata op to be core, every lowering target to have target metadata, and non-empty floors for ops, targets and register rows. JSON uses serde (already a dependency); Markdown is the human table.
- Add `brievc bad --portability [--target <triple>] [--format markdown|json]`. It needs no `.bad` input file; existing `brievc bad <file>` behavior remains untouched. Target filters by family (`x86_64`, `aarch64`, `riscv64`, `thumb`, `ptx`), and unknown format/target is a loud diagnostic.
- Commit a generated `docs/architecture/bad-portability-ledger.md` and add a doc-sync integration test that runs the same generator and compares the output. The doc header names the exact regeneration command; config changes without regenerating fail loudly.
- Update SPEC §20.1 and `docs/architecture/bad-dialect.md` with the normative ledger contract, strict default selection order, missing-row/unsupported error rule, and the boundary that downstream CPU assemblers do not optimize general code (PTX is ptxas-defined).
- Record canonicalisation intent separately from active behavior. `MUL` by a positive power of two is documented with exact eligibility conditions (low target-word result only, no high-half/flags observation, `1 <= k < word_bits`), but this slice does not enable an automatic rewrite or advertise an external optimizer. An external LLVM/GCC optimizer adapter requires a verified `.bad → IR` lowering and must not be advertised before that exists.
- Rejected alternatives: hand-maintained tables (drift against `bad-isa.dbvl`); making the ledger from Rust match arms (violates target/op data-in-config rules); doubling lowering data into the new config (duplicate truth); advertising `--optimizer=llvm` before any IR path exists (would be a stub).

## Scope and documentation

- Config/data: `config/bad-portability.dbvl`.
- Code: `src/backend/bad/registry.rs`, `src/backend/bad/lower.rs`, `src/backend/bad/portability.rs`, `src/backend/bad/mod.rs`, `src/main.rs`.
- Tests: unit coverage in the new module + `tests/bad_portability_cli.rs`; existing BAD regression suites must remain byte-compatible.
- Docs: `docs/architecture/bad-portability-ledger.md` (generated), `docs/architecture/bad-dialect.md`, `spec/SPEC.md` §20.1, `docs/plans/INDEX.md` pointer.
- Unrelated uncommitted integer-division-proof work in the checkout is preserved and excluded from commits; only intended files are staged.

## Verification

- `cargo build` with no new warnings in changed files.
- Focused BAD unit tests: all `bad-isa` ops and targets covered by metadata; every lowering form classifier matches; register rows include portable + width + FP bindings; Markdown and JSON include named rows; missing/extra metadata and malformed selection lines are rejected.
- CLI integration: `brievc bad --portability --format json` parses and asserts positive floors (>=90 ops, >=5 targets, >=70 register rows); target filter works; Markdown contains policy/rewrite sections and representative rows; unknown format/target fails; plain `brievc bad` output is unchanged.
- Generated-doc sync: `docs/architecture/bad-portability-ledger.md` exactly matches `brievc bad --portability`.
- Existing regression gate: `cargo test --lib backend::bad`, `bash scripts/gate.sh quick`, complementary library suite (`cargo nextest run -p briev-compiler --lib -E 'test(~conformance_sweep)' --no-tests fail` or documented cargo fallback), and `praetor validate --warn --target src/backend/bad` (plus `src` for `main.rs`); no output change in strict lowering.
- No benchmark claim: this slice adds documentation/query and centralizes an existing selection decision without changing emitted code or introducing an optimizer pass; benchmarks remain required before a future optimization default or adapter.

## Results and evidence

Implemented:
- `config/bad-portability.dbvl` carries the 94-op semantic metadata, five target policy rows, strict selection policy, inactive `mul` power-of-two rewrite intent, and known `div`/`mod` caveats.
- `src/backend/bad/portability.rs` validates coverage (core ops, targets, register rows), builds deterministic Markdown and JSON, and supports target-family filtering. Six unit tests cover coverage, shared `LoweringForm::select` parity, representative shl/mul/div/mod/sextb/sexth/f2/sp/arg rows, filtering, malformed metadata, and deterministic output.
- `LoweringForm::select` in `registry.rs` is now the single selection decision shared by `lower.rs` and the Ledger; strict emission is unchanged (raw golden passes).
- CLI: `brievc bad --portability [--target <triple>] [--format markdown|json]`, with no `.bad` file required and loud unknown format/target/input diagnostics.
- Generated `docs/architecture/bad-portability-ledger.md` (707 lines) with a doc-sync test; SPEC §20.1, `docs/architecture/bad-dialect.md`, and `docs/plans/INDEX.md` updated.

Verification:
- `cargo build --lib` and `cargo build` succeed; no new warnings from changed code.
- `cargo test --lib backend::bad`: 172 passed.
- `cargo test --test bad_raw_golden --test bad_portability_cli --test bad_portability_doc_sync`: 7 passed (1 golden, 5 CLI, 1 doc sync).
- `bash scripts/gate.sh quick`: 226 tests run, 222 passed; the 4 failures were loopback/socket tests in `daily_use_smoke` blocked by the network-restricted sandbox. All four passed when rerun outside the sandbox (2/2 socket loopback, 3/3 remaining). The gate's library suite passed.
- `cargo fmt --check`: no diffs in changed files (pre-existing unformatted unrelated files remain).
- `praetor validate --warn --target src/backend/bad`: the portability module has only inherent nested-loop O(n²) hints for table generation/rendering; no new contract/complexity diagnostics beyond those. Pre-existing diagnostics in neighbouring BAD files remain.

No benchmark claim: this slice centralizes an existing selection decision and adds inspection/docs only; no lowering output or optimizer default changed.

Concurrent integer-division-proof commits (`7b82bb94e`, `05a056546`) landed on `main` during this slice; they are not part of this ledger commit.

## Change history

- 2026-12-23T11:01:25+01:00 — Plan created before implementation.

- 2026-12-23T14:17:56+01:00 — Implemented and verified the compiler-backed .bad Portability Ledger; strict lowering unchanged; gate socket failures were sandbox-only and passed outside the sandbox.
