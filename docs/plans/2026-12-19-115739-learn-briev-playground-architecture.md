---
schema: "codex-work-plan/v1"
created_at: "2026-12-19T11:57:39+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "4eb9bb2ad9490e46d25dad2ae3e095a62c279b51"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-16-093604-open-issue-roadmap.md", "docs/plans/2026-12-16-093816-open-issue-execution.md", "docs/plans/2026-12-18-181431-issue269-rbv-markdown.md", "docs/plans/2026-12-19-115000-next-concurrent-wave.md"]
---

# Learn Briev sandboxed playground — architecture and security design (#289)

**Design-only spike.** This record chooses an execution boundary, a security
model, and gated implementation slices for embedding an editable, sandboxed
Briev playground in Learn Briev documentation pages. No production source is
changed by this plan. Stacked slices below are proposed work, not landed
claims.

## Purpose

Let a reader edit a small Briev program in a documentation page, run it
browser-locally, stop it, reset it to authored source, and read bounded text
output and source-located diagnostics. The page must remain useful without
JavaScript, isolate each embed from page data and host capabilities, and keep
the language semantics shared with the compiler/interpreter rather than
introducing a second Briev implementation.

Acceptance surface from issue #289 and the [open-issue execution
plan](2026-12-16-093816-open-issue-execution.md):

- two independent embeds on one page;
- accessible Run, Stop, and Reset; output and diagnostics; Reset restores
  authored source;
- `.bv` and formatted `.f.bv` greetings agree with `brievc`, including an
  empty `println!();` blank line;
- source location for an incorrect terminator;
- execution tooling lazy-loads;
- the page is usable without JavaScript or when runtime loading fails;
- compilation/execution and macro expansion have deny-by-default access to
  network, filesystem, process, and foreign calls;
- time, memory, and output are bounded; output is text only;
- stopping an unbounded example and then running a valid one works without a
  page reload, without disturbing another embed;
- supported subset, limitations, and security model are documented.

## Scope and non-goals

In scope: the browser execution kernel, its host contract, the embed
controller/DOM isolation, resource and capability policy, diagnostics,
progressive enhancement/no-JS behavior, verification fixtures, and
documentation.

Not in scope for the first milestone: adding Briev syntax or a new language
keyword; browser-local LLVM/WASM code generation of arbitrary Briev; reactive
DOM apps or GPU targets in the playground; persistence, sharing, or URL-encoded
programs; replacing the build-time `.rbv`/webstack output path; changing
`b-markdown` (#269); arbitrary third-party plugin loading.

## Findings and repository evidence

Investigation at baseline `4eb9bb2ad9490e46d25dad2ae3e095a62c279b51` found no
existing browser-capable compiler or general-purpose source evaluator.

### Existing surfaces

| Surface | What exists today | Why it is not the playground engine |
| --- | --- | --- |
| `brievc` native/LLVM compiler | `src/compile.rs`, `src/backend/llvm/`; full parser, typechecker, HIR, LLVM IR, native linking | Runs as a native host process; the driver invokes external `opt`, `llc`, `wasm-ld`, reads `lib/` and `plugins/`, and writes files. A browser cannot invoke those tools or read the repo tree. |
| Webstack output | `BackendKind::Webstack` emits `wasm32-unknown-wasi` IR and a generated JS DOM shim (`src/compile.rs::compile_wasm`, `src/glue/web_generator.rs`, `lib/glue/web/*.js`). A tiny probe produced `web.wasm` (13,476 bytes) and `web.ll` (148,772 bytes). | This is an ahead-of-time application bundle (`__web_boot`, `state_layout`, `__web_flush_state`, DOM bindings), not an API that accepts edited source and returns output/diagnostics. Its generated modules also expect the page DOM host. |
| Interpreter | `src/interpreter/` is the reference semantics for language behavior and is used by regression tests; it evaluates AST values in a `VirtualHeap` and supports callable `defn`/`txn`, macros, and built-ins. | It is embedded in `briev-compiler`, not exposed as a browser kernel. It prints with Rust `print!` (`src/interpreter/eval.rs::eval_print_macro`), contains direct `std::env`/`std::process`/network/filesystem intrinsic paths (`src/interpreter/intrinsics.rs`), and stores registry/generation state in `thread_local!` globals. It must not be linked or invoked unchanged in an untrusted browser boundary. |
| Frontend/plugin pipeline | `src/pipeline.rs` parses and typechecks through plugins; `build_plugin_manager` registers built-ins (`print`, `env`, `entry`, `inline_frgn`, `script`) and discovers system plugins from `plugins/` on disk. `src/plugin/print_plugin.rs` expands `println!`/`print!` to `Print#`; `src/plugin/script_plugin.rs` synthesizes a one-shot script entry. `--no-std` disables the prelude family; a probe confirmed `println!` checks under `--no-std`. | Current construction depends on filesystem plugin discovery/resources. A browser kernel needs an explicit bundled allowlist, no host plugin loading, and a finite sandbox. |
| Macro sandbox | `src/macros/eval.rs::Sandbox` gates `FileRead$`, `FileWrite$`, `ShellCmd$`, `SysQuery$`, and `HttpFetch$`; all flags can be false. | `Sandbox::consume` treats `budget == 0` as unlimited; plugin discovery and `EnvPlugin` are outside that macro sandbox. The playground must set a positive budget, deny all host capabilities, and disable `EnvPlugin`/filesystem plugins rather than rely on defaults. |
| Docs/Learn Briev | Lessons are Markdown with fenced code blocks (`learn-briev/*.md`, examples under `learn-briev/examples/`). There is no docs-site generator or existing embed loader in this repository. | Integration needs an external docs-build owner or a documented HTML embed convention; plain `<pre><code>` is the no-JS fallback. |

### Probe evidence (read-only, 2026-12-19)

Commands were run against the baseline release compiler, writing only under
`/tmp/issue289-probe`:

- `cargo check --offline --locked --target wasm32-unknown-unknown --lib`
  (with `CARGO_TARGET_DIR=/tmp/issue289-wasm-probe`) **failed** in
  `getrandom 0.2.17`: `wasm*-unknown-unknown` needs the `js` feature, followed
  by an unresolved `imp` module. The compiler library is not currently
  wasm32-unknown-unknown-buildable.
- `brievc build hello.f.bv` for `println!("Hello World")` succeeded and the
  binary wrote `Hello World\n`.
- `brievc build hello.bv` for `println!("Hello World");` succeeded and wrote
  `Hello World\n`.
- `brievc build blank.bv` for `println!();` succeeded and its binary wrote one
  byte, `\n`.
- `brievc check hello.f.bv --no-std`, `hello.bv --no-std`, and `blank.bv
  --no-std` all returned `OK`, so the minimal print/script surface does not
  require the stdlib prelude.
- Incorrect terminator diagnostics are asymmetric today:
  - `.f.bv` with `println!("Hello World");` fails with `formatted-source
    error: invalid expression: semicolon terminators (';') are forbidden in
    formatted (.f) sources; delimit blocks with indentation instead at 1:24`.
  - `.bv` with `println!("Hello World")` fails with `line 1: expected
    Semicolon, found end of file at 0:0` (the line is present, but the column
    is `0:0`).
- `brievc build web.bv --backend webstack` for `println!("Hi");` succeeded and
  emitted `web.wasm`/`web.ll`; it is an AOT artifact, not a REPL surface.
- Environment availability: `rustc 1.94.1`, `node v22.23.2`, `llc`/`wasm-ld`
  LLVM 23.1.5, and `wasm32-unknown-unknown` are installed. No `chromium`,
  `playwright`, or `wasm32-wasip1` target was found in `PATH`/the installed
  rustup targets. Real-browser gates are therefore unrun until a browser is
  made available; Node probes are not browser qualification.
- The existing cross-target baseline (`config/cross-target-baseline.toml`)
  records `wasm32-unknown-wasi = 1` (a remaining `physreg_roundtrip` case) and
  `aarch64-unknown-linux-gnu = 0`; the webstack emitter is gated independently.
  The playground should not depend on brittle WASM codegen behavior for a
  teaching execution path.

## Options and tradeoffs

| Option | Semantics and diagnostics | Security and bounds | Cost / fit |
| --- | --- | --- | --- |
| **A. Browser-local compiler in WASM** (full frontend + codegen) | Highest parity in principle: parse, typecheck, compile, then run generated WASM. Needs an in-browser emitter; current `brievc` shells out to `opt`/`llc`/`wasm-ld` and reads host files. | Large native dependency closure must be stripped; generated arbitrary modules and FFI imports need their own sandbox; resource limits are harder to bound across compile and execute. | Large upfront port: make the compiler build for wasm32, embed LLVM/wasm toolchain or rewrite codegen, virtualize resources/plugins, then design codegen safety. Not a first milestone. |
| **B. Sandboxed reference interpreter compiled to WASM (recommended)** | Reuses the compiler's own lexer/layout/parser/typechecker/AST and interpreter semantics (Golden Rule 5: interpreter is reference). `.bv`/`.f.bv` and built-in `println!` expansion can match `brievc` with shared fixtures. | Smallest custom surface: no codegen or dynamic modules. Can expose **zero** WASM imports; interpreter host operations are routed through an explicit deny-all capability interface; fresh worker per run gives hard stop. | Moderate refactor: isolate a no-OS kernel crate/feature, add output/fuel/capability seams, and extend diagnostics. Best fit for a teaching playground and bounded execution. |
| **C. Existing webstack/AOT surface or precompiled examples** | Correct compiled behavior for fixed examples, but no arbitrary edited source. It produces a DOM application with `state_layout`/flush hooks, not a `source -> output/diagnostics` call. | Generated app expects DOM/browser host APIs and compiled artifacts; it cannot be treated as a general untrusted evaluator without a separate policy. | Useful for publishing precompiled demos, not for the editable playground criterion. Would need a compiler service or precompiled sample list to become interactive. |
| **D. Server-side compile/run** | Easy CLI parity. | Violates browser-local execution; uploads user source; introduces a network service and server sandbox/security obligation. | Rejected by the issue direction and static-offline goal. |

Recommended: **Option B**, with Option A retained as a future performance path
only if a real browser compiler exists. The playground is a teaching surface,
not a replacement for `brievc` compilation.

## Recommended design

### 1. Kernel boundary contract

A new browser-oriented execution kernel (proposed workspace crate
`briev-playground-kernel`, or an equivalently isolated feature-gated library
target) accepts only data:

```text
run(request) -> result
request = {
  source: bytes (UTF-8, capped),
  format: Bv | FBv,
  limits: { fuel_steps, max_output_bytes, max_input_bytes, ... }
}
result = {
  stdout: text bytes (capped),
  diagnostics: [{ severity, message, line?, column? }],
  status: Completed | Denied | FuelExhausted | OutputTruncated |
          MemoryLimit | RuntimeError
}
```

- The kernel uses the same frontend and reference semantics as the compiler:
  `briev-verify`/compiler AST, `lex_for_path` + `layout_process` for `.f.bv`,
  the parser, typechecker, macro/plugin expansion, and `src/interpreter`.
  It must not implement a reduced Briev grammar or a second format-string
  parser. Use `PrintPlugin::checked_format` expansion so `println!()` and
  multiple arguments behave identically to `brievc`.
- Format is explicit (`Bv` or `FBv`) from the embed's authored attribute; do
  not guess formatted mode from punctuation. This mirrors `brievc`'s
  extension routing without inventing a new Briev delimiter or syntax.
- The first-milestone library has **no prelude/stdlib** (as probed with
  `--no-std`): `println!` is a built-in macro, not a stdlib import. Imports,
  stdlib files, plugin discovery, foreign bindings, and user macros are not
  enabled in the initial subset. The kernel must reject them explicitly with
  a user-facing diagnostic, never attempt a host lookup.
- The kernel is a single-threaded WASM module instantiated in a Web Worker.
  It receives source bytes only through its host bridge and returns text,
  diagnostics, and a status. No DOM objects, `Window`, `Document`, URLs,
  cookies, storage, or page callbacks cross the boundary.

### 2. Reusing compiler code without inheriting host access

The current `briev-compiler` crate cannot be linked into a browser kernel as
is (see the `getrandom` probe and its driver dependencies). The prerequisite
refactor should make host access an explicit seam rather than duplicate code:

- **Frontend policy seam:** build a plugin manager from an explicit list of
  built-in plugins (`print` and `script`; only add `entry` if a qualified
  fixture needs it) instead of calling `discover_system_plugins` and loading
  `plugins/` from disk. System prelude plugins are disabled in milestone 1.
- **Capabilities seam:** route every host intrinsic (environment, files,
  process, network, sysquery, foreign calls) through a capability interface.
  The playground kernel supplies `DenyAll`; the native compiler supplies its
  existing host implementation. Disable `EnvPlugin` and foreign binding
  resolution before user source reaches the interpreter. `Macro` expansion
  runs in the same deny-all sandbox with a finite positive budget; user `$!`
  macros remain unsupported in milestone 1.
- **Output seam:** replace interpreter `print!`/`Print#` calls with an
  output-sink interface. The native implementation writes stdout; the
  playground writes UTF-8 text into a bounded buffer and reports truncation.
  `println!();` must emit exactly one newline through that sink.
- **Resource seam:** add a deterministic step/fuel check at statement,
  expression, and call boundaries and a call-depth guard. The host worker
  also enforces a wall-clock timeout. The kernel must not call OS clocks.
- **Resource provider:** the kernel has no filesystem resource root. Any
  future stdlib bundle must be embedded or passed as a validated, read-only
  asset; it is not part of the first milestone.
- Build the kernel with `wasm32-unknown-unknown` (the installed target) or a
  documented browser-compatible target, with a dependency set that excludes
  OS/process/network crates. The browser artifact is not a `.rbv` webstack
  application and must not use `src/backend/llvm` codegen.

### 3. Security and isolation model

Threat: untrusted or broken user source, including macro expansion, attempts
to read page data or invoke host capabilities, or to consume unbounded CPU,
memory, or output. The trusted surface is the static embed controller and
site code; the untrusted surface is user source inside the kernel.

| Boundary | Rule | Enforcement / test |
| --- | --- | --- |
| Page ↔ embed | Each embed reads only its own authored fallback source and explicit format/limit attributes. No URL/query/localStorage/cookie reads; no page object passed. | Per-element controller, unique local IDs, no globals; two-embed test; code inspection. |
| Embed ↔ worker | Dedicated Worker per active run; messages are structured copies of strings/numbers only; no `SharedArrayBuffer` or shared memory. Worker has no DOM access. | Source/result schema validation; interleaving test with two embeds; Stop terminates only that worker. |
| Worker ↔ kernel | The WASM kernel imports **zero host functions** (no WASI, no network/fs/process imports). Only bounded linear memory and a `run` entry point. Host supplies source/limits via memory and reads bounded result. | `wasm-objdump`/parser import-section gate with a positive floor; forced dummy-import disproof (Rule 27); wasm32 build gate. |
| Kernel ↔ capabilities | Only text output is observable. `ReadFile#`, `WriteFile#`, `HttpFetch#`, `ShellCmd#`, `SysCall#`, `EnvGet#`/`GetEnv*`, `Dl*`, `SysQuery#`, foreign calls/frgns, imports, and plugin loading are denied before execution or rejected by a `DenyAll` implementation. | Capability-denial fixtures that individually reach and fail their gate (no vacuous zero); no host imports in the module. |
| Macro expansion | `println!`/`print!` are pure built-in expansion. All host capability flags false; finite positive macro budget; no filesystem plugin discovery; user stage macros rejected in milestone 1. | Macro fixture using `$!` host I/O fails with the expected diagnostic; macro-budget fixture terminates; printed parity with `brievc`. |
| Output/DOM | Output is text; render with `textContent`, never HTML parsing/`innerHTML`. Escape/truncate at the byte cap. Invalid UTF-8 policy must be explicit. | Print `<img onerror=...>` as literal text; oversized-output fixture; DOM assertion that no element/inline handler is created. |
| Worker/process lifecycle | Stop/timeout calls `terminate()`; the next Run gets a fresh worker and fresh WASM instance, so thread-local interpreter registries cannot leak between runs. | Unlimited transaction fixture → Stop → valid fixture without reload; assert old worker is dead and new output is correct. |

The Worker boundary gives DOM isolation; the zero-import WASM kernel is the
capability boundary. A sandboxed opaque-origin iframe is an optional
defense-in-depth wrapper if the documentation host accepts untrusted
third-party pages or needs origin isolation from its own site; it is not
required for the trusted Learn Briev page if the kernel remains zero-import
and the controller never exposes host objects. Do not rely on JS `eval`, a
same-origin proxy, or an allowlist of URL schemes inside user source.

### 4. Resource bounds (proposed defaults; owner must confirm)

| Resource | Host/kernel mechanism | Proposed starting value |
| --- | --- | --- |
| Wall-clock time | Embed controller timer; on expiry terminate worker and report `Timed out` | 2,000 ms per Run |
| Deterministic steps | Kernel fuel injected at statement/expression/call boundaries; returns `FuelExhausted` | 200,000 steps (exact unit defined by tests) |
| Memory | WASM linear memory maximum; worker discarded on trap/OOM | 32 MiB |
| Output | Bounded UTF-8/growable buffer; append stops at cap and result reports truncation | 64 KiB |
| Input | Controller rejects oversized editor content before dispatch | 64 KiB source |
| Recursion/call depth | Kernel depth guard; host wall-clock backstop | 1,000 calls |

Limits are part of the embed's internal contract and tests, not tunables the
user source can change. A host timeout is a backstop for bugs in fuel
accounting; it does not replace deterministic fuel. Exact values should be
chosen after measuring cold start and mobile behavior, and documented in the
lesson/security note.

### 5. Stop, Reset, and fresh-run semantics

- **Run** validates source length and format, creates a fresh worker (or
  reuses only a worker proven quiescent; recommended first milestone: fresh
  worker per Run), posts the source and limits, and enables Stop/busy state.
  The controller refuses a second concurrent Run in the same embed.
- **Stop** immediately terminates the embed's worker, discards its result, and
  reports a text status such as `Stopped`. The page does not reload. The next
  Run creates a fresh worker, so an unbounded program cannot leave stale
  interpreter state or a page-blocking timer.
- **Reset** terminates any active worker, restores the editor value from the
  preserved authored source (the initial fallback text, not a last-run
  snapshot), clears output/diagnostics, resets status, and re-enables Run.
  Reset does not reload the page and does not touch other embeds.
- If the kernel fails to fetch, initialize, or trap, the embed reports a
  visible text error, discards the worker, keeps/restores readable fallback
  code and controls, and remains resettable.

### 6. Progressive enhancement, lazy loading, and accessibility

Proposed markup is a plain HTML element whose initial content is the authored
program; documentation can render it without JavaScript:

```html
<briev-playground format="bv">
  <pre><code>println!("Hello from Briev");</code></pre>
</briev-playground>

<briev-playground format="f.bv">
  <pre><code>println!("Hello World")</code></pre>
</briev-playground>
```

- **No JS:** the `<pre><code>` block is visible and readable; the page has no
  blank control shell and needs no JavaScript to read the example.
- **Enhancement:** a small embed controller upgrades the element by reading
  its light-DOM fallback text, creating a labeled `<textarea>`, native
  `Run`/`Stop`/`Reset` buttons, a text output `<pre>` (`role="status"` /
  `aria-live="polite"`), and a diagnostics region (`role="alert"` or status).
  The fallback remains accessible if loading or runtime initialization fails.
- **Lazy load:** no execution kernel, worker, or WASM is fetched on initial
  page load. The first Run activation dynamically loads the embed module if
  needed and starts the worker/kernel. (A small, CSP-friendly controller may
  be loaded with the page to create controls; it contains no compiler.)
  Optional idle prefetch is not enabled by default.
- **Accessibility:** native buttons and textarea; visible text labels;
  keyboard operation; visible focus; no keyboard trap; disabled/busy states
  represented in text (`aria-busy` plus status text); errors announced via a
  live region; output user-selectable; no auto-run and no auto-focus on page
  load. Avoid relying on color alone. Embed IDs are instance-local so two
  embeds cannot collapse labels or ARIA relationships.
- **Text-only:** all output and diagnostics are set via `textContent`, with
  no Markdown/HTML interpretation. Newlines and a single blank line from
  `println!();` are preserved.
- **Static/offline hosting:** assets are same-origin static files with
  relative paths; no runtime server, fetch API in user programs, or external
  CDN is required. The documentation host must allow same-origin module
  scripts, Workers, and WebAssembly instantiation (`script-src` with
  `'wasm-unsafe-eval'` where required by browser CSP, and `worker-src`).

### 7. Diagnostics and source locations

The kernel should return structured diagnostics when the existing frontend
provides spans, and a safe text fallback when it does not. The initial
guarantee is lexical/layout/parse source locations, especially terminator
errors:

- `.f.bv` with a forbidden semicolon already reports `1:24`; preserve that
  location and wording.
- `.bv` with a missing semicolon currently reports `line 1` but `0:0`; fix
  the end-of-input/EOF span path before the playground claims terminator
  source locations. Both CLI and kernel must show the same useful line and
  column.
- Existing type errors can be duplicate or lack spans (observed: `let x:
  Int = "no";` produced two identical `type mismatch` lines with no line
  number). Do not promise universal source-located type diagnostics in
  milestone 1; document the qualified diagnostic surface and extend it through
  the shared frontend, not a playground-only parser.

## Contracts, documentation, and commentary

No language grammar, delimiter, or `SPEC.md` semantic rule changes. The
playground is a host embedding and execution policy.

Documentation/commentary work in the implementation commits:

- Add `docs/architecture/features/learn-briev-playground.md` (or an equally
  discoverable sibling) as the authoritative boundary record: kernel contract,
  zero-import requirement, capability deny list, resource bounds, Stop/Reset
  lifecycle, no-JS fallback, lazy loading, text-only output, diagnostics
  scope, and supported subset/limitations.
- Link it from the [language decisions
  record](../architecture/language-decisions-2026-12-16.md) and the rendered
  RBV/WASM architecture note as a **separate** browser execution surface;
  explicitly state that `.rbv` webstack AOT output and `#269` `b-markdown`
  remain unchanged and usable independently.
- Update `learn-briev/` lessons and README with the embed markup, supported
  subset, security/limits note, and the static fallback guarantee. Keep code
  blocks readable when the embed script is absent.
- Document the documentation host's asset/CSP path and required permissions;
  if Learn Briev is rendered outside this repository, record its exact
  integration contract in the new architecture note.
- Preserve existing rationale comments while adding boundary comments; do not
  rewrite or delete historical decision text. Update `AGENTS.md` only if a
  durable project rule changes (not expected).

## Verification and gates

No browser claim is made by this design record. The following gates are
required for implementation; current environment gaps are recorded honestly.

### Probes completed for this spike

- Read-only source inventory and probe results above; `/tmp/issue289-probe`
  contains compiled fixtures and captured outputs (outside the repository).
- Plan front matter, links, and the intended `docs/plans/` commit path.

### Required implementation evidence

1. **Kernel build and import audit**
   - Build the kernel for `wasm32-unknown-unknown` offline/locked; assert a
     positive count of compiled modules and the `run` export.
   - Audit the WASM import section: assert exactly zero imported functions;
     include a disproof run that deliberately adds a dummy import and makes
     the gate fail for the right reason (not zero because nothing was
     inspected).
   - Assert the error path has no `std::fs`/`std::process`/network symbols in
     the kernel dependency closure; a denied fixture must reach the
     capability gate rather than fail due to a missing unrelated import.

2. **Compiler-semantics parity**
   - Fixtures for `.bv` greeting, `.f.bv` greeting, `println!();` blank line,
     multi-argument `println!`, and an invalid terminator in each format.
   - Run the same fixtures through `brievc` and the kernel; compare exact
     output bytes and required line/column fields. The `.bv` EOF column fix
     must be pinned in both CLI and kernel tests.
   - Verify `--no-std`/kernel subset behavior matches the documented subset;
     do not silently fall back to a different parser.

3. **Capability and macro denial**
   - Fixtures for filesystem/network/process/sysquery/env/syscall/foreign
     bindings/imports/user macros. Each must produce the documented denial or
     unsupported-feature diagnostic.
   - Macro budget exhaustion must terminate deterministically; `println!`
     expansion must still work. Assert that no host call occurred (zero
     imports plus test spies on the JS side where applicable).

4. **Resource bounds and recovery**
   - Output truncation at the cap with a visible marker; memory-heavy and
     fuel-exhausting fixtures fail inside limits; wall-clock timeout kills an
     unbounded fixture.
   - After Stop/timeout, Run a valid fixture without reload and verify the new
     worker is fresh and output is clean.
   - Reset after edits restores the authored source (not edited/last-run
     source), clears output/diagnostics, and leaves another embed unchanged.

5. **Browser, lazy-load, fallback, and accessibility**
   - Real Chromium/Playwright test (not Node-only): initial load has readable
     fallback and makes no kernel/worker request; first Run fetches/executes
     lazily; two embeds run/stop/reset independently; page controls still
     function.
   - Disable JavaScript: source `<pre><code>` remains visible and usable.
     Simulate failed script/WASM fetch/instantiation: visible text error and
     readable fallback remain; page does not become blank.
   - Keyboard-only operation of Run/Stop/Reset; accessible names, roles,
     live-region status, focus handling, and output-as-text checks; printing
     HTML-like text must not create DOM elements.
   - Record the environment and tool versions; if a browser is unavailable,
     mark the browser gate unrun rather than substituting a Node result.
   - Asset size and cold-start timing are measured and recorded before
     publishing any claim.

6. **Repository gates for code slices**
   - Run `bash scripts/gate.sh quick`, the complementary conformance command
     from `AGENTS.md`, `cargo build` with no new warnings, and `praetor
     validate --warn --target <changed dir>` for each changed source
     directory. Run `bash scripts/gate.sh full` before pushing shared-analysis
     changes. Update affected architecture docs in the same commit; never
     weaken gates or mark unavailable device/browser checks as passed.

## Implementation slices and ownership

Slices are disjoint write sets where practical; each lands with its tests and
docs, and no slice changes the `.rbv` compiler path.

| Slice | Owner / write scope | Deliverable | Gate / dependency |
| --- | --- | --- | --- |
| **0. Spike record** | this branch: `docs/plans/2026-12-19-115739-learn-briev-playground-architecture.md` only | This design and evidence record | Plan/diff/link check; commit only |
| **1. Kernel seam and capability interface** | new kernel workspace member plus narrow library seams in `src/pipeline.rs`, `src/plugin/`, `src/interpreter/`, `src/macros/eval.rs` (or shared extracted modules) | Explicit built-in plugin allowlist, `DenyAll` capability host, output sink, finite macro budget, fuel/depth hooks, no-OS dependency graph, wasm32-unknown-unknown kernel with zero imports | wasm32 build/import gate + forced-import disproof; native compiler tests remain green; quick gate; no production UI yet |
| **2. Terminator diagnostics and shared adapter** | `src/parser/`, `src/layout/`, `src/pipeline.rs`, new kernel diagnostic adapter and tests | `.bv` EOF line/column fixed; `.f.bv` semicolon location preserved; shared structured text/diagnostic result; parity fixtures against `brievc` | Depends on/coordinates with Slice 1 file seams; focused parser/pipeline tests; CLI parity; quick gate |
| **3. Embed controller and progressive-enhancement UI** | new static assets (for example `playground/embed.js`, `playground/worker.js`, scoped CSS), browser test fixtures; no compiler backend edits | `briev-playground` controller, two isolated embeds, lazy kernel fetch, no-JS fallback, failed-load recovery, accessible Run/Stop/Reset/output/diagnostics, text-only rendering | Depends on 1+2 protocol; Chromium tests; Node/core unit tests only as support |
| **4. Bounds, Stop, Reset, memory/time/output qualification** | controller + kernel limits/worker protocol (with Slice 1/3 owners) | Fuel/wall-clock/memory/input/output caps, fresh worker per Run, Stop/timeout recovery, Reset semantics, interleaved two-embed test, unbounded→valid fixture | Depends on 3; real-browser test; positive-floor disproofs for limits and timeout |
| **5. Learn Briev integration and documentation** | `learn-briev/` pages/README plus `docs/architecture/features/learn-briev-playground.md` and related links | Embedded `.bv` and `.f.bv` greeting lessons, `println!();` blank-line example, documented subset/limitations/security/CSP/asset path, no-JS note | Depends on 4; docs link/diff check, real-browser lesson smoke |

Future expansion (not first milestone): measured faster kernel reuse (must
prove reset clears all TLS/registry state), qualified stdlib bundle, richer
language subset, optional opaque-origin iframe hardening, and a browser-local
compiler path if one is ever built. Each requires the same deny-by-default,
bounds, parity, and browser gates; no new Briev keyword is proposed.

## Open owner decisions

1. **Engine choice sign-off:** approve Option B (reference interpreter kernel
   compiled to WASM with zero host imports) as the browser-local execution
   boundary, rather than investing in Option A/browser codegen. Recommended
   because no browser compiler exists and Option B preserves Rule 5 semantics.
2. **Documentation host and embed surface:** identify where Learn Briev pages
   are rendered/deployed (not present in this repo), whether raw HTML custom
   elements are allowed, the static asset base URL, and the CSP headers.
   Recommended: standalone `<briev-playground>` fallback markup with a
   same-origin lazy module/worker/kernel contract.
3. **Milestone-1 language subset:** confirm the exact allowlist. Recommended:
   pure one-shot scripts with built-in `println!`/`print!` plus the minimal
   `defn`/callable `txn`/entry constructs needed for the fixture suite and the
   unbounded Stop example; no imports, stdlib, prelude, FFI, host macros,
   user `$!` macros, raw memory intrinsics, or DOM/reactive features.
4. **Bound defaults:** approve initial wall-clock, fuel, memory, output, input,
   and recursion limits (proposed table above) after measuring cold start and
   mobile memory; state them in the learner security note.
5. **Hardening wrapper:** confirm whether the Worker + zero-import WASM kernel
   is sufficient origin isolation for the Learn Briev host, or whether an
   opaque-origin sandbox iframe is required. Recommended first milestone:
   Worker + zero-import kernel; iframe optional if the host embeds untrusted
   pages or requires stricter origin separation.
6. **UTF-8 invalid-output policy:** choose lossy replacement with a diagnostic,
   escaped bytes, or rejection. Recommended: encode/decode strictly at the
   boundary, render invalid bytes safely (no HTML) with an explicit notice.
7. **Performance/packaging budget:** set an asset-size and cold-start budget
   for the lazily fetched kernel/worker before publication; no performance
   claim is made here. Recommended to measure before choosing a cache/prefetch
   policy and keep idle prefetch off by default.

## Results and evidence

- Spike status: **design complete, implementation not started.** No production
  files changed; this plan is the only committed file.
- Baseline: `4eb9bb2ad9490e46d25dad2ae3e095a62c279b51`, branch
  `agent/issue-289-playground-spike`.
- Evidence probes recorded above; raw probe artifacts live under
  `/tmp/issue289-probe` and `/tmp/issue289-wasm-probe` on the investigation
  host and are intentionally not committed.
- Key failures to carry into implementation: compiler crate is not
  wasm32-unknown-unknown-buildable today (`getrandom` feature blocker); `.bv`
  missing-semicolon diagnostics lose the column (`0:0`); interpreter and
  plugin construction currently depend on stdout, environment/process/network
  intrinsics, thread-local globals, and filesystem plugin discovery.
- Open owner decisions above must be resolved before Slice 1/5; browser
  qualification is unrun until Chromium/Playwright is available.

## Change history

- 2026-12-19T11:57:39+01:00 — Plan created before implementation; read-only
  inventory and baseline probes recorded. No production code changes.
