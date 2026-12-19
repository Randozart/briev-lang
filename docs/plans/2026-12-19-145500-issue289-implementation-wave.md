---
schema: "codex-work-plan/v1"
created_at: "2026-12-19T14:55:00+01:00"
timezone: "Europe/Amsterdam"
status: "in_progress"
baseline_commit: "710cd23432efc3e889e66191a0d458ca19cf6bb4"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-19-115739-learn-briev-playground-architecture.md", "docs/plans/2026-12-19-115000-next-concurrent-wave.md"]
---

# issue 289 implementation wave

## Purpose

Begin implementation of the approved Learn Briev sandboxed playground
architecture as three concurrent, isolated DeepSeek worker streams, with the
root agent owning integration and authoritative verification. #280 remains
open pending hardware-qualified GPU evidence and is outside this wave.

## Approved owner decisions

- **Engine:** Option B — sandboxed reference-interpreter kernel compiled to
  `wasm32-unknown-unknown`, instantiated in a fresh Web Worker per Run, with
  zero WASM host imports.
- **Milestone-1 subset:** pure one-shot scripts with built-in
  `print!`/`println!` and only the minimal `defn`/callable `txn`/entry
  constructs needed for parity and the unbounded-stop fixture. No imports,
  stdlib/prelude, FFI, host macros, user `$!` macros, raw memory intrinsics,
  or DOM/reactive features.
- **Bounds:** 2,000 ms wall timeout, 200,000 deterministic fuel steps,
  32 MiB WASM memory, 64 KiB input and output caps, 1,000 call depth. Values
  are internal contract and may be measured/tuned before publication.
- **Deployment assumption:** static same-origin Learn Briev host with
  documented asset base path and CSP (`worker-src`, `wasm-unsafe-eval` where
  needed). Worker + zero-import kernel is the first milestone; an
  opaque-origin iframe is optional defense-in-depth.
- **Output:** text only via `textContent`; strict UTF-8 at the boundary with
  safe rendering and an explicit notice on invalid input.

## Workstreams and write ownership

### A. Kernel seam and no-OS WASM build

Owner: DeepSeek worker A.

Scope: new browser-oriented kernel crate/feature and narrow shared seams for
explicit built-in plugin allowlist, `DenyAll` capability host, output sink,
finite macro budget, deterministic fuel/depth hooks, no-OS dependency graph,
and a `wasm32-unknown-unknown` build with zero WASM imports. Define the
bounded `run(request) -> result` bridge used by the worker. Preserve native
compiler behavior behind the host implementation.

Do not edit `src/parser/` or `src/layout/` (worker B owns terminator
diagnostics). Do not edit static controller assets (worker C owns them).

### B. Terminator diagnostics and shared parity fixtures

Owner: DeepSeek worker B.

Scope: fix the `.bv` missing-semicolon EOF line/column (`0:0`) and preserve
`.f.bv` forbidden-semicolon location `1:24`. Add shared fixtures for `.bv`,
`.f.bv`, `println!("Hello World")`, multiline/multi-argument output, and
`println!();` blank-line behavior, plus regression tests. Keep production edits
under `src/parser/`, `src/layout/`, and `src/lexer/` if needed; do not edit
`src/pipeline.rs` or interpreter/kernel files. Report any cross-slice adapter
need to root.

### C. Embed controller, worker protocol and progressive enhancement

Owner: DeepSeek worker C.

Scope: new static browser assets (controller/worker/protocol) implementing the
approved contract: authored `<briev-playground>` fallback `<pre><code>`,
instance-local accessible Run/Stop/Reset/output/diagnostics regions, lazy
kernel fetch on first Run, fresh worker per Run, text-only rendering,
failed-load recovery, and two-embed isolation. Provide core/Node tests and
browser test fixtures; real Chromium/Playwright qualification is required when
available and must be recorded as unrun here if absent.

Do not edit compiler Rust/parser/kernel files. Keep the worker message schema
explicit so worker A's kernel bridge can be matched during integration.

## Integration and verification

- Root creates isolated worktrees at baseline `710cd2343`, reviews each
  branch, resolves the kernel/controller bridge and any cross-slice seams,
  and runs authoritative gates.
- Workers commit on their own branches and never push or modify `main`.
- Required checks per changed area: focused tests; `cargo fmt --all -- --check`;
  `cargo build`; quick gate; complementary conformance sweep; full gate for
  shared compiler changes; `praetor validate --warn` on changed source
  directories; no-JS/lazy-load/accessibility/browser tests where available.
- Keep existing formatting and never weaken gates.

## Change history

- 2026-12-19T14:55:00+01:00 — Plan created after owner approval of the
  #289 engine, subset, bounds, deployment and output defaults; three worker
  worktrees to be created next.

- 2026-12-19T17:24:24+01:00 — Integrated the three #289 slices on `main`: UI controller/worker
  protocol (`f7157b9bc`), terminator diagnostics (`fb84e72e4`), and the
  no-OS WASM kernel (`314053bf1`) with their merges. Reconciled
  `playground/kernel-adapter.js` with the actual bridge v1 ABI: numeric
  protocol `1`, snake_case limit translation, little-endian length-framed
  UTF-8 JSON results, protocol/version validation, bounded pointer checks, and
  safe input/result deallocation. Extended `playground/protocol.js` with macro
  steps and all kernel statuses. Added real-ABI adapter tests, real-kernel Node
  smoke (`playground/tests/real-kernel.test.mjs`), and a real-kernel Chromium
  fixture in `browser-check.mjs`. Reconciled playground/kernel READMEs,
  Learn Briev docs, and added
  `docs/architecture/features/learn-briev-playground.md`. Also isolated the
  interpreter `Print#` unit test through `OutputSink` so test output cannot
  interleave with the quick-gate harness transcript.
- Verification so far: real-kernel Node smoke passed (greeting, compile error,
  denied import); strict-CSP Chromium check passed 71 checks / 58 requests
  with real-kernel qualification; kernel unit tests 21/21; WASM gate passed
  zero imports, bridge exports, 32 MiB maximum, clean dependency closure and
  all disproofs; `cargo fmt --all -- --check` and `git diff --check` clean.
  Quick/full gates and remote reconciliation remain before closure.
