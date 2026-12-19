# Briev playground (issue #289)

Dependency-free browser assets for the Learn Briev sandboxed playground:
the `<briev-playground>` progressive-enhancement controller, its per-Run
module worker, the worker/controller protocol, and an isolated kernel adapter.
The zero-import WASM kernel lives in `crates/briev-playground-kernel`; this
directory contains no compiler Rust.

## Embedding markup

```html
<script type="module" src="/assets/briev-playground/embed.js"></script>

<briev-playground format="bv">
  <pre><code>println!("Hello World");</code></pre>
</briev-playground>

<briev-playground format="f.bv">
  <pre><code>println!("Hello World")</code></pre>
</briev-playground>
```

- `format` is explicit and required: `bv` or `f.bv`. The controller never
  guesses formatted mode from punctuation.
- The authored `<pre><code>` is the no-JavaScript fallback and the Reset
  source. It stays in light DOM; the enhanced UI lives in an open shadow root.
- Each embed keeps its own editor, buttons, output, diagnostics, status, IDs,
  ARIA relationships, and session. Two embeds on one page do not share state.
- No worker, kernel, or user program runs on page load. The first Run creates
  that embed's first Worker; the Worker fetches and instantiates the kernel.
- Result stdout, notices, and diagnostic text are assigned with `textContent`
  only. HTML-like output is literal text; newlines are preserved by `<pre>`.
- Stop terminates only that embed's worker and reports `Stopped`. Reset
  terminates any active worker, restores the authored source, clears
  output/diagnostics/status, and leaves other embeds untouched.
- No auto-run and no auto-focus. Native Run/Stop/Reset buttons, a labeled
  textarea, focus-visible styles, 44px touch targets, status live region, and
  diagnostic line/column text provide keyboard and touch operation.

### Optional host-authored limit attributes

Limits are bounded ceilings, not program tunables. Positive integer values may
lower a limit for one embed; values above the approved ceiling are clamped and
invalid values fall back to the default.

| Attribute | Limit | Default / maximum |
| --- | --- | --- |
| `timeout-ms` | wall clock | 2,000 ms |
| `fuel` | deterministic interpreter steps | 200,000 |
| `max-memory-bytes` | WASM linear memory | 32 MiB (`33554432`) |
| `max-input-bytes` | source UTF-8 bytes | 64 KiB (`65536`) |
| `max-output-bytes` | output UTF-8 bytes | 64 KiB (`65536`) |
| `max-depth` | call depth | 1,000 |
| `max-macro-steps` | macro/plugin steps | 200,000 |

## Asset base and configuration

Deploy the whole `playground/` directory at one same-origin static path, for
example `/assets/briev-playground/`, and load `embed.js` as a module. Defaults
resolve relative to `import.meta.url` (never page URL/query state):

| Asset | Default path | Purpose |
| --- | --- | --- |
| `embed.js` | deployment URL `/…/playground/embed.js` | Custom element/controller public module |
| `worker.js` | sibling `worker.js` | Fresh module Web Worker per Run |
| `briev_playground_kernel.wasm` | sibling of `embed.js` | Built WASM kernel from `crates/briev-playground-kernel` |
| `playground.css` | sibling of `embed.js` | Scoped shadow-root stylesheet |
| `protocol.js`, `session.js`, `worker-core.js`, `kernel-adapter.js` | sibling ES modules | Internal implementation |

For a split same-origin deployment, configure paths before the first Run:

```js
import { configurePlayground } from "/assets/briev-playground/embed.js";
configurePlayground({
  workerUrl: "/assets/briev-playground/worker.js",
  kernelUrl: "/assets/briev-playground/briev_playground_kernel.wasm",
});
```

Both values must be same-origin `http(s)` URLs. The worker independently
resolves the kernel URL and rejects cross-origin, browser-extension, data, or
blob targets.

## Controller ↔ Worker protocol (`briev-playground/1`)

Every Run uses a fresh dedicated module Worker. The controller sends one
structured-copy request (plain strings/numbers only; no transfer list, no
`SharedArrayBuffer`):

```json
{
  "protocol": "briev-playground/1",
  "type": "run",
  "requestId": "briev-playground-1-run-1",
  "kernelUrl": "https://docs.example/assets/briev-playground/briev_playground_kernel.wasm",
  "request": {
    "source": "println!(\"Hello World\");",
    "format": "bv",
    "limits": {
      "wallTimeMs": 2000,
      "fuel": 200000,
      "maxMemoryBytes": 33554432,
      "maxInputBytes": 65536,
      "maxOutputBytes": 65536,
      "maxCallDepth": 1000,
      "maxMacroSteps": 200000
    }
  }
}
```

`kernelUrl` is optional in the envelope; the worker uses its default sibling
`briev_playground_kernel.wasm` when omitted. `format` is `"bv"` or `"f.bv"`.

The worker sends one result message and the controller terminates the worker:

```json
{
  "protocol": "briev-playground/1",
  "type": "result",
  "requestId": "briev-playground-1-run-1",
  "result": {
    "status": "completed",
    "stdout": "Hello World\n",
    "diagnostics": [
      { "severity": "error", "message": "invalid expression", "line": 1, "column": 24 }
    ],
    "notice": "optional bounded-limit or encoding notice"
  }
}
```

`stdout` is text; `diagnostics` is an array of `{ severity, message, line?, column? }`
where `severity` is `error`, `warning`, or `info`. Line/column fields are
rendered whenever supplied.

Statuses:

| Status | Meaning |
| --- | --- |
| `completed` | Run finished normally |
| `output_truncated` | Output hit the byte cap; visible notice required |
| `compile_error` | Kernel compile failure: lex/layout/parse/typecheck/plugin-expansion error |
| `denied` | Program attempted a sandbox-denied capability or unsupported source construct |
| `fuel_exhausted` | Deterministic step budget reached |
| `call_depth_exhausted` | Deterministic call-depth ceiling reached |
| `macro_budget_exhausted` | Macro/plugin step budget reached |
| `input_too_large` | Source bytes exceed the configured input cap |
| `invalid_input` | Kernel rejected invalid UTF-8, JSON, protocol version, or limits |
| `memory_limit` | Linear-memory limit reached |
| `runtime_error` | Trap, interpreter failure, or unknown kernel status mapped by the adapter |
| `invalid_utf8` | Invalid UTF-8/Unicode at the boundary; visible notice required |
| `timed_out` | Controller wall-clock backstop fired; worker terminated |
| `stopped` | User pressed Stop; worker terminated |
| `load_failed` | Worker, kernel fetch, compile, or instantiation failed |
| `invalid_request` | Malformed or over-limit request rejected by the controller/worker before execution |

The controller discards late messages by run id, terminates workers on result,
timeout, Stop, and Reset, and reports failure statuses as visible text while
keeping the source readable and retryable.

## Worker ↔ WASM kernel ABI (isolated in `kernel-adapter.js`)

The worker kernel bridge is isolated in `kernel-adapter.js`. It expects a
zero-import `wasm32-unknown-unknown` module with linear memory. The worker
checks `WebAssembly.Module.imports(module).length === 0` and instantiates with
`{}`; a module with any import is rejected. Missing required exports or a
protocol-version mismatch throw loudly.

| Export | Contract |
| --- | --- |
| `memory` | `WebAssembly.Memory`; declared maximum must not exceed the configured `maxMemoryBytes` ceiling |
| `briev_kernel_protocol_version() -> u32` | Returns bridge protocol version; must be `1` |
| `briev_kernel_alloc(len) -> ptr` | Allocates `len` writable bytes; returns `0` on failure or for zero length |
| `briev_kernel_dealloc(ptr, len)` | Frees a buffer returned by alloc or run using its matching length |
| `briev_kernel_run(ptr, len) -> result_ptr` | Reads a UTF-8 JSON request from `ptr..ptr+len` and returns a length-prefixed JSON result buffer |

Request bytes are compact UTF-8 JSON. `protocol` is numeric `1` (not the
controller string protocol). The worker translates the controller's camelCase
UI limits into these exact snake_case kernel limits:

```json
{
  "protocol": 1,
  "source": "println!(\"Hello World\");",
  "format": "bv",
  "limits": {
    "fuel_steps": 200000,
    "max_call_depth": 1000,
    "max_macro_steps": 200000,
    "max_input_bytes": 65536,
    "max_output_bytes": 65536,
    "max_memory_bytes": 33554432,
    "wall_time_ms": 2000
  }
}
```

`briev_kernel_run` returns a result buffer framed as a little-endian `u32`
byte length `N` followed by `N` bytes of strict UTF-8 JSON:

```json
{
  "protocol": 1,
  "status": "completed",
  "stdout": "Hello World\n",
  "diagnostics": []
}
```

Diagnostics use `{ "severity": "error" | "warning" | "info", "message": string,
"line"?: u32, "column"?: u32 }`; line and column are 1-based when supplied.

Kernel `status` values are `completed`, `output_truncated`, `compile_error`,
`denied`, `fuel_exhausted`, `call_depth_exhausted`, `macro_budget_exhausted`,
`input_too_large`, `invalid_input`, and `runtime_error`. Any unknown kernel
status maps to `runtime_error`.

The adapter validates protocol version and every pointer/length range against
current linear-memory bounds before reading or deallocating. It deallocates the
input buffer and framed result buffer with matching lengths; deallocation
failures do not mask the kernel result. Malformed payloads or addresses are
reported as bounded errors rather than thrown. Result size is bounded by
configured memory and the kernel output cap.

**Root integration:** copy or serve `briev_playground_kernel.wasm` built from
`crates/briev-playground-kernel`. Keep the controller/worker message schemas
unchanged.

## CSP and static security boundary

Serve all playground assets same-origin. A strict host policy that works with
the controller, module worker, shadow stylesheet, and WASM instantiation is:

```text
default-src 'self';
script-src 'self' 'wasm-unsafe-eval';
worker-src 'self';
connect-src 'self';
style-src 'self';
img-src 'none';
object-src 'none';
base-uri 'none';
form-action 'none';
frame-ancestors 'none'
```

- `script-src 'self' 'wasm-unsafe-eval'` permits same-origin module scripts and
  WebAssembly compilation/instantiation, without permitting JavaScript `eval`.
- `worker-src 'self'` permits the per-Run module Worker.
- `connect-src 'self'` permits the worker to fetch the same-origin kernel WASM.
- `style-src 'self'` permits the shadow-root stylesheet link; no inline style
  or inline script is used by the production assets.
- The kernel must import **zero host functions**. No WASI, network, filesystem,
  process, DOM, storage, or foreign-call import is present in the browser
  boundary. Controller source never reads `window`, page location/query,
  cookies, or storage.
- A same-origin opaque-origin iframe is optional defense-in-depth if the docs
  host embeds untrusted third-party pages; it is not required for this static
  embed on a trusted Learn Briev page.

## Tests and browser qualification

```sh
node --test playground/tests/*.test.mjs
node playground/tests/browser-check.mjs
```

- Node tests scan production assets for forbidden APIs (`innerHTML`, `eval`,
  storage, shared memory, page-global data reads), validate limits/protocol
  schemas, exercise the pure run-session state machine (fresh worker per Run,
  Stop/Reset isolation, timeout, stale messages, worker errors), worker-core
  loading/zero-import/trap/UTF-8/output-cap paths, and real-ABI
  `kernel-adapter` mocks for protocol/version checks,
  camelCase-to-snake_case limit translation, little-endian result framing,
  pointer/length bounds, safe deallocation, and bounded malformed-payload
  handling.
- When `target/wasm32-unknown-unknown/release/briev_playground_kernel.wasm` is
  built (or `BRIEV_PLAYGROUND_KERNEL_WASM` is set), `real-kernel.test.mjs`
  compiles the actual artifact, asserts zero imports and bridge protocol `1`,
  and verifies greeting, compile-error, and denied-import paths through the
  adapter. The test skips explicitly when the artifact is absent. It does not
  replace a browser run against the artifact.
- `browser-check.mjs` starts a local static server with the strict CSP above,
  serves `tests/fixtures/two-embeds.html` with the strict-CSP mock worker, and
  runs real Chromium checks for no-JS fallback, lazy loading, two embeds,
  text-only rendering, keyboard operation, Stop/timeout/Reset isolation, status
  notices, and CSP cleanliness. A second fixture configures a missing kernel to
  exercise the real `worker.js` failed-fetch path. When the built kernel
  artifact is present, a third fixture runs `real-kernel.html` through the real
  Worker and adapter under the same CSP; the final line reports whether that
  real-kernel check ran. Qualification recorded on 2026-12-19: Chromium
  156.0.8078.4, 71 checks, 58 requests, real-kernel qualified. It exits `2`
  with a SKIP message when Playwright or Chromium is unavailable; that is
  browser qualification unrun, never a pass.
- Optional environment overrides for the local verification environment:
  `PLAYWRIGHT_MODULE_PATH=/path/to/playwright` and
  `CHROMIUM_EXECUTABLE=/path/to/chrome`.

## Known limits

- Real-kernel browser coverage requires building the WASM artifact first. When
  it is absent, `browser-check.mjs` reports real-kernel qualification as unrun
  while still running the mock-worker and failed-load fixtures.
- Milestone-1 subset and capability policy are defined by
  `crates/briev-playground-kernel/README.md`; the controller transports text,
  format, limits, statuses, and diagnostics.
- Diagnostic source locations are displayed whenever the kernel supplies them;
  universal source-located type diagnostics remain a kernel/frontend concern.
- No performance or cold-start claim is made here.
