# `briev-playground-kernel` (#289 Slice 1)

A no-OS execution kernel for the Learn Briev sandboxed playground. It reuses the
compiler's real lexer, formatted-layout pass, parser, typechecker/AST, built-in
`print`/`script` plugins and reference interpreter, compiled to
`wasm32-unknown-unknown`.

- **Zero WASM imports.** The module imports no functions, memories, tables or
  globals (no WASI, no network, no filesystem, no process, no JS glue).
- **Explicit plugin allowlist.** Only the compiler's `print` and `script`
  built-in plugins are registered. There is no filesystem plugin discovery, no
  `EnvPlugin`, no stdlib/prelude, and no `entry` plugin.
- **Deny-all host capability seam.** The native compiler keeps its existing
  host implementation; every kernel run installs `DenyAllHost`, which denies
  filesystem, network, process/shell, environment, sysquery, syscall,
  dynamic-loader, clock and address-map access before an OS call can occur.
- **Bounded resources.** Deterministic fuel, call depth, macro budget, input,
  output and module memory limits are enforced. Wall-clock time is host
  enforced (fresh Web Worker per Run; `terminate()` on expiry).

## Rust API

```rust
use briev_playground_kernel::{RunRequest, RunLimits, SourceFormat, run};

let result = run(&RunRequest {
    source: b"println!(\"Hello World\");".to_vec(),
    format: SourceFormat::Bv,
    limits: RunLimits::default(),
});
assert_eq!(result.stdout, "Hello World\n");
```

`RunRequest.source` is bytes. Invalid UTF-8 returns `status = "invalid_input"`
with an error diagnostic. `SourceFormat` is explicit (`bv` or `f.bv`); the
format is never inferred from punctuation.

## WASM bridge protocol (version 1)

The `cdylib` exports exactly the documented bridge (plus the module's `memory`,
`__data_end` and `__heap_base` linker symbols):

| Export | Signature | Meaning |
| --- | --- | --- |
| `briev_kernel_protocol_version` | `() -> u32` | Always `1` in this revision. |
| `briev_kernel_alloc` | `(len: u32) -> ptr: u32` | Allocate `len` writable bytes in linear memory; returns `0` on failure or for zero length. |
| `briev_kernel_dealloc` | `(ptr: u32, len: u32) -> ()` | Free a buffer returned by `alloc` or `run` with the matching length. |
| `briev_kernel_run` | `(ptr: u32, len: u32) -> result_ptr: u32` | Read a UTF-8 JSON request from `ptr..ptr+len` (out-of-range pointers produce `invalid_input`); return a length-prefixed JSON result buffer. |

A request is compact JSON:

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

`protocol` and `limits` may be omitted (`protocol` defaults to 1; limits default
to the approved values). A present `protocol` other than 1 is rejected as
`invalid_input`. Limit values must be positive and no larger than the approved
ceilings. Source is a JSON string (UTF-8); the Rust API also accepts raw source
bytes and applies the same strict UTF-8 check.

The result buffer returned by `briev_kernel_run` has this framing:

```text
u32 little-endian JSON byte length N
N bytes of UTF-8 JSON:
{
  "protocol": 1,
  "status": "completed",
  "stdout": "Hello World\n",
  "diagnostics": []
}
```

Free the input buffer with `briev_kernel_dealloc(in_ptr, in_len)` and the result
buffer with `briev_kernel_dealloc(result_ptr, 4 + N)`.

### Worker usage sketch

```js
const { instance } = await WebAssembly.instantiateStreaming(fetch(kernelUrl), {});
const ex = instance.exports; // zero imports required
const input = new TextEncoder().encode(JSON.stringify(request));
const inPtr = ex.briev_kernel_alloc(input.length);
new Uint8Array(ex.memory.buffer, inPtr, input.length).set(input);
const resultPtr = ex.briev_kernel_run(inPtr, input.length);
const view = new DataView(ex.memory.buffer);
const n = view.getUint32(resultPtr, true);
const json = new TextDecoder().decode(
  new Uint8Array(ex.memory.buffer, resultPtr + 4, n),
);
ex.briev_kernel_dealloc(inPtr, input.length);
ex.briev_kernel_dealloc(resultPtr, 4 + n);
const result = JSON.parse(json);
```

Render `result.stdout` and every diagnostic with `textContent`/safe text, never
HTML parsing. The worker must be created fresh for each Run; Stop terminates
that worker.

## Statuses

`status` is a snake_case string:

- `completed` — one-shot execution finished; inspect `diagnostics` too.
- `output_truncated` — execution completed and output hit `max_output_bytes`
  at a valid UTF-8 boundary; a warning diagnostic states the cap. `stdout`
  contains the valid prefix.
- `compile_error` — lex/layout/parse/typecheck/plugin-expansion failure.
- `denied` — capability denial or a source construct outside the kernel subset
  (imports, foreign bindings, stage/user macros, raw memory, reactive/DOM
  forms, host intrinsics).
- `fuel_exhausted` — deterministic fuel budget reached.
- `call_depth_exhausted` — deterministic call-depth ceiling reached.
- `macro_budget_exhausted` — finite plugin/macro budget reached.
- `input_too_large` — source bytes exceed `max_input_bytes`.
- `invalid_input` — invalid UTF-8, invalid JSON/protocol, or invalid limits.
- `runtime_error` — any other reference-interpreter error.

Diagnostic objects are `{ "severity": "error" | "warning" | "info", "message":
string, "line"?: u32, "column"?: u32 }`. Line and column are 1-based when the
shared frontend supplies a location.

## Approved limits and enforcement layers

| Resource | Value | Enforcement |
| --- | --- | --- |
| Wall clock | 2,000 ms | Host: Worker timer terminates the worker on expiry. |
| Deterministic fuel | 200,000 steps | Kernel: charged at expression, statement and call boundaries. |
| Call depth | 1,000 frames | Kernel: interpreter call-frame guard (RAII). |
| Macro/plugin steps | 200,000 | Kernel: finite positive `Sandbox` budget persisted across stage blocks and charged for each active plugin callback and `$` intrinsic. |
| Input | 64 KiB | Kernel rejects before lexing; host/editor also checks. |
| Output | 64 KiB | Kernel bounded sink; cuts at a UTF-8 boundary; returns `output_truncated` + warning. |
| WASM memory | 32 MiB (512 pages) | Baked into the module memory section (`--max-memory=33554432`), so the module-owned memory cannot grow past 32 MiB. |

The kernel does not read clocks or allocate host resources. Its only output is
valid UTF-8 text; invalid UTF-8 bytes reaching the print sink return an error
instead of being emitted.

## Supported milestone-1 subset

- Pure one-shot scripts with top-level statements/lets and `print!`/`println!`
  (including `println!()` as one newline and multi-argument format strings).
- `defn` functions and callable `txn` convergence functions.
- Script entry via the `script` plugin's synthesized `script_main`, or a single
  explicit `node ... [beginprogram]` entry transaction executed once (no
  reactor loop).
- Basic expressions/control flow supported by the shared frontend and
  interpreter.

Explicitly rejected with a `denied` diagnostic before execution:

- imports and module loading, stdlib/prelude;
- foreign bindings/FFI, inline assembly, `.bad` units, ISR handlers;
- compile-time stage blocks, user macros (`name!` that remain unexpanded),
  compile-time definitions, host macros such as `get_env!`;
- raw memory intrinsics (`Load#`, `Store#`, `Volatile*#`, `Malloc#`, `Alloc#`,
  `Free#`, `Copy#`, `MemMove#`, `MemCmp#`, `Fill#`, atomics/SIMD memory ops,
  `Ptr#`) and GPU work-item intrinsics;
- reactive/DOM declarations and scheduling statements (`wait`, `yield`,
  `sync`/`mutex`, render/fab/style/device/trigger forms).

Host intrinsics representable by the shared frontend (`Argc#`, `Args#`,
`Environ#`, `EnvGet#`, `SysQuery#`, `TimeNow#`, `HttpFetch#`, `ShellCmd#`,
`Spawn#`, `SysCall#`, `SysConf#`, `Dl*#`, `AddressOf#`, and environment
intercepts) remain parseable/typecheckable only so the deny-all capability seam
returns an explicit `denied` status with a diagnostic naming the requested
capability and operation. They never reach an OS call.

## Build and gate

```bash
cargo build --locked --offline --release \
  --target wasm32-unknown-unknown -p briev-playground-kernel
python3 scripts/kernel_wasm_gate.py \
  --wasm target/wasm32-unknown-unknown/release/briev_playground_kernel.wasm \
  --disproof
```

The gate parses the actual WASM import/export/memory sections, asserts zero
imports, all four bridge exports, a positive floor of sections/functions/bytes,
and the 32 MiB memory maximum. It also inspects `cargo tree --target
wasm32-unknown-unknown` and rejects host OS/process/network crates. Its
`--disproof` mode constructs a valid module with a dummy `env.dummy` import and
an empty-export module and verifies the gate fails for those exact reasons
(AGENTS Rule 27).

## Cross-slice integration notes

- Worker C: send the JSON request above and map the documented status strings to
  user-facing text. Use a fresh worker per Run; Stop and timeout call
  `terminate()`, which also resets the interpreter's thread-local registries.
- Worker B: diagnostic location extraction recognizes `line N` and trailing
  ` at L:C`; after the shared EOF-span fix lands, `.bv` terminator diagnostics
  will populate `line` and `column` without a kernel-only parser change.
- Documentation slice: this README is the authoritative Slice 1 bridge contract
  until the learner-facing architecture/security note is assembled by the docs
  owner.
