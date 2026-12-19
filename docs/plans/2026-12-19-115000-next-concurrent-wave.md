---
schema: "codex-work-plan/v1"
created_at: "2026-12-19T11:50:00+01:00"
timezone: "Europe/Amsterdam"
status: "complete"
baseline_commit: "05931c764b47ff82b07a1c5bd8a5edceda2758c2"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-18-091703-briev-infer-blocker-leg.md", "docs/plans/2026-12-18-103807-gpu-byte-ports-and-resident-sessions.md"]
---

# next concurrent wave

## Purpose

Run the next independent Briev workstreams concurrently using three DeepSeek
4.1 Flash workers in isolated worktrees, with local Kintsugi reserved for
bounded tool-free review and the root agent owning review, validation,
merging and issue transitions.

Baseline: clean `main` at `05931c764b47ff82b07a1c5bd8a5edceda2758c2`.
Open work at planning time: PR #311, issues #280/#287 and #289.

## Workstreams

### A. PR #311 — native test executable cache

Owner: DeepSeek worker A. Sole owner of `src/compile.rs`,
`src/import_resolver.rs`, `src/test_runner.rs`, `src/test_cache.rs`,
`src/main.rs` and `tests/tier2_test_runner.rs` during this wave.

- Rebase/integrate the contributor branch on current `main`, preserving
  authorship and intent.
- Resolve overlap with later import-resolution and compiler changes.
- Verify cache invalidation for source/import/config/environment/compiler/
  executable/linker-library changes, damaged outputs, compile-fail fixtures
  and same-stem serialization.
- Keep execution, timeout, stdout/golden checks and interpreter blocks live.
- Run focused tests, quick gate, a cold/warm fixture measurement, and record
  the exact result. Do not push directly to `main`.

### B. #280/#287 — GPU prepared-session qualification and closeout

Owner: DeepSeek worker B. Files: generated ABV accessors, prepared-session
runtime/SPIR-V shims, GPU docs and `tests/abv_runner_parity.rs`; do not touch
worker A's files.

- Audit current `main` against #280 acceptance criteria: seed-once arrays,
  repeated `execute` without array HtoD, re-armed counted work, per-launch
  timing, and absence of a hardcoded `gpu.` accessor.
- Confirm the ways generated accessors preserve the import alias and ordinary
  Briev method surface.
- If a host-side gap exists, implement the narrow fix and tests. If the only
  remaining gap is a hardware-qualified run, record the exact command and
  leave #280 open for owner evidence instead of inventing device results.
- Prepare the #287 roadmap closeout when #280 is actually complete.

### C. #289 — Learn Briev sandboxed playground architecture spike

Owner: DeepSeek worker C. Design/investigation only; write a dated plan under
`docs/plans/`, no production edits until reviewed.

- Inventory existing browser-capable compiler/WASM/interpreter surfaces and
  recommend the path that reuses compiler semantics without an ad hoc language
  implementation.
- Define capability denial for compile, macro expansion and execution; time,
  memory and output bounds; Stop/Reset recovery; two independent embeds;
  lazy loading; no-JavaScript fallback; and text-only output.
- Produce concrete implementation slices and verification gates, including
  browser/accessibility/security checks.

## Local Kintsugi review

Use the local Officina slot sequentially for bounded, tool-free adversarial
reviews: PR #311 cache invalidation and the #289 sandbox threat model. Local
Kintsugi does not get shell access or production edits.

## Ownership, merge order and verification

- Root creates the worktrees, owns decomposition, reviews, runs authoritative
  checks, merges and updates issues. Workers commit on their own branches and
  never push directly to `main`.
- Do not let two workers touch the same compiler/runtime files.
- Merge PR #311 first once validated if it is clean, because it reduces later
  test cycles; #280/#287 is independent; #289 implementation waits for the
  architecture plan review.
- Each worker must preserve existing formatting, run its focused checks, and
  record actual outcomes separately from unrun/device-dependent checks.
- Root must run the applicable quick gate, complementary conformance sweep,
  full gate for shared compiler changes, formatting checks and Praetor on
  changed source directories before pushing.

## Change history

- 2026-12-19T11:50:00+01:00 — Plan created before launching workers.

## Results and evidence (2026-12-19T13:45:00+01:00)

### Workstream A — PR #311 native test cache

- Merged into `main` at `5143dc025` (`Merge PR #311: cache native brievc
  test executables`). Contributor commit `f136e7fa4` preserves Otto
  Westerlund's authorship. Integration commits: `15b583209` (plan),
  `790c17230` (cache-invalidation hardening), `3ae7f2a1d` (compile-time
  environment reads).
- Added `src/test_cache.rs` and focused coverage in
  `tests/tier2_test_runner.rs`. Cache reuse is gated on compiler, source,
  resolved modules/DBriev/bad files/target-board tables, config/runtime
  resources, registries, build arguments, relevant child environment,
  compile-time env constants, missing higher-priority candidates, working
  directory, manifest/lockfile, symlink-safe directory trees, executable
  content/permissions and GNU ld verbose trace inputs (including linker
  scripts and nested archives).
- Verified: tier-2 test-runner suite 11 passed; focused resolver tests 2
  passed; `cargo build` passed; `cargo fmt --all -- --check` passed;
  changed-source Praetor showed no diagnostic in the new cache module or
  `env_plugin` change and ran below baseline (26 vs 28).
- Residual documented boundaries from the worker: external toolchain binaries
  and C headers are not content-hashed (delete the fixture directory after
  toolchain/header changes); macro `--allow-read` external dependencies are
  not compiler-reported; build inputs are latched at completion rather than
  as an atomic snapshot. The gate-generated `benchmarks/RUNS.md` row was
  excluded from the merge.

### Workstream B — #280/#287 GPU prepared-session qualification

- No host-side code gap found on current main. `abv_seed` uploads once;
  repeated `abv_execute` resets initial scalars and re-arms without array
  HtoD. Named upload/read operations use exact lengths; generated accessors
  are ordinary Briev object methods under the import alias and do not
  hardcode `gpu`. `ClockMonotonicNs#()` around `gpu.execute(session)` is the
  explicit wall-time surface. Close/re-prepare and expired-session checks are
  present.
- Verification: `cargo test --test abv_runner_parity` 26 passed, 11 ignored
  (device/linker-gated); `cargo build --bin brievc` passed; a non-`gpu` import
  alias probe (prepare/upload/execute/read/close/re-prepare) built and
  typechecked.
- #280 remains open for hardware-qualified current-main evidence because this
  host has no Vulkan ICD or CUDA device. Required device run:
  `BRIEV_ABV_TRACE_WAITS=1 cargo test --test abv_runner_parity
  prepared_reuse_reseeds_once_and_rearms_one_hundred_launches -- --ignored
  --nocapture` (plus Vulkan/CUDA lane runs), confirming 100 kernel
  invocations for 100 executions, one initial array projection upload, no
  array HtoD between launches, matching outputs and wall-time scaling. #287
  stays open until #280 closes.

### Workstream C — #289 Learn Briev playground architecture spike

- Design plan landed via fast-forward `082ff6f35`:
  `docs/plans/2026-12-19-115739-learn-briev-playground-architecture.md`.
- Recommendation: sandboxed reference-interpreter kernel compiled to
  `wasm32-unknown-unknown` inside a fresh Web Worker per run, with zero WASM
  host imports, deny-all capabilities, finite macro budget, bounded text
  output, lazy loading and no-JS `<pre><code>` fallback. It reuses the
  compiler's lexer/parser/typechecker/AST and interpreter semantics rather
  than adding a second language implementation.
- Repo evidence recorded: compiler crate is not currently
  wasm32-unknown-unknown-buildable (`getrandom`/host dependency blockers);
  webstack output is an AOT app, not a source evaluator; `.bv` missing-
  semicolon diagnostics currently report column `0:0` and must be fixed
  before claiming terminator source locations; no Chromium/Playwright is
  available here, so browser gates remain unrun.
- Owner decisions still required before implementation: approve Option B;
  identify the docs host/CSP/asset contract; freeze the milestone-1 language
  subset; confirm resource-limit defaults; decide worker-only vs optional
  opaque-origin iframe hardening; choose invalid-UTF-8 output policy; set
  asset/cold-start budgets.

### Delegation and review notes

- Three DeepSeek 4.1 Flash workers ran in isolated worktrees and were removed
  after merge; the root ran final integrated validation.
- Local Kintsugi reviewed the PR #311 cache design; its suggestion to remove
  linker tracing was rejected because cache hits must detect changed external
  link inputs without linking, while the actionable environment, symlink and
  missing-candidate concerns were already covered by tests/hardening.
- The first local Kintsugi #289 review exceeded its completion limit; a
  concise retry returned trap/fuel/fallback concerns. Trap-to-status mapping
  and escaped no-JS fallback remain explicit implementation checks in the
  #289 plan slices.

### Final integrated validation

- `bash scripts/gate.sh quick`: pass, 4681/4681 selected tests (3 excluded),
  manifest `target/gate-results/20261219T121115Z-134df727f24c/manifest.json`.
- Complementary conformance sweep: 1 passed, 4393 skipped (224s).
- `bash scripts/gate.sh full`: pass, 5275/5275 tests passed (1 slow), 22 skipped
  (808s).
- `cargo fmt --all -- --check`, `git diff --check` and
  `praetor validate --warn --target tests`: pass.

## Change history

- 2026-12-19T13:45:00+01:00 — Wave complete; PR #311 merged, #289 architecture
  plan landed, #280/#287 audited and left open for hardware qualification;
  scratch worktrees and task files removed.
