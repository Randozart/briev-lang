//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//
//! wasm32 / native cross-backend parity gate.
//!
//! Compiles each fixture in `tests/fixtures/wasm_parity/` twice — once for the
//! host and once with `--backend webstack` — runs both, and requires the same
//! observable outcome. The observable is the process exit status, i.e. the
//! `briev_syscall(231, code)` sink, which the amended Observability-as-Liveness
//! doctrine classes as an FFI observable.
//!
//! # Scope, stated honestly
//!
//! * Only fixtures that end via `endprogram` are comparable, and only when they
//!   do not print: the webstack print path validates string bitcasts and needs
//!   the browser/DOM host (flush contract + `stdout_buf`), which a minimal Node
//!   host does not provide. Stdout parity is a separate piece of work.
//! * Fixtures are classified by shape (a `txn_*` export must exist); anything
//!   else is reported as skipped with the reason, never silently dropped.
//!
//! # Host contract the harness must satisfy
//!
//! Three details were each a wrong diagnosis before they were written down:
//!
//! 1. `briev_syscall` is declared with **seven i64 parameters** and returns
//!    i64. A JS import for an i64 result must return a BigInt — returning `0`
//!    throws "Cannot convert 0 to a BigInt" *inside* the wasm frame.
//! 2. `malloc` must hand out addresses above the module's initial memory
//!    (`memory.buffer.byteLength`) and grow as needed. A bump allocator that
//!    starts low overwrites the module's globals — including `@__web_state` —
//!    and the reactor then traps in its tick guard.
//! 3. A `RuntimeError: unreachable` **after** a recorded `briev_syscall(231,
//!    …)` is success: the emitter marks the call noreturn. An `unreachable`
//!    with no recorded syscall is a real failure and must be reported.

use std::path::{Path, PathBuf};
use std::process::Command;

/// The Node harness. Kept in one place so the host contract above has a single
/// implementation; `run_wasm` writes it next to the build outputs.
const NODE_HARNESS: &str = r#"
import { readFileSync } from 'node:fs';
const toNum = (v) => (typeof v === 'bigint' ? Number(v) : v);
const buf = readFileSync(process.argv[2]);

let memory;
let frontier = 0;
function malloc(n) {
  const size = Math.max(16, Math.ceil(Number(n) / 16) * 16);
  if (!frontier) frontier = memory.buffer.byteLength;
  const end = frontier + size;
  const pages = Math.ceil((end - memory.buffer.byteLength) / 65536);
  if (pages > 0) memory.grow(pages);
  const pointer = frontier;
  frontier = end;
  return pointer;
}

const observed = { exited: false, code: 0, flushes: 0 };
// `.rbv` modules lower `endprogram` to the host __exit import; `.bv` modules
// record it through briev_syscall. Supporting both keeps one harness contract.
const EXITED = new Error('__exit');

// 2026-11-16: LLVM emits `memcpy`/`memset` for struct copies, and whether
// `wasm-ld` inlines them or leaves them as `env` imports depends on the
// toolchain version — the hosted runner keeps them as imports while a newer
// local one does not. Providing them makes the fixture independent of that: a
// missing import fails instantiation with a confusing "exit 121".
const memoryBytes = () => new Uint8Array(memory.buffer);
function memcpy(dst, src, n) {
  const d = toNum(dst), s = toNum(src), len = toNum(n);
  memoryBytes().copyWithin(d, s, s + len);
  return dst;
}
function memset(dst, v, n) {
  const d = toNum(dst), len = toNum(n), byte = toNum(v) & 0xff;
  memoryBytes().fill(byte, d, d + len);
  return dst;
}
// The [len: i64][bytes] buffer produced by `n as String` must be copied into
// newly owned [len][bytes] storage, matching the browser heap import. A bare
// zero stub silently turns every dynamic string into length 0.
function briev_bits_to_str(pointer) {
  const p = toNum(pointer);
  if (p === 0) return 0;
  const len = Number(new DataView(memory.buffer).getBigInt64(p, true));
  if (len < 0 || len > 0x3fffffff) return 0;
  const copy = malloc(len + 9);
  const bytes = new Uint8Array(memory.buffer);
  bytes.copyWithin(copy, p, p + 8 + len);
  bytes[copy + 8 + len] = 0;
  return copy;
}

const env = {
  malloc,
  __exit: (code) => {
    observed.code = toNum(code) & 0xff;
    observed.exited = true;
    throw EXITED;
  },
  memcpy,
  memset,
  free: () => {},
  __web_flush_state: () => { observed.flushes += 1; },
  briev_bits_to_str,
  briev_syscall: (number, arg1) => {
    if (toNum(number) === 231) {
      observed.code = toNum(arg1) & 0xff;
      observed.exited = true;
    }
    return 0n;
  },
};

// Instantiation is where a missing/renamed host import shows up. Without this
// guard Node exits 1 and the Rust side reports "wasm exit 1", which reads like
// the program returned 1 instead of "the harness could not load the module" —
// a wrong diagnosis that costs a debugging session every time.
let instance;
try {
  ({ instance } = await WebAssembly.instantiate(buf, { env }));
} catch (error) {
  console.error('harness: instantiate failed: ' + String(error && error.message));
  process.exit(121);
}
memory = instance.exports.memory;
const exports = instance.exports;
if (typeof exports.__web_boot === 'function') {
  try {
    exports.__web_boot();
  } catch (error) {
    if (error !== EXITED) throw error;
  }
}

const txn = Object.keys(exports).find((name) => name.startsWith('txn_'));
if (!txn) { console.error('no txn_* export'); process.exit(125); }
if (typeof exports.__briev_state_ptr !== 'function') {
  console.error('no __briev_state_ptr'); process.exit(124);
}
const state = toNum(exports.__briev_state_ptr());

// 2026-11-16 (native-sink parity leg): the tick loop tracks the last
// successful-tick state. Two terminal shapes:
//   * Terminating: a briev_syscall(231, code) records the exit; the
//     subsequent noreturn `unreachable` is expected (the emitter marks
//     exit_prog noreturn). Report the recorded code.
//   * Equilibrium: no endprogram. Once the guard is permanently false the
//     reactor traps on the next tick. That post-settle trap is the
//     equilibrium signal — report the last successful-tick state (the fixed
//     point) with exit = -1. A trap on the FIRST tick (no state ever settled)
//     is a real failure (120).
let settled = false;
let sawTrap = false;
for (let turn = 0; turn < 200000 && !observed.exited; turn += 1) {
  try {
    exports[txn](state);
    settled = true;
  } catch (error) {
    if (error === EXITED) { break; }
    if (/unreachable/.test(String(error.message))) {
      sawTrap = true;
      if (observed.exited) { break; }          // noreturn after exit_prog
      if (settled) { break; }                  // equilibrium: settled, then trap
      // No successful tick before the trap — a genuine guard-fail.
      console.error('trap before any settle:', String(error.stack).split('\n')[1] || '');
      process.exit(120);
    }
    throw error;
  }
}
if (!observed.exited && !settled && !sawTrap) {
  // Ran the full tick cap without settling or trapping: the reactor never
  // reached a terminal state. That is not a clean equilibrium — report it.
  console.error('no settle and no trap within the tick cap');
  process.exit(126);
}
// 2026-11-16 (native-sink parity leg): dump the final state slots so the
// gate can compare the host-readable %State against the fixture's
// documented fixed point. state_layout() returns a pointer to:
//   +0: field_count u32, +4: generation_off, +8: flush_off,
//   +12: max_entries, then field_count rows of {handle, off, size, tag}
// (all u32, little-endian). A slot's value lives at
// `__briev_state_ptr() + off`. Terminating fixtures read state at exit;
// equilibrium fixtures read it after the tick cap (the reactor has
// settled, so cap == equilibrium for a finite state space).
const report = { exit: observed.exited ? observed.code : -1, state: [] };
if (typeof exports.state_layout === 'function') {
  const dv = new DataView(memory.buffer);
  const layout = toNum(exports.state_layout());
  const count = dv.getUint32(layout, true);
  for (let i = 0; i < count; i += 1) {
    const row = layout + 16 + i * 16;
    const off = dv.getUint32(row + 4, true);
    const size = dv.getUint32(row + 8, true);
    report.state.push(
      size === 4 ? dv.getInt32(state + off, true) : Number(dv.getBigInt64(state + off, true))
    );
  }
}
console.log(JSON.stringify(report));
process.exit(observed.exited ? observed.code : 127);
"#;

/// Resolve the compiler binary under test.
fn brievc() -> PathBuf {
    if let Ok(explicit) = std::env::var("BRIEVC") {
        return PathBuf::from(explicit);
    }
    // Cargo builds the package binary for integration tests and exposes its
    // path at compile time; this keeps `gate.sh full` (no explicit release
    // build first) from falling through to a missing target/debug binary.
    if let Some(built) = option_env!("CARGO_BIN_EXE_brievc") {
        let path = PathBuf::from(built);
        if path.is_file() {
            return path;
        }
    }
    for candidate in ["target/debug/brievc", "target/release/brievc"] {
        let path = PathBuf::from(candidate);
        if path.is_file() {
            return path;
        }
    }
    panic!("no brievc binary found; build it first or set BRIEVC");
}

/// Whether the wasm toolchain and Node are present.
fn wasm_available() -> bool {
    let node = Command::new("node").arg("--version").output().is_ok();
    let llc = Command::new("llc").arg("--version").output().is_ok();
    let linker = Command::new("wasm-ld").arg("--version").output().is_ok();
    node && llc && linker
}

/// Compile one fixture and return the produced binary path.
fn build(fixture: &Path, out_dir: &Path, backend: Option<&str>) -> PathBuf {
    build_with_hir(fixture, out_dir, backend, None)
}

/// Compile one fixture with an optional explicit HIR emitter selection.
fn build_with_hir(
    fixture: &Path,
    out_dir: &Path,
    backend: Option<&str>,
    hir_emit: Option<&str>,
) -> PathBuf {
    let mut command = Command::new(brievc());
    command.arg("build").arg(fixture).arg("--out").arg(out_dir);
    if let Some(backend) = backend {
        command.arg("--backend").arg(backend);
    }
    if let Some(hir_emit) = hir_emit {
        command.env("BRIEV_HIR_EMIT", hir_emit);
    }
    let output = command.output().expect("failed to spawn brievc");
    assert!(
        output.status.success(),
        "build failed for {} (backend {:?}, HIR {:?}):\n{}{}",
        fixture.display(),
        backend,
        hir_emit,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let stem = fixture.file_stem().expect("fixture name");
    let extension = if backend.is_some() { "wasm" } else { "" };
    out_dir.join(format!(
        "{}{}{}",
        stem.to_string_lossy(),
        if extension.is_empty() { "" } else { "." },
        extension
    ))
}

/// Run a native binary and return its exit status code.
fn run_native(binary: &Path) -> i32 {
    let status = Command::new(binary)
        .output()
        .expect("failed to run native binary")
        .status;
    status.code().unwrap_or(-1)
}

/// Per-fixture metadata, optional. A `<stem>.json` beside the `.bv`
/// classifies the fixture's shape and states the expected final state slots.
///
/// * `equilibrium: true` — the program settles instead of ending (no
///   `endprogram` reachable). The native side is documented-skipped: a native
///   process with no terminating path idles and its final state is not
///   host-readable, so only the wasm-side native sink (host-read %State)
///   is checked.
/// * `state` — expected final slot values in `state_layout` table order.
///   Checked against the wasm run's dump. For terminating fixtures the exit
///   code already cross-anchors state (it is derived from it), so this adds
///   the host-read observable on top; for equilibrium fixtures it is the
///   only observable.
#[derive(Debug, Clone, Default, serde::Deserialize)]
struct FixtureMeta {
    #[serde(default)]
    equilibrium: bool,
    #[serde(default)]
    state: Option<Vec<i64>>,
}

/// Load the optional `<stem>.json` metadata for a fixture (None means
/// exit-code comparison only — the historical gate behaviour).
fn load_meta(fixtures_dir: &Path, stem: &str) -> Option<FixtureMeta> {
    let path = fixtures_dir.join(format!("{}.json", stem));
    if !path.is_file() {
        return None;
    }
    let raw = std::fs::read_to_string(&path).expect("read fixture metadata");
    let parsed: FixtureMeta = serde_json::from_str(&raw).unwrap_or_else(|error| {
        panic!(
            "bad metadata in {} (expected {{\"equilibrium\": bool, \"state\":[i64]}}): {error}",
            path.display()
        )
    });
    Some(parsed)
}

/// The harness's end-of-run report: the recorded `endprogram` exit code (-1
/// when none fired) and the final state slots in `state_layout` order.
#[derive(Debug, Clone, serde::Deserialize)]
struct WasmReport {
    exit: i32,
    state: Vec<i64>,
}

/// Parse the harness's JSON report (last non-empty stdout line) into
/// (exit, state). A malformed report is a harness fault, not a divergence —
/// panic loudly so the gate never silently passes on garbage.
fn parse_wasm_report(stdout: &str) -> WasmReport {
    let line = stdout.lines().rev().find(|l| !l.trim().is_empty());
    serde_json::from_str(line.unwrap_or("{}")).expect("harness emitted no JSON report")
}

/// Run a wasm module through the Node harness; return its recorded exit
/// code and final state slots.
///
/// The fixture is silent by contract, so *any* stderr output means the harness
/// itself failed rather than the program producing a bad status. Reporting that
/// distinctly matters: the opaque "wasm exit 1" from an uncaught JS exception
/// looks exactly like a genuine cross-backend divergence.
fn run_wasm(harness: &Path, wasm: &Path) -> (i32, Vec<i64>) {
    let output = Command::new("node")
        .arg(harness)
        .arg(wasm)
        .output()
        .expect("failed to spawn node");
    let code = output.status.code().unwrap_or(-1);
    let stderr = String::from_utf8_lossy(&output.stderr);
    if matches!(code, 120 | 121 | 124 | 125 | 126) || !stderr.trim().is_empty() {
        panic!(
            "wasm harness could not run {}: exit {code}\n{}",
            wasm.display(),
            stderr
        );
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let report = parse_wasm_report(&stdout);
    // The harness process exits with the recorded code (or 127 when none
    // fired), so disagreement means a garbled report — never trust the
    // process code over the report (or vice versa) silently.
    let expected_process = if report.exit >= 0 { report.exit } else { 127 };
    assert_eq!(
        code, expected_process,
        "harness process exit {code} disagrees with reported exit {}",
        report.exit
    );
    (report.exit, report.state)
}

#[test]
fn wasm32_and_native_agree_on_the_exit_status() {
    if !wasm_available() {
        eprintln!("wasm32 parity: skipped (node, llc or wasm-ld unavailable)");
        return;
    }
    let fixtures_dir = Path::new("tests/fixtures/wasm_parity");
    let entries = std::fs::read_dir(fixtures_dir).expect("fixture directory missing");
    let mut fixtures: Vec<PathBuf> = entries
        .map(|entry| entry.expect("dir entry").path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "bv"))
        .collect();
    fixtures.sort();
    assert!(
        !fixtures.is_empty(),
        "no parity fixtures under {}",
        fixtures_dir.display()
    );

    let scratch = std::env::temp_dir().join(format!("briev-wasm-parity-{}", std::process::id()));
    let native_dir = scratch.join("native");
    let wasm_dir = scratch.join("wasm");
    std::fs::create_dir_all(&native_dir).expect("create native dir");
    std::fs::create_dir_all(&wasm_dir).expect("create wasm dir");
    let harness = scratch.join("harness.mjs");
    std::fs::write(&harness, NODE_HARNESS).expect("write harness");

    let mut checked = 0;
    let mut divergences = Vec::new();
    let mut state_checked = 0;
    let mut equilibrium = 0;
    let mut notes = Vec::new();
    for fixture in &fixtures {
        let name = fixture
            .file_stem()
            .expect("stem")
            .to_string_lossy()
            .to_string();
        let meta = load_meta(fixtures_dir, &name);
        let wasm = build(fixture, &wasm_dir, Some("webstack"));
        let (wasm_exit, wasm_state) = run_wasm(&harness, &wasm);
        checked += 1;
        let equilibrium_meta = meta.as_ref().filter(|m| m.equilibrium);
        if equilibrium_meta.is_some() {
            // Equilibrium shape: no endprogram, so the native side is
            // documented-skipped (a native process with no terminating path
            // idles and its final state is not host-readable). The only
            // observable is the host-read state sink, declared in metadata.
            equilibrium += 1;
            notes.push(format!(
                "{name}: equilibrium shape — native side skipped by design (no terminating path); state sink checked"
            ));
            let Some(meta) = meta.as_ref() else {
                unreachable!("equilibrium branch only taken when meta exists");
            };
            let Some(expected_state) = meta.state.as_ref() else {
                panic!(
                    "{name}: equilibrium fixture must declare its expected final state in {name}.json"
                );
            };
            assert!(
                state_slots_match(expected_state, &wasm_state),
                "{name}: equilibrium state diverges: expected {expected_state:?}, wasm {wasm_state:?}"
            );
            state_checked += 1;
            continue;
        }
        // Terminating shape: the exit code is the cross-backend observable.
        let native = build(fixture, &native_dir, None);
        let native_exit = run_native(&native);
        if native_exit != wasm_exit {
            divergences.push(format!(
                "{name}: native exit {native_exit} != wasm exit {wasm_exit}"
            ));
        }
        if let Some(expected_state) = meta.and_then(|m| m.state) {
            assert!(
                state_slots_match(&expected_state, &wasm_state),
                "{name}: final state diverges: expected {expected_state:?}, wasm {wasm_state:?}"
            );
            state_checked += 1;
        }
    }
    for note in &notes {
        eprintln!("note: {note}");
    }
    let _ = std::fs::remove_dir_all(&scratch);
    assert!(
        divergences.is_empty(),
        "wasm32/native divergence in {} of {} fixture(s) ({} with state sink, {} equilibrium):\n{}",
        divergences.len(),
        checked,
        state_checked,
        equilibrium,
        divergences.join("\n")
    );
}

/// 2026-12-18 (GAP-07): browser/webstack `Int` is i32 and the `.rbv` target
/// selects prelude-web (`cast_portable`). The fixture pins digit parsing plus
/// i32 saturation without forcing native i64 to use i32 bounds.
#[test]
fn webstack_string_to_int_uses_target_width_bounds() {
    if !wasm_available() {
        eprintln!("wasm32 cast gate: skipped (node, llc or wasm-ld unavailable)");
        return;
    }
    let scratch = std::env::temp_dir().join(format!("briev-webstack-cast-{}", std::process::id()));
    let wasm_dir = scratch.join("wasm");
    std::fs::create_dir_all(&wasm_dir).expect("create cast wasm dir");
    let harness = scratch.join("harness.mjs");
    std::fs::write(&harness, NODE_HARNESS).expect("write cast harness");

    let fixture = Path::new("tests/fixtures/webstack/string_to_int_i32.rbv");
    let wasm = build(fixture, &wasm_dir, Some("webstack"));
    let (exit, _) = run_wasm(&harness, &wasm);
    assert_eq!(
        exit,
        0,
        "i32 parsing/saturation failed on webstack: {}",
        fixture.display()
    );
    let _ = std::fs::remove_dir_all(&scratch);
}

/// 2026-12-23: browser/webstack String-to-float lanes must preserve the sign
/// of negative zero and negative exponent underflow/overflow, matching the
/// native `cast_lanes.bv` parser.
#[test]
fn webstack_float_parsers_preserve_negative_zero_and_exponent_sign() {
    if !wasm_available() {
        eprintln!("wasm32 float-parse gate: skipped (node, llc or wasm-ld unavailable)");
        return;
    }
    let source = r#"let done: Int = 0;

defn signed_zero32(s: String) -> Bool {
    let v: Float = s as Float;
    term (1.0 / v) < 0.0;
};

defn signed_zero64(s: String) -> Bool {
    let v: Float64 = s as Float64;
    term ((1.0 as Float64) / v) < 0.0;
};

defn failures() -> Int {
    let n: Int = 0;
    when !signed_zero32("-0") { n = n + 1; };
    when !signed_zero32("-0.0") { n = n + 1; };
    when !signed_zero32("-1e-50") { n = n + 1; };
    when !signed_zero64("-0") { n = n + 1; };
    when !signed_zero64("-0.0") { n = n + 1; };
    when !signed_zero64("-1e-400") { n = n + 1; };
    when !(("-1e50" as Float) < 0.0) { n = n + 1; };
    when !(("-1e400" as Float64) < 0.0) { n = n + 1; };
    when signed_zero32("0") { n = n + 1; };
    when signed_zero32("1e-50") { n = n + 1; };
    when signed_zero64("0") { n = n + 1; };
    when signed_zero64("1e-400") { n = n + 1; };
    when ("1e50" as Float) < 0.0 { n = n + 1; };
    when ("1e400" as Float64) < 0.0 { n = n + 1; };
    term n;
};

node entry [done == 0][done == 1] {
    done = 1;
    endprogram failures();
};
"#;
    let (exit, _) = run_rbv_source("float-parse-sign", source);
    assert_eq!(
        exit, 0,
        "webstack String-to-float parser lost a negative zero or exponent sign"
    );
}

/// Compile one `.rbv` source through the webstack backend and run it via the
/// same Node host contract as the parity fixtures. Each test gets a unique
/// scratch root so nextest's concurrent processes cannot collide.
fn run_rbv_source(stem: &str, source: &str) -> (i32, Vec<i64>) {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let scratch = std::env::temp_dir().join(format!(
        "briev-webstack-{stem}-{}-{nanos}",
        std::process::id()
    ));
    let wasm_dir = scratch.join("wasm");
    std::fs::create_dir_all(&wasm_dir).expect("create webstack scratch dir");
    let fixture = scratch.join(format!("{stem}.rbv"));
    std::fs::write(&fixture, source).expect("write .rbv fixture");
    let harness = scratch.join("harness.mjs");
    std::fs::write(&harness, NODE_HARNESS).expect("write webstack harness");
    let wasm = build(&fixture, &wasm_dir, Some("webstack"));
    let result = run_wasm(&harness, &wasm);
    let _ = std::fs::remove_dir_all(&scratch);
    result
}

/// 2026-12-18 (GAP-08): the iterative JSON parser must stay on one wasm
/// stack frame. This is the exact 512-instruction canonical project shape
/// that previously trapped near 254 entries in Chromium.
#[test]
fn webstack_json_parser_handles_512_instruction_project() {
    if !wasm_available() {
        eprintln!("wasm32 JSON gate: skipped (node, llc or wasm-ld unavailable)");
        return;
    }
    let instructions = (0..512)
        .map(|i| {
            format!(
                r#"{{"id":"{}","op":"mov","args":[{{"reg":"r0"}},{{"imm":"{}"}}],"overrides":{{}}}}"#,
                3 + i,
                i % 10
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    let payload = format!(
        r#"{{"schema":1,"nextId":"{}","entry":"2","modules":[{{"id":"1","name":"main","bodies":[{{"id":"2","kind":"entry","name":"shipment","exit":"ret","instructions":[{}]}}]}}],"profiles":[],"fixtures":[],"assets":[]}}"#,
        512 + 3,
        instructions
    );
    let escaped = payload.replace('\\', "\\\\").replace('"', "\\\"");
    let mut source = String::from("import \"std/json.bv\";\nlet done: Int = 0;\n");
    source.push_str(&format!("let payload: String = \"{escaped}\";\n"));
    source.push_str(
        "node entry [done == 0][done == 1] {\n\
         \x20   done = 1;\n\
         \x20   let parsed: Result<JsonValue,String> = json_parse(payload);\n\
         \x20   when is_ok(parsed) { endprogram 0; };\n\
         \x20   endprogram 1;\n\
         };\n",
    );
    let (exit, _) = run_rbv_source("json-512", &source);
    assert_eq!(exit, 0, "512-instruction JSON parse trapped or failed");
}

/// 2026-12-18 (GAP-08): a statement-level `match` is an expression statement,
/// not a tail expression. Its explicit `term` exits are still tail edges and
/// must be lowered to a loop, or deep recursion exhausts the wasm stack.
#[test]
fn webstack_statement_match_tail_recursion_loops_without_stack_growth() {
    if !wasm_available() {
        eprintln!("wasm32 tail gate: skipped (node, llc or wasm-ld unavailable)");
        return;
    }
    let source = r#"let done: Int = 0;
defn ping(n: Int) -> Int {
  match n {
    0 => { term 0; },
    _ => { term ping(n - 1); },
  };
};
node entry [done == 0][done == 1] {
  done = 1;
  endprogram ping(50000);
};
"#;
    let (exit, _) = run_rbv_source("match-tail-loop", source);
    assert_eq!(exit, 0, "statement-match tail recursion did not loop");
}

/// Behavioral wasm32 regression for #314: by-value struct parameters must
/// propagate their exact field values through two distinct helper functions.
#[test]
fn webstack_by_value_struct_parameters_propagate_through_two_functions() {
    if !wasm_available() {
        eprintln!("wasm32 struct-param gate: skipped (node, llc or wasm-ld unavailable)");
        return;
    }
    let source = r#"struct Inner { x: Int; }
struct Outer { inner: Inner; value: Int; }

defn build_a(inner: Inner, value: Int) -> Outer {
    term Outer { inner: inner, value: value };
};

defn build_b(inner: Inner, value: Int) -> Outer {
    term Outer { inner: inner, value: value };
};

node entry [beginprogram][true] {
    let first_inner: Inner = Inner { x: 1 };
    let first: Outer = build_a(first_inner, 2);
    let second_inner: Inner = Inner { x: 3 };
    let second: Outer = build_b(second_inner, 4);
    let result: Int = first.inner.x + first.value * 2 + second.inner.x * 4 + second.value * 8;
    endprogram result;
};
"#;
    let (exit, _) = run_rbv_source("struct-param-two-functions", source);
    assert_eq!(
        exit, 49,
        "by-value struct parameters lost a field value across two functions"
    );
}

/// 2026-12-21 (#332 follow-up): widening after a native-word truncation
/// loses the high bits. Compare with arithmetic widened before multiplication.
#[test]
fn webstack_int64_literals_match_widened_arithmetic() {
    if !wasm_available() {
        eprintln!("wasm32 literal gate: skipped (node, llc or wasm-ld unavailable)");
        return;
    }
    let source = r#"let done: Int = 0;
defn wide() -> Int64 { term 4294967296 as Int64; };
defn negative() -> Int64 { term (-4294967297) as Int64; };
defn minimum() -> Int { term -2147483648; };
defn largest() -> UInt32 { term 4294967295 as UInt32; };
node entry [done == 0][done == 1] {
    done = 1;
    let expected: Int64 = (65536 as Int64) * (65536 as Int64);
    when wide() != expected { endprogram 41; };
    when negative() != (0 as Int64) - expected - (1 as Int64) { endprogram 42; };
    when minimum() != -2147483647 - 1 { endprogram 43; };
    when (largest() as Int) != -1 { endprogram 44; };
    endprogram 7;
};
"#;
    let (exit, _) = run_rbv_source("int64-literal", source);
    assert_eq!(exit, 7, "explicit integer literal lost precision");
}

/// Portable replay of #332: direct wide signed literals and widening after
/// bounded native-word arithmetic must each retain their exact value.
#[test]
fn portable_int64_literal_and_post_arithmetic_widening_replay() {
    if !wasm_available() {
        eprintln!("wasm32 literal replay gate: skipped (node, llc or wasm-ld unavailable)");
        return;
    }
    let source = r#"let done: Int = 0;
defn wide_positive() -> Int64 { term 4294967296 as Int64; };
defn wide_negative() -> Int64 { term (-4294967297) as Int64; };
defn widened_arithmetic() -> Int64 { term ((-2147483647) - 1) as Int64; };
node entry [done == 0][done == 1] {
    done = 1;
    let one: Int64 = 1 as Int64;
    let expected_wide: Int64 = (65536 as Int64) * (65536 as Int64);
    when wide_positive() != expected_wide { endprogram 41; };
    when wide_negative() != (0 as Int64) - expected_wide - one { endprogram 42; };
    when widened_arithmetic() != (0 as Int64) - (2147483647 as Int64) - one { endprogram 43; };
    endprogram 7;
};
"#;
    replay_native_and_wasm("int64_literal_post_widening", source, 7);
}

/// 2026-12-18 (GAP-08): an sret helper called inside a tail loop must use an
/// entry-block result slot, not an in-loop `alloca` that decrements the wasm
/// stack pointer every iteration.
#[test]
fn webstack_tail_loop_keeps_nested_sret_slots_static() {
    if !wasm_available() {
        eprintln!("wasm32 sret gate: skipped (node, llc or wasm-ld unavailable)");
        return;
    }
    let source = r#"import "std/result.bv";
obj Frame { value: Int; pos: Int; };
let done: Int = 0;
defn helper(n: Int) -> Result<Frame,String> { term Ok(Frame { value: n, pos: 0 }); };
defn ping(n: Int) -> Int {
  when n <= 0 { term 0; };
  when n > 0 {
    let r: Result<Frame,String> = helper(n);
    when is_err(r) { term -1; };
  };
  term ping(n - 1);
};
node entry [done == 0][done == 1] {
  done = 1;
  endprogram ping(20000);
};
"#;
    let (exit, _) = run_rbv_source("sret-tail-loop", source);
    assert_eq!(
        exit, 0,
        "tail loop with nested sret call exhausted its stack"
    );
}

/// 2026-12-18 (GAP-09): a match-bound static-struct payload must record its
/// boxed-word width before being marshaled to a stateless defn's ptr ABI.
#[test]
fn webstack_match_bound_struct_payload_marshals_to_stateless_call() {
    if !wasm_available() {
        eprintln!("wasm32 ABI gate: skipped (node, llc or wasm-ld unavailable)");
        return;
    }
    let source = r#"struct S { a: Int; b: String; }
enum R { Ok(S), Err(Int) }
defn mk(flag: Int) -> R {
  when flag == 0 { term Err(1); };
  term Ok(S { a: flag, b: "x" });
};
defn useS(s: S) -> Int { term s.a; };
defn run(flag: Int) -> Int {
  term match mk(flag) {
    Ok(s) => useS(s),
    Err(_) => 0,
  };
};
let done: Int = 0;
node entry [done == 0][done == 1] {
  done = 1;
  when run(7) == 7 { endprogram 0; };
  endprogram 1;
};
"#;
    let (exit, _) = run_rbv_source("match-struct-call", source);
    assert_eq!(
        exit, 0,
        "match-bound struct payload call returned wrong value"
    );
}

/// 2026-12-18 (GAP-09): a match-tail returning a struct through a stateless
/// helper must keep the handle word representation valid end to end.
#[test]
fn webstack_match_tail_struct_return_keeps_handle_width() {
    if !wasm_available() {
        eprintln!("wasm32 struct-tail gate: skipped (node, llc or wasm-ld unavailable)");
        return;
    }
    let source = r#"struct S { a: Int; b: String; }
enum R { Ok(S), Err(Int) }
defn mk(flag: Int) -> R {
  when flag == 0 { term Err(1); };
  term Ok(S { a: flag, b: "x" });
};
defn pass(s: S) -> S { term s; };
defn recover(flag: Int) -> S {
  term match mk(flag) {
    Ok(s) => pass(s),
    Err(_) => S { a: 0, b: "" },
  };
};
let done: Int = 0;
node entry [done == 0][done == 1] {
  done = 1;
  let value: S = recover(7);
  when value.a == 7 { endprogram 0; };
  endprogram 1;
};
"#;
    let (exit, _) = run_rbv_source("match-tail-struct", source);
    assert_eq!(exit, 0, "match-tail struct return lost its value");
}

/// 2026-12-18 (GAP-09): after a defn leaves `%t0` in `let_binding_allocas`, a
/// following callable txn bound to the same reused register name must not read
/// the call result through `load ptr` as if it were a stack slot.
#[test]
fn webstack_callable_txn_reset_clears_stale_local_binding_allocas() {
    if !wasm_available() {
        eprintln!("wasm32 txn-reset gate: skipped (node, llc or wasm-ld unavailable)");
        return;
    }
    let source = r#"defn prime(n: Int) -> Int {
  let x: Int = 0;
  when n > 0 { x = n; };
  term x;
};
defn getText() -> String { term "copy-1"; };
let active: String = "main";
let done: Int = 0;
txn boot() [true][done >= 0] {
  let stored: String = getText();
  when stored::Length > 0 { active = stored; };
  done = 1;
  term;
};
node entry [done == 0][done == 1] {
  boot();
  when active::Length == 6 { endprogram 0; };
  endprogram 1;
};
"#;
    let (exit, _) = run_rbv_source("txn-stale-alloca", source);
    assert_eq!(exit, 0, "callable txn read a stale binding alloca");
}

/// 2026-12-18 (GAP-09): a transaction whose only state write is conditional
/// must still commit that write; a prior stale-alloca collision shifted the
/// register numbering and made the write disappear.
#[test]
fn webstack_conditional_transaction_write_is_committed() {
    if !wasm_available() {
        eprintln!("wasm32 txn-write gate: skipped (node, llc or wasm-ld unavailable)");
        return;
    }
    let source = r#"defn makeSnapshot(text: String) -> String {
  when text::Length == 0 { term "err|empty"; };
  term "ok\n";
};
defn statusKind(text: String) -> String {
  when text[0:3] == "err" { term "err"; };
  term "ok";
};
let notice: String = "";
let done: Int = 0;
txn apply() [true][done >= 0] {
  let snapshot: String = makeSnapshot("");
  let kind: String = statusKind(snapshot);
  when kind == "err" { notice = "Import rejected: " + snapshot; };
  term;
};
node entry [done == 0][done == 1] {
  apply();
  done = 1;
  when notice::Length > 0 { endprogram 0; };
  endprogram 1;
};
"#;
    let (exit, _) = run_rbv_source("txn-conditional-write", source);
    assert_eq!(exit, 0, "conditional transaction write was not committed");
}

/// M6: explicit signed 32-to-64-bit widening must replay the same
/// independent result through native and wasm for both HIR emitters.
#[test]
fn explicit_signed_wide_cast_matches_native_and_wasm_for_both_hir_emitters() {
    if !wasm_available() {
        eprintln!("wasm32 signed-cast gate: skipped (node, llc or wasm-ld unavailable)");
        return;
    }
    let source = r#"let done: Int = 0;
defn widen_signed(value: Int32) -> Int64 {
    term value as Int64;
};
node entry [done == 0][done == 1] {
    done = 1;
    let minus_one: Int32 = -1;
    let minimum: Int32 = -2147483648;
    let maximum: Int32 = 2147483647;
    when widen_signed(minus_one) != (0 as Int64) - (1 as Int64) { endprogram 41; };
    when widen_signed(minimum) != (0 as Int64) - (2147483648 as Int64) { endprogram 42; };
    when widen_signed(maximum) != (2147483647 as Int64) { endprogram 43; };
    endprogram 73;
};
"#;
    replay_native_and_wasm("signed_wide_cast", source, 73);
}

/// #314 also covers a later parameter copied into a non-leading field.
/// Weight the fields differently so exchanging them changes the exit code.
#[test]
fn later_struct_parameter_preserves_second_field() {
    if !wasm_available() {
        eprintln!("wasm32 struct-param gate: skipped (node, llc or wasm-ld unavailable)");
        return;
    }
    let source = r#"struct Inner { x: Int; }
struct Outer { value: Int; inner: Inner; }

defn build(value: Int, inner: Inner) -> Outer {
    term Outer { value: value, inner: inner };
}

node entry [beginprogram][true] {
    let inner: Inner = Inner { x: 13 };
    let outer: Outer = build(5, inner);
    endprogram outer.value + outer.inner.x * 2;
}
"#;
    replay_native_and_wasm("second_struct_param", source, 31);
}

/// #332: unwrap a nested payload in a global initializer before firing.
#[test]
fn result_unwrap_during_boot_preserves_nested_seed() {
    if !wasm_available() {
        eprintln!("wasm32 boot gate: skipped (node, llc or wasm-ld unavailable)");
        return;
    }
    let source = r#"import "std/result.bv";
struct Frame { seed: UInt32; };
struct Nested { frame: Frame; };
defn max_from_seed(seed: UInt32) -> UInt32 {
    let result: Result<Nested, Int64> = Ok(Nested { frame: Frame { seed: seed } });
    let nested: Nested = unwrap(result);
    let local_seed: UInt32 = nested.frame.seed;
    term (local_seed * (65536 as UInt32)) + local_seed;
};
defn widen(value: UInt32) -> Int64 {
    term value as Int64;
};
defn widen_unsigned(value: UInt32) -> UInt64 { term value as UInt64; }
defn narrow(value: Int64) -> UInt32 { term value as UInt32; }
let done: Int = 0;
let maximum: UInt32 = max_from_seed(65535 as UInt32);
node entry [done == 0][done == 1] {
    done = 1;
    let one: UInt32 = 1;
    let below: Int64 = widen(maximum);
    let bound: Int64 = below + widen(one);
    when below != (65536 as Int64) * (65536 as Int64) - (1 as Int64) { endprogram 81; };
    when bound != (65536 as Int64) * (65536 as Int64) { endprogram 82; };
    when bound - below != (1 as Int64) { endprogram 83; };
    when (widen_unsigned(maximum) as Int64) != below { endprogram 84; };
    when narrow(bound + widen(one)) != one { endprogram 85; };
    endprogram 91;
};
"#;
    replay_native_and_wasm("result_unwrap_boot_bound", source, 91);
}

/// #332: boot unwraps a successful nested Result carrying a padded framebuffer.
#[test]
fn nested_result_unwrap_during_boot_preserves_padded_framebuffer() {
    if !wasm_available() {
        eprintln!("wasm32 nested boot gate: skipped (node, llc or wasm-ld unavailable)");
        return;
    }
    let source = r#"import "std/result.bv";
struct Framebuffer {
    width: UInt32;
    stride: UInt64;
    height: UInt32;
    checksum: UInt32;
};
defn make_framebuffer(seed: UInt32) -> Result<Result<Framebuffer, Int64>, Int64> {
    let fb: Framebuffer = Framebuffer {
        width: seed,
        stride: (seed as UInt64) * (65536 as UInt64) + (3 as UInt64),
        height: seed + (2 as UInt32),
        checksum: seed * (3 as UInt32),
    };
    term Ok(Ok(fb));
};
let done: Int = 0;
let nested: Result<Result<Framebuffer, Int64>, Int64> = make_framebuffer(7 as UInt32);
let inner: Result<Framebuffer, Int64> = unwrap(nested);
let boot_fb: Framebuffer = unwrap(inner);
node entry [done == 0][done == 1] {
    done = 1;
    when boot_fb.width != (7 as UInt32) { endprogram 71; };
    when boot_fb.stride != (7 as UInt64) * (65536 as UInt64) + (3 as UInt64) { endprogram 72; };
    when boot_fb.height != (9 as UInt32) { endprogram 73; };
    when boot_fb.checksum != (21 as UInt32) { endprogram 74; };
    endprogram 93;
};
"#;
    replay_native_and_wasm("nested_result_padded_framebuffer_boot", source, 93);
}

/// #332: a 32-bit exclusive 2^32 bound needs widening before the add.
#[test]
fn uint32_exclusive_bound_widens_operands_before_add() {
    if !wasm_available() {
        eprintln!("wasm32 exclusive-bound gate: skipped (node, llc or wasm-ld unavailable)");
        return;
    }
    let source = r#"let done: Int = 0;
defn widen(value: UInt32) -> Int64 {
    term value as Int64;
};
defn widen_unsigned(value: UInt32) -> UInt64 { term value as UInt64; }
defn narrow(value: Int64) -> UInt32 { term value as UInt32; }
node entry [done == 0][done == 1] {
    done = 1;
    let one: UInt32 = 1;
    let max: UInt32 = 4294967295 as UInt32;
    let below: Int64 = widen(max);
    let bound: Int64 = below + widen(one);
    when below != (65536 as Int64) * (65536 as Int64) - (1 as Int64) { endprogram 81; };
    when bound != (65536 as Int64) * (65536 as Int64) { endprogram 82; };
    when bound - below != (1 as Int64) { endprogram 83; };
    when (widen_unsigned(max) as Int64) != below { endprogram 84; };
    when narrow(bound + widen(one)) != one { endprogram 85; };
    endprogram 91;
};
"#;
    replay_native_and_wasm("uint32_exclusive_bound", source, 91);
}

/// Intermediate widths required by float_fmt, isolated from its native-word ABI.
#[test]
fn decimal_width_controls_match_exact_arithmetic() {
    if !wasm_available() {
        eprintln!("wasm32 decimal gate: skipped (node, llc or wasm-ld unavailable)");
        return;
    }
    let source = r#"node entry [beginprogram][true] {
    let billion: Int64 = 1000000000 as Int64;
    when billion * billion != (1000000000000000000 as Int64) { endprogram 41; }
    when billion * (10 as Int64) != (10000000000 as Int64) { endprogram 42; }
    let limb: Int64 = 67108864 as Int64;
    when limb * limb + (1 as Int64) != (4503599627370497 as Int64) { endprogram 43; }
    endprogram 7;
}"#;
    replay_native_and_wasm("decimal_width", source, 7);
}

/// Parameter order and asymmetric by-value field widths must preserve
/// projections on native and wasm32 across both HIR emitters.
#[test]
fn by_value_product_order_preserves_narrow_and_word_projections() {
    if !wasm_available() {
        eprintln!("wasm32 product-order gate: skipped (node, llc or wasm-ld unavailable)");
        return;
    }
    let source = r#"struct Mixed { narrow: Int32; word: Int; }

defn narrow_projection(offset: Int, mixed: Mixed) -> Int {
    term (mixed.narrow as Int) + offset;
}

defn word_projection(mixed: Mixed, offset: Int) -> Int {
    term mixed.word + offset;
}

node entry [beginprogram][true] {
    let mixed: Mixed = Mixed { narrow: 7, word: 40 };
    let narrow_result: Int = narrow_projection(2, mixed);
    let word_result: Int = word_projection(mixed, 3);
    endprogram narrow_result * 2 + word_result;
};
"#;
    replay_native_and_wasm("by_value_product_order", source, 61);
}

/// Narrowing `value & 255` to an 8-bit range must retain unsigned guard
/// ordering at its representable 255 bound. The exit codes separate signed
/// misordering (41) from an elided guard (7) on both native and WASM.
#[test]
fn narrowed_byte_boundary_guard_is_observable_native_and_wasm() {
    if !wasm_available() {
        eprintln!("wasm32 narrowed-boundary gate: skipped (node, llc or wasm-ld unavailable)");
        return;
    }
    let source = r#"defn classify_mask(value: Int) -> Int {
    let masked: Int = value & 255;
    when masked < 1 { term 1; };
    when masked > 0 { term 2; };
    term 7;
};
node entry [beginprogram][true] {
    let observed: Int = classify_mask(255);
    when observed == 1 { endprogram 41; };
    when observed == 2 { endprogram 42; };
    endprogram 7;
};
"#;
    replay_native_and_wasm("narrowed_byte_boundary_guard", source, 42);
}

#[test]
fn swapped_projection_arguments_preserve_both_returned_values() {
    if !wasm_available() {
        eprintln!("wasm32 swapped projection skipped (node, llc or wasm-ld unavailable)");
        return;
    }
    let source = r#"
        struct Inner { x: Int; }
        struct Outer { inner: Inner; other: Inner; value: Int; }

        defn build(inner: Inner, other: Inner, value: Int) -> Outer {
            term Outer { inner: inner, other: other, value: value };
        };

        node main [beginprogram][true] {
            let left: Inner = Inner { x: 7 };
            let right: Inner = Inner { x: 9 };
            let forward: Outer = build(left, right, 9);
            let reverse: Outer = build(right, left, 9);
            let result: Int = forward.inner.x + 2 * forward.other.x + 4 * reverse.inner.x + 8 * reverse.other.x;
            endprogram result;
        };
    "#;
    // Observe both calls after the second return, including the first outer value.
    replay_native_and_wasm("swapped_projection", source, 117);
}

#[test]
fn weighted_by_value_projection_matches_with_nested_result() {
    if !wasm_available() {
        eprintln!("wasm32 weighted projection gate: skipped (node, llc or wasm-ld unavailable)");
        return;
    }
    let source = r#"struct Weighted {
    narrow: Int32;
    word: Int;
}

struct WeightedResult {
    total: Int;
    nested: Weighted;
}

defn weighted_narrow(weight: Int, value: Weighted) -> Int {
    term ((value.narrow as Int) * weight) + value.word;
}

defn weighted_word(value: Weighted, weight: Int32) -> Int {
    term (value.word * (weight as Int)) + (value.narrow as Int);
}

defn build_weighted(left: Int, right: Int32, value: Weighted) -> WeightedResult {
    term WeightedResult {
        total: weighted_narrow(left, value) + weighted_word(value, right),
        nested: Weighted { narrow: value.narrow, word: value.word + left }
    };
}

node entry [beginprogram][true] {
    let seed: Weighted = Weighted { narrow: 3, word: 5 };
    let result: WeightedResult = build_weighted(7, 4 as Int32, seed);
    let nested: Weighted = result.nested;
    endprogram result.total + (nested.narrow as Int) + nested.word;
};
"#;
    replay_native_and_wasm("weighted_by_value_projection", source, 64);
}

fn replay_native_and_wasm(stem: &str, source: &str, expected: i32) {
    let scratch = tempfile::tempdir().unwrap();
    let fixture = scratch.path().join(format!("{stem}.bv"));
    std::fs::write(&fixture, source).unwrap();
    let harness = scratch.path().join("harness.mjs");
    std::fs::write(&harness, NODE_HARNESS).unwrap();

    for hir in ["0", "1"] {
        let native_dir = scratch.path().join(format!("native-{hir}"));
        let wasm_dir = scratch.path().join(format!("wasm-{hir}"));
        std::fs::create_dir_all(&native_dir).unwrap();
        std::fs::create_dir_all(&wasm_dir).unwrap();
        let native = build_with_hir(&fixture, &native_dir, None, Some(hir));
        let wasm = build_with_hir(&fixture, &wasm_dir, Some("webstack"), Some(hir));
        let native_exit = run_native(&native);
        let (wasm_exit, _) = run_wasm(&harness, &wasm);
        assert_eq!(
            native_exit, expected,
            "native {stem} failed for BRIEV_HIR_EMIT={hir}"
        );
        assert_eq!(
            wasm_exit, expected,
            "wasm {stem} failed for BRIEV_HIR_EMIT={hir}"
        );
    }
}

/// Slot values are declared in `state_layout` table order and compared
/// positionally — the table rows are ordered by field handle, which both
/// the emitter and the harness read in the same order.
fn state_slots_match(expected: &[i64], actual: &[i64]) -> bool {
    expected.len() == actual.len() && expected.iter().zip(actual).all(|(e, a)| e == a)
}

/// Struct and tuple projections must retain value width through returns and
/// parameters on wasm32.
#[test]
fn nested_struct_and_tuple_projections_preserve_width_across_calls() {
    if !wasm_available() {
        eprintln!("wasm32 projection gate: skipped (node, llc or wasm-ld unavailable)");
        return;
    }
    let nested = r#"struct Leaf { value: Int; }
struct Holder { tag: Int; leaf: Leaf; }

defn make() -> Leaf { term Leaf { value: 2 }; }
defn wrap_leaf(tag: Int, leaf: Leaf) -> Holder { term Holder { tag: tag, leaf: leaf }; }
defn unpack(holder: Holder) -> Leaf { term holder.leaf; }

node entry [beginprogram][true] {
    let result: Leaf = unpack(wrap_leaf(5, make()));
    endprogram result.value;
};
"#;
    replay_native_and_wasm("nested_struct_projection_width", nested, 2);

    let tuple = r#"struct Leaf { value: Int; }

defn make() -> Leaf { term Leaf { value: 3 }; }
defn pair_up() -> (Int, Leaf) { term (5, make()); }
defn take(pair: (Int, Leaf)) -> Leaf { term pair.1; }

node entry [beginprogram][true] {
    let result: Leaf = take(pair_up());
    endprogram result.value;
};
"#;
    replay_native_and_wasm("tuple_projection_width", tuple, 3);
}

/// High-bit signed and unsigned tuple elements must sign- and zero-extend
/// independently through argument projections and returned tuple projections.
#[test]
fn high_bit_signed_unsigned_tuple_boxing_matches_native_and_wasm() {
    if !wasm_available() {
        eprintln!("wasm32 tuple-boxing gate: skipped (node, llc or wasm-ld unavailable)");
        return;
    }
    let source = r#"defn make_pair() -> (Int32, UInt32) {
    let signed: Int32 = -2147483648;
    let unsigned: UInt32 = 4294967295 as UInt32;
    term (signed, unsigned);
}

defn signed_arg(pair: (Int32, UInt32)) -> Int64 {
    term pair.0 as Int64;
}

defn unsigned_arg(pair: (Int32, UInt32)) -> Int64 {
    term pair.1 as Int64;
}

node entry [beginprogram][true] {
    let pair: (Int32, UInt32) = make_pair();
    let from_signed_arg: Int64 = signed_arg(pair);
    let from_unsigned_arg: Int64 = unsigned_arg(pair);
    let from_signed_return: Int64 = pair.0 as Int64;
    let from_unsigned_return: Int64 = pair.1 as Int64;
    when from_signed_arg != (0 as Int64) - (2147483648 as Int64) { endprogram 41; };
    when from_unsigned_arg != (65536 as Int64) * (65536 as Int64) - (1 as Int64) { endprogram 42; };
    when from_signed_return != (0 as Int64) - (2147483648 as Int64) { endprogram 43; };
    when from_unsigned_return != (65536 as Int64) * (65536 as Int64) - (1 as Int64) { endprogram 44; };
    endprogram 97;
};
"#;
    replay_native_and_wasm("high_bit_signed_unsigned_tuple_boxing", source, 97);
}

/// Shadowed enum payloads and tuple-destructured bindings must carry their
/// payload/projection types into casts on native and wasm32 across both HIR
/// emitters.
#[test]
fn shadowed_enum_payload_and_tuple_casts_match_backends() {
    if !wasm_available() {
        eprintln!("wasm32 shadowed-payload gate: skipped (node, llc or wasm-ld unavailable)");
        return;
    }
    let source = r#"enum Choice { Whole(Int), Real(Float) };

defn select(choice: Choice, number: Bool) -> Int {
    term match choice {
        Whole(number) => number as Int,
        Real(number) => number as Int
    };
};

defn tuple_casts(number: Bool, pair: (Int64, UInt32)) -> Int {
    let (number, other) = pair;
    term (number as Int) + (other as Int);
};

node entry [beginprogram][true] {
    let choice: Choice = Whole(7);
    let selected: Int = select(choice, true);
    let projected: Int = tuple_casts(true, (5 as Int64, 2 as UInt32));
    endprogram selected + projected;
};
"#;
    replay_native_and_wasm("shadowed_enum_payload_and_tuple_casts", source, 14);
}

#[test]
fn webstack_rejects_out_of_domain_integer_literals() {
    if !wasm_available() {
        eprintln!("wasm32 literal gate: skipped (node, llc or wasm-ld unavailable)");
        return;
    }
    for (ty, expr, reason) in [
        ("Int", "4294967296 as Int", "signed 32-bit"),
        ("Int32", "(-2147483649) as Int32", "signed 32-bit"),
        ("UInt32", "4294967296 as UInt32", "unsigned 32-bit"),
        ("Int8", "128 as Int8", "signed 8-bit"),
    ] {
        let scratch = tempfile::tempdir().unwrap();
        let fixture = scratch.path().join("outside.rbv");
        let source = format!(
            "defn outside() -> {ty} {{ term {expr}; }};\nlet done: Int = 0;\nnode entry [done == 0][done == 1] {{ done = 1; endprogram outside() as Int; }};"
        );
        std::fs::write(&fixture, source).unwrap();
        let output = Command::new(brievc())
            .arg("build")
            .arg(fixture)
            .args(["--backend", "webstack", "--out"])
            .arg(scratch.path())
            .output()
            .unwrap();
        let diagnostics = String::from_utf8_lossy(&output.stderr);
        assert!(
            !output.status.success() && diagnostics.contains(reason),
            "{expr}: {diagnostics}"
        );
    }
}
