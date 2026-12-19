---
schema: "codex-work-plan/v1"
created_at: "2026-12-19T11:50:00+01:00"
timezone: "Europe/Amsterdam"
status: "in_progress"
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
