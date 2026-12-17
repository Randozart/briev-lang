# Reactor trace and stall diagnostics (#278)

- **Created:** 2026-12-17T20:08:27+01:00 (Europe/Amsterdam)
- **Issue:** #278 — Tooling: reactor tracing and stall diagnostics
- **Related plan:** [next native stability batch](2026-12-17-104750-next-native-stability-batch.md)
- **Baseline:** `origin/main` at `558a511f3` in `/tmp/briev-278`

## Purpose

Make native reactor stalls diagnosable without editing source or reading emitted
IR: `brievc run` and `brievc test` gain compile-time opt-in reactor tracing and
stall snapshots on stderr.

## Scope

Add three CLI flags, propagated to native LLVM codegen only:

- `--trace-reactor`: one stderr line per reactive node per tick, including the
  tick, node name, whether the node dispatched, and the values of identifiers
  relevant to its pre/postcondition and body state access.
- `--reactor-stall-ms=N`: after N ms without any node firing, dump the latest
  tick/view of every node (tick, node, dispatch status, operands, worker), then
  continue.
- `--reactor-stall-abort`: with `--reactor-stall-ms`, exit non-zero after the
  dump. Without a stall threshold this flag is a CLI error.

Both diagnostics go to stderr and are inert when omitted: default emitted IR,
the tick loop, runtime link inputs, and exit status must remain unchanged.

## Approach

1. Parse and validate the flags in `parse_build_args` and `parse_test_args`;
   carry them through `BuildOptions` into `CompilerContext`.
2. Compile/link a separate `lib/runtime/briev_reactor_trace.c` only for opted-in
   native builds. The runtime owns the tick counter, line formatting/truncation,
   per-node last records, monotonic stall timing, and optional abort. Keeping it
   out of `briev_rt.c` keeps default link inputs unchanged.
3. Emit trace calls only when requested:
   - `emit_reactor_named` for per-worker ticks; snapshot operands after guard
     sampling and before any body fires.
   - `emit_ordered_guard_sampler` for ordered threaded guards, before release;
     workers must not reload raced operands after release.
   - `emit_ssa_main` for the direct SSA path.
   - `emit_async_body` for the async-phase path.
   - Disable trace-hostile fusion/folding shortcuts in traced builds so every
     authored reactive node retains one observable dispatch per tick; default
     builds keep all existing strategies unchanged.
4. Operand capture loads scalar state fields directly (GEP+load, no expression
   re-evaluation/side effects), resolves constants/triggers where available,
   and reports non-traceable contract identifiers as `<unavailable>` instead of
   omitting them silently. Identifiers from pre/postconditions plus scalar
   body-referenced state are included so the cited counter and sibling-guard
   hangs are visible without IR inspection.
5. `brievc test` must pass the flags to its build and forward the child's
   captured stderr when tracing is enabled; goldens still compare stdout only.

## Alternatives considered

- **Runtime flags in the binary:** rejected — checking flags/clock in the tick
  loop would change the default loop and violate zero-cost-when-absent.
- **Helpers in `briev_rt.c`:** workable, but changes default link/runtime inputs;
  a separate C unit compiled only for opted-in builds is cleaner.
- **Only pre/postcondition identifiers:** rejected — misses body operands such
  as the completion counter and sibling `when` guard state that caused the two
  hangs motivating the issue.

## Contracts and documentation

Update CLI usage text and the architecture/CLI documentation that lists native
reactor diagnostics. No Briev language surface or default codegen contract
changes; `--trace-reactor`/stall flags are compiler tooling only.

## Verification

- `cargo build` (no new warnings) and `cargo fmt --check` on touched files.
- Focused Rust tests:
  - default `--llvm` emission contains no trace symbols/strings and exercises
    the unchanged path;
  - traced native program emits per-tick node lines with operand values on
    stderr while stdout remains byte-identical;
  - ordered/pinned multi-worker reactor traces guards and worker attribution;
  - `brievc test --trace-reactor` preserves a golden stdout check and surfaces
    stderr;
  - stall threshold dumps node/worker/operand state and continues; with
    `--reactor-stall-abort` exits non-zero;
  - CLI rejection for invalid stall ms / abort without stall ms / unsupported
    backend.
- Repository per-commit checks: `bash scripts/gate.sh quick` plus the targeted
  compiler conformance sweep; `praetor validate` for changed source directories.
- Baseline/falsification: compare emitted `.ll` without flags before and after
  and require no diff; verify default-linked binary does not reference trace
  helpers. A traced run must show at least one line for every reactive node and
  a synthetic never-firing reactor must produce the stall dump at the threshold.

## Results (2026-12-17, Europe/Amsterdam)

Implemented the opt-in tracing path end to end:

- `brievc run` / `brievc build` / `brievc test` accept
  `--trace-reactor`, `--reactor-stall-ms=N` (also `--reactor-stall-ms N`), and
  `--reactor-stall-abort`; invalid combinations are rejected at the CLI.
- `BuildOptions` carries the three settings into `LlvmBackend`. The backend
  interns per-node trace strings only for opted-in builds and emits a tick
  trace on every reactor dispatch path: direct SSA, sequential/parallel
  reactors, ordered pre-release worker guard sampling, and async bodies.
- Traced builds suppress precomputation, counter folding, fusion, internal
  folds, multi-folds, and enum folding so every authored reactive node retains
  one observable decision per tick. The strategy's lightweight-async choice is
  preserved: the parallel reactor now traces its own dispatch rather than
  forcing async programs onto a different execution plan.
- `lib/runtime/briev_reactor_trace.c` is compiled and linked as a separate
  object only when tracing or stall diagnostics are active. It maintains the
  tick counter, thread-safe stderr line output, per-node snapshots, a detached
  stall monitor with monotonic timing, one dump per stall episode, and optional
  nonzero abort. It distinguishes an idle scheduler from a reactor tick with a
  fired node in flight.
- Contract identifiers are reported with scalar state/constant values;
  non-scalar or otherwise untraceable contract operands are shown as
  `<unavailable>` instead of omitted. Signed vs unsigned integer rendering is
  derived from `CastingGraph` protocol membership, so narrow `UInt*` fields
  print their unsigned values rather than sign-extended negatives.
- `brievc test` forwards captured child stderr when tracing/stall flags are
  requested while leaving stdout golden comparison unchanged.

### Verification evidence

- `cargo check -p briev-compiler --all-targets --message-format=short` — pass.
- `cargo test -p briev-compiler --test reactor_trace` — 10/10 pass, covering:
  basic per-node/operand trace; default IR no-op; ordered pre-release guard
  sampling; idle continuation and abort; a worker entering a blocking node and
  not completing (reported as `reactor stall: worker=...`); `brievc run` and
  `brievc test` stderr forwarding; invalid CLI diagnostics; unsigned formatting;
  parallel async reactor trace.
- `cargo test -p briev-compiler --test thread_pin --test tier2_test_runner --test cli_args_test` — 9 + 4 + 28 pass.
- `cc -std=c11 -Wall -Wextra -Werror -c lib/runtime/briev_reactor_trace.c` — pass.
- Default IR differential against the pre-change compiler binary
  (`target/stability-next-20261217/release/brievc`, `--llvm` without trace
  flags): byte-identical for a two-node sequential program, a pinned
  multi-worker program, and a runtime-bound async program. Default-linked
  binaries contain zero `briev_reactor_trace` symbols; opted-in binaries
  contain them.
- `bash scripts/gate.sh quick` (with writable HOME/cache and z3 on PATH):
  194/198 integration tests passed; the four failures
  (`daily_use_smoke::{socket_loopback,server_loop,unix_socket_loopback,tier1_corpus}`)
  are localhost/socketpair tests blocked by the sandbox network policy. Reran
  `socket_loopback_golden_output` + `unix_socket_loopback_golden_output`,
  `server_loop_golden_output`, and `tier1_corpus_compiles_links_and_runs`
  outside the network-restricted sandbox: all passed, including 159 tier1
  program fixtures.
- `cargo test -p briev-compiler --lib -- --skip conformance_sweep` — 4285
  passed, 0 failed, 2 ignored.
- `cargo nextest run -p briev-compiler --lib -E 'test(~conformance_sweep)'
  --no-tests fail` — 1 passed (162s).
- `praetor validate --warn --target src/backend/llvm`: no findings in the new
  `src/backend/llvm/reactor_trace.rs` (existing baseline findings elsewhere in
  the tree were unchanged). `praetor validate --warn --target src` and
  `src/backend/spirv` likewise report only pre-existing findings.
- `git diff --check` — clean.

### Final merged qualification (2026-12-17T23:00+01:00)

Merged current main (including #301) at `61984b3a9` with the #278 feature commit
`fb96d4f32`. The runtime now has a detached monotonic stall monitor that
distinguishes an idle scheduler from a reactor tick with a fired node in flight;
a blocking worker-node test covers the latter. Focused tests pass
(`reactor_trace` 10/10; `parallel_iteration` 7; `thread_pin` 9;
`tier2_test_runner` 4; `width_literal_ratchet` 3; `cli_args_test` 28). The
escalated quick gate passed 4574/4574, the conformance sweep passed, and the
full workspace gate passed 5114/5114 with 21 skipped.

### Observed baseline defect (outside #278)

During traced-fixture smoke checks, `tests/tier1/float16_roundtrip` exposed a
pre-existing difference between the folded default compiler and the SSA loop:
the default fold prints `1500` (dropping the `h` store that `fin` reads, because
transition-graph liveness does not propagate reads through `Print#` calls),
while the non-folded SSA path prints `15015` (the intended `150` and `15` from
the fixture comment). The existing `.golden` and
`daily_use_smoke::float16_stores_narrow_instead_of_aliasing` currently pin
`1500`. This is not caused by tracing; tracing only exposes the unoptimized
semantics by design. It should be tracked separately as a liveness/fold bug
rather than patched inside the diagnostic feature.
