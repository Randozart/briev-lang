# Learn Briev browser playground (#289)

**Status:** Implemented milestone 1 (2026-12-19)
**Scope:** Static browser embed for small one-shot Briev programs.
**Not the same surface as:** Rendered Briev (`.rbv`) webstack output or
[`b-markdown`](#build-time-markdown-269). Those remain unchanged and usable
independently.

## Purpose and boundary

The Learn Briev playground runs short Briev examples in the learner's browser
without a server-side compiler or a native toolchain. It is a sandboxed
reference-interpreter surface, not an AOT webstack backend and not a new
execution target for general applications.

The boundary is deliberately narrow:

- No language grammar, delimiter, storage, or layout rule changes. The kernel
  consumes the same lexer, formatted-layout pass, parser, typechecker, built-in
  plugin expansion, and reference interpreter as the native compiler.
- The kernel runs with zero WebAssembly imports and rejects host capabilities,
  imports, stdlib discovery, FFI, user macros, raw memory intrinsics, and
  reactive/DOM forms before execution.
- The embed is static same-origin assets. User source never receives page DOM
  objects, URLs, cookies, storage, or host callbacks.
- Output is text only. Every dynamic string is assigned with `textContent`.

## Components and data flow

| Layer | Location | Responsibility |
| --- | --- | --- |
| Embed controller | `playground/embed.js` | Progressive enhancement of `<briev-playground>`; per-instance editor, buttons, status, output, and diagnostics; fresh Worker per Run; Stop/Reset/timeout lifecycle. |
| Controller/worker protocol | `playground/protocol.js`, `playground/session.js` | Validate formats, source size, limits, statuses, results, Unicode, and worker message envelopes; keep controller status vocabulary explicit. |
| Per-Run Worker | `playground/worker.js`, `playground/worker-core.js` | Fetch and instantiate the kernel with `{}` imports, verify zero imports, enforce host bounds, cap output, terminate with the Run. |
| Kernel adapter | `playground/kernel-adapter.js` | Translate UI camelCase limits to the kernel's snake_case wire limits, pass source bytes through linear memory, validate pointers/frames, and deallocate buffers. |
| WASM kernel | `crates/briev-playground-kernel` | Reuse the shared frontend and interpreter under a deny-all host, deterministic resource bounds, explicit built-in plugin allowlist, and zero WASM imports. |

A Run serializes source, explicit format (`bv` or `f.bv`), and bounded limits
into the Worker, which encodes a bridge request and calls
`briev_kernel_run`. The kernel returns a length-prefixed UTF-8 JSON result.
The Worker normalizes the result and returns one message; the controller
renders text and terminates the Worker.

## Kernel bridge contract

The authoritative Rust and WASM contract is
[`crates/briev-playground-kernel/README.md`](../../../crates/briev-playground-kernel/README.md).
The integration summary:

- Exports: `memory`, `briev_kernel_protocol_version` (`1`),
  `briev_kernel_alloc`, `briev_kernel_dealloc`, `briev_kernel_run`.
- Request JSON: numeric `protocol: 1`, `source`, `format`, and snake_case
  `limits`.
- Result buffer: little-endian `u32` byte length `N`, then `N` bytes of UTF-8
  JSON: `{"protocol":1,"status":...,"stdout":...,"diagnostics":[...]}`.
- The Worker rejects any module with imports and instantiates with an empty
  import object. Missing required exports or a protocol-version mismatch are
  integration errors and fail loudly.
- The adapter validates every pointer and length range against current linear
  memory. It deallocates the input buffer and a safely framed result buffer;
  deallocation failures never mask the run result.

The controller/worker protocol is a separate string protocol,
`briev-playground/1`. Do not conflate it with the numeric kernel bridge
protocol. The Worker owns the translation between them.

## Security and capability boundary

The browser boundary has three isolation layers:

1. **Page to Worker:** every Run gets a fresh module Worker; Stop, timeout, and
   Reset call `terminate()`. No shared memory or DOM object crosses the
   boundary.
2. **Worker to WASM:** the kernel has zero imports, no WASI, no filesystem,
   network, process, clock, or dynamic-loader access, and a module-owned memory
   ceiling baked into the binary.
3. **Kernel to capabilities:** the kernel installs `DenyAllHost` for every run.
   Host intrinsics that remain parseable return an explicit `denied`
   diagnostic at the capability seam. Plugin discovery is replaced by an
   explicit built-in allowlist (`print`, `script`).

The strict host CSP is documented in [`playground/README.md`](../../../playground/README.md):
same-origin scripts, WebAssembly, and Workers, with no `eval`, inline script,
inline style, or third-party connections.

## Resource bounds

Approved first-milestone ceilings are internal contract, not user source
tunables. Host attributes may lower them per embed; they cannot raise them.

| Resource | Ceiling | Enforcement |
| --- | --- | --- |
| Wall clock | 2,000 ms | Fresh Worker timer calls `terminate()`. |
| Deterministic fuel | 200,000 steps | Kernel charges expression, statement, and call boundaries. |
| Call depth | 1,000 frames | Kernel interpreter guard. |
| Macro/plugin steps | 200,000 | Finite kernel sandbox budget. |
| Input | 64 KiB | Controller/worker pre-check and kernel check. |
| Output | 64 KiB | Kernel bounded UTF-8 sink; valid prefix plus truncation status. |
| WASM memory | 32 MiB | Module memory maximum (512 pages). |

## Stop, Reset, and fresh-run semantics

- **Run:** validates the request, creates a fresh Worker, fetches/instantiates
  the kernel, executes once, and terminates the Worker on result.
- **Stop:** terminates only that embed's Worker and reports `stopped`. The next
  Run gets a fresh Worker and kernel instance.
- **Timeout:** the controller terminates the Worker after the wall-clock limit
  and reports `timed_out`.
- **Reset:** terminates any active Worker, restores the authored fallback
  source, clears output/diagnostics/status, and leaves other embeds untouched.
- **Isolation:** two embeds never share a Worker, editor, output, diagnostics,
  IDs, or session state.

Fresh Worker per Run also resets interpreter thread-local registries, so one
program cannot leave state behind for the next.

## Embed surface and accessibility

The authored markup is a plain element with readable fallback content:

```html
<briev-playground format="bv">
  <pre><code>println!("Hello World");</code></pre>
</briev-playground>
```

`format` is explicit and required (`bv` or `f.bv`). The controller never infers
formatted mode from punctuation.

Without JavaScript, the `<pre><code>` remains visible. With JavaScript, the
controller presents a labeled editor, native Run/Stop/Reset buttons, a status
live region, text output, and a diagnostics region. There is no auto-run and no
auto-focus. Output, notices, and diagnostics use `textContent` only; newlines
are preserved and HTML-like output remains literal text.

The kernel is fetched lazily on the first Run. Deployment uses a documented
same-origin asset path; relative defaults resolve from `import.meta.url`.
Because the playground is delivered as a static embed, the documentation host
must serve the kernel and allow module Workers and WebAssembly under its CSP.

## Diagnostics scope

Diagnostics are `{severity, message, line?, column?}` with 1-based locations
when the shared frontend supplies them. The initial qualified guarantee covers
lexical/layout/parse source locations, including EOF terminator locations for
`.bv` and the forbidden-semicolon location for `.f.bv`.

Universal source-located type diagnostics are not yet promised: some shared
frontend type errors can lack spans or appear duplicated. Improving them is a
frontend concern, not a playground-only parser change.

## Supported subset and explicit denials

Milestone 1 supports pure one-shot scripts, `print!`/`println!`, `defn`
functions, callable `txn` convergence functions, basic expressions and control
flow, and script entry through the `script` plugin or one explicit entry
transaction.

The kernel explicitly denies imports and module loading, stdlib/prelude, FFI,
inline assembly, compile-time stage blocks and user macros, host macros, raw
memory intrinsics, atomics/SIMD memory operations, GPU work-item intrinsics,
and reactive/DOM/device forms. The full list and status vocabulary live in the
kernel README and playground README.

## Shared frontend boundary

The browser compiles the modules listed in src/analysis/kernel.rs and
src/hir/kernel.rs. Keep these lists beside the shared modules so Rust
resolves their child modules normally. The interpreter needs the same
checked call identities, pointer escape analysis, resource declarations
and body bindings as the native frontend. The browser excludes native
loop optimization, revision hashing and proof census reporting.
Rebuild the kernel from the same checkout as brievc before generating
the site. Run the artifact gate and real worker check after frontend changes.

## Verification record and remaining gaps

Verified on 2026-12-19:

- `cargo build --offline --locked --release --target wasm32-unknown-unknown -p briev-playground-kernel`
- `python3 scripts/kernel_wasm_gate.py --wasm target/wasm32-unknown-unknown/release/briev_playground_kernel.wasm --disproof`
  — zero imports, required exports present, 32 MiB memory maximum, clean
  dependency closure, and all three disproofs rejected.
- Real-kernel Node smoke through `playground/kernel-adapter.js` — protocol
  version 1, greeting output, compile diagnostics, and denied import.
- `node --test playground/tests/*.test.mjs` — adapter, protocol, session,
  worker-core, architecture checks, and the real-kernel smoke when built.

Browser qualification on 2026-12-19 ran under the strict CSP with Chromium
156.0.8078.4: 71 checks across 58 requests, including the mock-worker UI
isolation fixture, the failed-load fixture, and the real-kernel fixture
(`println!("Hello from real kernel");` through the real Worker and adapter).
The browser check reports real-kernel qualification as unrun when the WASM
artifact has not been built; deployment hosts must still perform their own
browser qualification against their asset paths and CSP.

## Build-time Markdown (#269)

`b-markdown` remains an RBV build directive implemented in `src/rbv/markdown.rs`
for Rendered Briev pages. The Learn Briev playground neither consumes nor
changes that pipeline. A future documentation integration may embed playground
elements inside rendered Markdown, but the browser kernel and the RBV markdown
renderer are independent boundaries.
