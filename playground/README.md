# Briev playground static embed (issue #289, slice 3)

Dependency-free browser assets for the Learn Briev sandboxed playground:
the `<briev-playground>` progressive-enhancement controller, its per-Run
module worker, the worker/controller protocol, and an isolated kernel adapter.
This slice intentionally adds **no compiler, parser, layout, or kernel Rust**.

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

The controller rejects oversized or invalid-UTF-8 source before creating a
worker. The worker re-validates the request independently and caps output by
UTF-8 byte length at code-point boundaries.

## Asset base and configuration

Deploy the whole `playground/` directory at one same-origin static path, for
example `/assets/briev-playground/`, and load `embed.js` as a module. Defaults
resolve relative to `import.meta.url` (never page URL/query state):

| Asset | Default path | Purpose |
| --- | --- | --- |
| `embed.js` | deployment URL `/…/playground/embed.js` | Custom element/controller public module |
| `worker.js` | sibling `worker.js` | Fresh module Web Worker per Run |
| `briev_playground_kernel.wasm` | sibling of `embed.js` | Expected WASM kernel (delivered by slice 1/root) |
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
      "maxCallDepth": 1000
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
| `denied` | Program attempted a sandbox-denied capability |
| `fuel_exhausted` | Deterministic step limit reached |
| `output_truncated` | Output hit the byte cap; visible notice required |
| `memory_limit` | Linear-memory limit reached |
| `runtime_error` | Trap or runtime failure |
| `invalid_utf8` | Invalid UTF-8/Unicode at the boundary; visible notice required |
| `timed_out` | Controller wall-clock backstop fired; worker terminated |
| `stopped` | User pressed Stop; worker terminated |
| `load_failed` | Worker, kernel fetch, compile, or instantiation failed |
| `invalid_request` | Malformed or over-limit input rejected before execution |

The controller discards late messages by run id, terminates workers on result,
timeout, Stop, and Reset, and reports failure statuses as visible text while
keeping the source readable and retryable.

## Worker ↔ WASM kernel ABI (isolated in `kernel-adapter.js`)

Worker A's kernel bridge can be matched in one file: `kernel-adapter.js`.
The current adapter expects a zero-import `wasm32-unknown-unknown` module with
linear memory and these exports:

| Export | Contract |
| --- | --- |
| `memory` | `WebAssembly.Memory`; declared maximum must not exceed `limits.maxMemoryBytes` |
| `briev_alloc(length) -> i32` | Allocate request buffer; return `0` on failure |
| `briev_free(pointer, length)` | Optional; called after `briev_run` when present |
| `briev_run(pointer, length) -> i32` | Run request; returns code table below |
| `briev_result_ptr() -> i32` | Pointer to UTF-8 JSON result bytes |
| `briev_result_len() -> i32` | Byte length of UTF-8 JSON result |

The worker checks `WebAssembly.Module.imports(module).length === 0` and
instantiates with an empty import object. Both checks must stay in place.

Request bytes are UTF-8 JSON:

```json
{
  "protocol": "briev-playground-kernel/1",
  "source": "println!(\"Hello World\");",
  "format": "bv",
  "limits": { "wallTimeMs": 2000, "fuel": 200000, "maxMemoryBytes": 33554432, "maxInputBytes": 65536, "maxOutputBytes": 65536, "maxCallDepth": 1000 }
}
```

Response bytes are UTF-8 JSON:

```json
{
  "status": "completed",
  "stdout": "Hello World\n",
  "diagnostics": [],
  "notice": ""
}
```

`briev_run` return codes (used when no result JSON is available, or when the
kernel returns a non-completed code over a completed payload):

| Code | Status |
| --- | --- |
| `0` | Result JSON is available |
| `1` | `runtime_error` |
| `2` | `fuel_exhausted` |
| `3` | `memory_limit` |
| `4` | `output_truncated` |
| `5` | `denied` |
| `6` | `invalid_request` |

Result pointer/length and request pointer/length are checked against current
linear-memory bounds. A result envelope larger than the bounded output/JSON
allowance reports `output_truncated`. Invalid result UTF-8 reports
`invalid_utf8` with replacement-character text and an explicit notice.

**Root integration:** deliver `briev_playground_kernel.wasm` matching this ABI,
or adapt only `kernel-adapter.js` to Worker A's bridge. Keep controller and
worker message schemas unchanged. Verify with a real kernel success fixture in
a browser in addition to the mock-worker fixture below.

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
  loading/zero-import/trap/UTF-8/output-cap paths, and the kernel adapter ABI.
- `browser-check.mjs` starts a local static server with the strict CSP above,
  serves `tests/fixtures/two-embeds.html` with a protocol-compatible test
  worker, and runs real Chromium checks for no-JS fallback, lazy loading, two
  embeds, text-only rendering, keyboard operation, Stop/timeout/Reset
  isolation, status notices, and CSP cleanliness. A second fixture exercises
  the real `worker.js` failed-fetch path by intentionally returning 404 for
  the still-unintegrated kernel. It exits `2` with a SKIP message when
  Playwright or Chromium is unavailable; that is browser qualification unrun,
  never a pass.
- Optional environment overrides for the local verification environment:
  `PLAYWRIGHT_MODULE_PATH=/path/to/playwright` and
  `CHROMIUM_EXECUTABLE=/path/to/chrome`.

Slice-3 verification (2026-12-19): 34 Node test cases across 5 files pass;
Playwright 1.62.1 with Chromium 151.0.7922.34 passed 69 browser checks across
47 requests.
Core/package API changes: none (`src/` untouched). This README is the
integration contract for slice 1/kernel and root.

## Known limits of this slice

- The real kernel artifact is delivered by slice 1/root; success-path browser
  coverage therefore uses the test worker in `tests/fixtures/mock-worker.js`.
- Milestone-1 subset and capability policy are defined by the kernel slice; the
  controller only transports text, format, limits, statuses, and diagnostics.
- Diagnostic source locations are displayed whenever the kernel supplies them;
  universal source-located type diagnostics remain a kernel/frontend concern.
- No performance or cold-start claim is made here.
