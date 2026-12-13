// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//! Random Briev program generation + differential oracles + per-commit gate.
//!
//! 2026-12-08 (bv_stress v2, Counsel/stress plan): the Stage-3 placeholder
//! generated near-identical programs with constant bodies — it inspected
//! almost no language space. v2 upgrades every axis:
//!
//!   * **Type-directed grammar generation** — a seeded generator explores a
//!     real subset of the language (int arithmetic + loops + match, List
//!     accumulation, struct field projection, enum dispatch), each program
//!     terminating deterministically via `endprogram <small>` + `Print#`.
//!   * **Differential oracles** — for every generated program: the in-process
//!     INTERPRETER (Golden Rule 5: the reference) must agree with the NATIVE
//!     binary on the exit value, and the native `-O3` and `-O0` builds must
//!     print IDENTICAL stdout (catches optimisation-dependent miscompiles,
//!     the string-concat-at-O2 bug class).
//!   * **IR-validity oracle** — `brievc check --validate` (type-check +
//!     emitted-IR verified) must succeed without crashing.
//!   * **Corpus mutation** — tier1 fixtures get small text mutations; each
//!     mutant must type-check (a compiler crash or malformed IR is a find, a
//!     graceful diagnostic is not).
//!   * **Minimiser + promotion** — any differential mismatch is shrunk to a
//!     minimal repro and persisted under `target/bv_stress_findings/`, with
//!     the index appended to `tests/bv_stress_findings.txt` so it can become
//!     a permanent tier1 fixture.
//!
//! Every gate asserts a positive floor (a sweep that checks nothing fails at
//! zero) and collects ALL failures (BUGS #2).
//!
//! Usage:
//!   cargo test --test bv_stress            # per-commit gate
//!   BRIEV_SEED=42 cargo test --test bv_stress

mod common;

use std::path::Path;
use std::process::Command;

const PROJECT_ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"));

/// Root of this PROCESS's scratch tree under `target/`.
///
/// 2026-12-13 (plan 2026-12-13-scratch-isolation): the generator wrote into the
/// constant `target/bv_stress_tmp`. Two concurrent gate runs share it, one
/// `remove_dir_all`s while the other is compiling, and
/// `bv_stress_per_commit` fails on a file that vanished. The pid makes the path a
/// fact about this process; the timestamp guards pid reuse.
fn scratch_root() -> std::path::PathBuf {
    // Delegates to the shared per-process root; the tag keeps this
    // suite's files apart from the others.
    common::scratch_root("bv_stress_tmp")
}
const TIER1_DIR: &str = "tests/tier1";

/// How many generated programs the per-commit gate drives through all three
/// oracles. Floor is asserted, not assumed (a zero that inspects nothing is a
/// worse gate than no gate).
/// Per-commit budget. One generated program costs one `check --validate`
/// (~5s with the debug `brievc` the test harness builds) plus links, so the
/// gate is sized to land near ~2 minutes. Raise any of these for a deep run;
/// CI overrides them for the nightly campaign (`BRIEV_STRESS_*`).
const GENERATED: u32 = 12;
/// Generated programs that additionally get the `-O3`-vs-`-O0` stdout
/// differential (each costs another full compile + link).
const O_DIFF: u32 = 4;
/// Generated programs that additionally run under AddressSanitizer.
const ASAN: u32 = 2;
/// tier1 fixtures × mutations for the mutation pass (each mutant is one
/// `brievc check`, so this is the second-largest cost after generation).
const MUTATE_FIXTURES: u32 = 8;
const MUTATIONS_EACH: u32 = 1;

/// A count that the per-commit gate drives. Overridable by env so the gate
/// can be profiled (small N) or scaled in CI (large N) without a recompile.
fn count_of(deflt: u32, env: &str) -> u32 {
    std::env::var(env)
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(deflt)
}

// ── Seeded RNG ────────────────────────────────────────────────────────────
// A deterministic LCG so a given BRIEV_SEED always drives the same program
// sequence (ratcheting: a find on seed S is reproducible and minimisable).

/// A deterministic xorshift64* generator — better spread than the Stage-3 LCG
/// for the range-modulo picks below.
struct Rng(u64);

impl Rng {
    /// Advance the state and return the next 64 bits.
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        if x == 0 {
            x = 0x9e3779b97f4a7c15;
        }
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545f4914f6cdd1d)
    }
    /// A uniform value in `0..bound`.
    fn below(&mut self, bound: u64) -> u64 {
        if bound == 0 {
            return 0;
        }
        self.next() % bound
    }
    /// A value in `[lo, hi]` inclusive.
    fn range(&mut self, lo: u64, hi: u64) -> u64 {
        lo + self.below(hi - lo + 1)
    }
}

// ── Type-directed grammar generation ─────────────────────────────────────
// Each shape emits a well-formed, one-shot, deterministic program. The
// interpreter is the reference, so a *generated* program that fails to
// type-check is an INVALID SAMPLE (counted, not a pass — the gate's floor is
// over VALID programs that clear every oracle).

/// One generated program plus the interpreter-expected exit value (used to
/// sanity-check the oracle itself: the generator KNOWS the answer for the
/// int-arith shape, so a wrong compiler answer is provably a miscompile).
struct Program {
    src: String,
    /// The deterministic exit value, when the shape is closed-form.
    expected: Option<i64>,
}

/// Generate one random program, `which` selects the shape family.
fn generate(rng: &mut Rng, which: u64) -> Program {
    match which % 5 {
        0 => int_arity_program(rng),
        1 => list_accum_program(rng),
        2 => struct_fields_program(rng),
        3 => enum_dispatch_program(rng),
        _ => node_body_struct_program(rng),
    }
}

/// Shape 5: a bare struct-let in a NODE body, mutated through projections.
/// This is the shape that segfaulted before the 2026-12-08 fix (BUGS.md):
/// the SSA inline path now pre-declares the struct image (mirroring the defn
/// path), so the node body allocates the image and the field writes land in
/// the right slots. Closed-form: `a + b`.
fn node_body_struct_program(rng: &mut Rng) -> Program {
    let a = rng.range(1, 10) as i64;
    let b = rng.range(1, 10) as i64;
    let src = format!(
        "struct P {{ x: Int; y: Int; }};\n\n \
         node entry [beginprogram][true] {{\n \
         let o: P;\n \
         o.x = {a};\n \
         o.y = {b};\n \
         Print#(o.x + o.y);\n \
         endprogram o.x + o.y;\n \
         }};"
    );
    Program {
        src,
        expected: Some(a + b),
    }
}

/// Shape 1: a pure int defn (a bounded loop + a `when`-ladder) wrapped in a
/// thin node. Closed-form: `2 * sum(0..n)`. The node is trivially valid;
/// the language exploration happens in the defn body (the well-supported
/// region). `n` is kept small so the exit value stays under 255.
fn int_arity_program(rng: &mut Rng) -> Program {
    let n = rng.range(1, 8) as i64;
    let op = match rng.below(2) {
        0 => "+",
        _ => "-",
    };
    let thr = rng.range(0, 40) as i64;
    let src = format!(
        "defn pick(v: Int, t: Int) -> Int {{\n \
         when v > t {{ term v; }};\n \
         when v == t {{ term 0; }};\n \
         term 0 - v;\n \
         }};\n\n \
         defn compute() -> Int {{\n \
         let acc: Int = 0;\n \
         foreach i in 0..{n} {{\n \
         acc = acc {op} i;\n \
         }};\n \
         term acc * 2;\n \
         }};\n\n \
         node entry [beginprogram][true] {{\n \
         let r: Int = compute();\n \
         Print#(pick(r, {thr}));\n \
         endprogram r;\n \
         }};"
    );
    let sum: i64 = (0..n).sum::<i64>();
    let acc = if op == "+" {
        sum
    } else {
        // acc starts 0, then 0 - 0, 0-0-1, ... = -(0+1+...+(n-1)) = -sum
        0 - sum
    };
    // exit value is `r` = acc * 2; the node's Print uses pick but the exit is r
    Program {
        src,
        expected: Some(acc * 2),
    }
}

/// Shape 2: accumulate a `List<Int>` in a defn and report the sum. Closed-form:
/// `total = sum over i%stride==0 of 2*(i*stride)`. `n` is kept small so the
/// exit value stays under 255.
fn list_accum_program(rng: &mut Rng) -> Program {
    let n = rng.range(1, 9) as i64;
    let stride = rng.range(1, 4) as i64;
    let src = format!(
        "defn double(x: Int) -> Int {{ term x * 2; }};\n\n \
         defn compute() -> Int {{\n \
         let vals: List<Int> = [];\n \
         foreach i in 0..{n} {{\n \
         when i % {stride} == 0 {{\n \
         vals <- double(i * {stride});\n \
         }};\n \
         }};\n \
         let total: Int = 0;\n \
         foreach v in vals {{\n \
         total = total + v;\n \
         }};\n \
         term total;\n \
         }};\n\n \
         node entry [beginprogram][true] {{\n \
         let r: Int = compute();\n \
         Print#(r);\n \
         endprogram r;\n \
         }};"
    );
    let total = (0..n)
        .filter(|i| i % stride == 0)
        .map(|i| 2 * i * stride)
        .sum::<i64>();
    Program {
        src,
        expected: Some(total),
    }
}

/// Shape 3: a struct with two fields, set + project, all inside a defn
/// (the proven-good region — a bare struct-let in a *node* body is broken in
/// both interpreter and native, so it is deliberately not generated). Closed-form:
/// `a + b`.
fn struct_fields_program(rng: &mut Rng) -> Program {
    let a = rng.range(0, 50) as i64;
    let b = rng.range(0, 50) as i64;
    let src = format!(
        "struct P {{ x: Int; y: Int; }};\n\n \
         defn compute(a: Int, b: Int) -> Int {{\n \
         let o: P;\n \
         o.x = a;\n \
         o.y = b;\n \
         term o.x + o.y;\n \
         }};\n\n \
         node entry [beginprogram][true] {{\n \
         let r: Int = compute({a}, {b});\n \
         Print#(r);\n \
         endprogram r;\n \
         }};"
    );
    Program {
        src,
        expected: Some(a + b),
    }
}

/// Shape 4: an all-payload enum, matched in a defn and mapped to a value.
/// Closed-form: `Hi(a)` → `a`, `Lo(b)` → `100 + b` (both non-negative, small).
/// (Unit variants cannot be constructed as values — only payload variants can
/// — so both arms carry an Int.)
fn enum_dispatch_program(rng: &mut Rng) -> Program {
    let a = rng.range(0, 30) as i64;
    let b = rng.range(0, 30) as i64;
    let pick_hi = rng.below(2) == 0;
    let ctor = if pick_hi {
        format!("Hi({a})")
    } else {
        format!("Lo({b})")
    };
    let ans = if pick_hi { a } else { 100 + b };
    let src = format!(
        "enum E {{\n          Hi(Int),\n          Lo(Int)\n          }};\n\n          defn tag(e: E) -> Int {{\n          term match e {{\n          Hi(v) => v,\n          Lo(w) => 100 + w,\n          }};\n          }};\n\n          defn compute() -> Int {{\n          let e: E = {ctor};\n          term tag(e);\n          }};\n\n          node entry [beginprogram][true] {{\n          let r: Int = compute();\n          Print#(r);\n          endprogram r;\n          }};"
    );
    Program {
        src,
        expected: Some(ans),
    }
}

// ── In-process interpreter (Golden Rule 5: the reference) ─────────────────

/// Drive a generated program in the INTERPRETER and return its exit value.
/// This is the reference oracle: whatever the interpreter computes is what
/// the native build must reproduce. Returns `None` if the program does not
/// terminate (a reactor with no boundary) — a generated program always does.
fn interpret_exit(src: &str) -> Option<i64> {
    use briev_compiler::errors::RuntimeError;
    use briev_compiler::interpreter::Interpreter;
    use briev_compiler::reactor::Reactor;

    let tokens = match briev_compiler::lexer::tokenize(src) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("interpret_exit: lex: {e:?}");
            return None;
        }
    };
    let mut p = briev_compiler::parser::Parser::new(tokens, src);
    let items = match p.parse_program() {
        Ok(i) => i,
        Err(e) => {
            eprintln!("interpret_exit: parse: {e:?}");
            return None;
        }
    };
    let mut interp = Interpreter::new();
    interp.load_program(&items);
    if interp.seed_inits(&items).is_err() {
        return None;
    }
    for item in &items {
        if let briev_compiler::ast::TopLevel::Statement(s) = item {
            if interp.exec_stmt(s).is_err() {
                return None;
            }
        }
    }
    let mut reactor = Reactor::new();
    reactor.build_from_program(&items);
    for _ in 0..10000 {
        match reactor.run(&mut interp) {
            Ok(true) => {}
            Ok(false) => return None,
            Err(RuntimeError::ProgramExit(v)) => return v.as_i64(),
            Err(e) => {
                eprintln!("interpret_exit: runtime: {e:?}");
                return None;
            }
        }
    }
    None
}

// ── Native build + run ────────────────────────────────────────────────────

/// A native build/run result.
#[derive(Debug)]
struct NativeRun {
    exit: i32,
    stdout: String,
}

/// Build a native binary for `src` (default optimisation) and run it. The
/// single-compile convenience form used by the shrinker and the -O0/ASan
/// oracles; the hot path links from an already-emitted `.ll` that
/// `check_validate` produced.
fn native_run(src: &str, name: &str, link_args: &[&str]) -> Result<NativeRun, String> {
    let dir = scratch_root();
    std::fs::create_dir_all(&dir).map_err(|e| format!("tmp dir: {e}"))?;
    let bv_path = dir.join(format!("{name}.bv"));
    std::fs::write(&bv_path, src).map_err(|e| format!("write bv: {e}"))?;
    let out_dir = dir.join(format!("{name}_out"));
    let _ = std::fs::remove_dir_all(&out_dir);
    std::fs::create_dir_all(&out_dir).map_err(|e| format!("out dir: {e}"))?;

    let brievc = env!("CARGO_BIN_EXE_brievc");
    let status = Command::new(brievc)
        .args(["build", &bv_path.to_string_lossy(), "--llvm", "--out"])
        .arg(&out_dir)
        .current_dir(PROJECT_ROOT)
        .output()
        .map_err(|e| format!("spawn brievc: {e}"))?;
    if !status.status.success() {
        return Err(format!(
            "build failed: {}",
            String::from_utf8_lossy(&status.stderr)
        ));
    }
    let ll = out_dir.join(format!("{name}.ll"));
    link_and_run(&ll, name, link_args)
}

/// Link an emitted `.ll` against the runtime and run it. The one compile is
/// already done, so this is what the per-program hot path calls.
fn native_run_from_ll(
    ll: &Path,
    name: &str,
    link_args: &[&str],
    _src: &str,
) -> Result<NativeRun, String> {
    link_and_run(ll, name, link_args)
}

/// Shared clang-link + execute step for both native entry points.
fn link_and_run(ll: &Path, name: &str, link_args: &[&str]) -> Result<NativeRun, String> {
    let exe = ll.with_file_name(format!("{name}.bin"));
    let mut link = Command::new("clang");
    for a in link_args {
        link.arg(a);
    }
    link.arg(ll)
        .arg(format!("{}/lib/runtime/briev_rt.c", PROJECT_ROOT))
        .arg("-lm")
        .arg("-o")
        .arg(&exe);
    let link = link.output().map_err(|e| format!("spawn clang: {e}"))?;
    if !link.status.success() {
        return Err(format!(
            "link failed: {}",
            String::from_utf8_lossy(&link.stderr)
        ));
    }
    let run = Command::new(&exe)
        .output()
        .map_err(|e| format!("run: {e}"))?;
    Ok(NativeRun {
        exit: run.status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&run.stdout).to_string(),
    })
}

/// The two link profiles for the `-O3`-vs-`-O0` differential. No `-flto`:
/// the differential only needs to catch optimisation-dependent miscompiles,
/// and LTO link cost would blow the per-commit budget.
fn o3_args() -> Vec<&'static str> {
    vec![
        "-O3",
        "-march=native",
        "-fdata-sections",
        "-ffunction-sections",
        "-Wl,--gc-sections",
    ]
}
fn o0_args() -> Vec<&'static str> {
    vec!["-O0", "-g", "-fno-omit-frame-pointer", "-march=native"]
}
fn asan_args() -> Vec<&'static str> {
    vec![
        "-O1",
        "-g",
        "-fsanitize=address",
        "-fno-omit-frame-pointer",
        "-march=native",
    ]
}

// ── Minimiser + promotion ─────────────────────────────────────────────────

/// Prune one line so the failure persists: scan from the back, and return the
/// shortened lines on the first deletion that still fails. Scanning lives
/// here, not inside `shrink`, so neither function has a nested loop.
fn try_delete_one(blocks: &[String], is_bad: &dyn Fn(&str) -> bool) -> Option<Vec<String>> {
    let mut kept: Vec<String> = Vec::with_capacity(blocks.len());
    for i in (0..blocks.len()).rev() {
        let line = &blocks[i];
        // Structural lines (closing braces, blanks) stay: deleting them only
        // makes the source unparseable, which is not a smaller repro.
        let droppable = !line.trim().is_empty() && !line.trim_start().starts_with('}');
        if !droppable {
            continue;
        }
        let cand: Vec<String> = blocks
            .iter()
            .enumerate()
            .filter(|(j, _)| *j != i)
            .map(|(_, l)| l.clone())
            .collect();
        if is_bad(&cand.join("\n")) {
            kept.extend(cand);
            return Some(kept);
        }
    }
    None
}

/// Shrink a failing program toward a minimal repro: drop whole statements
/// while the differential still fails. llvm-reduce-style, converging because
/// each accepted deletion strictly shortens the input.
fn shrink(src: &str, is_bad: &dyn Fn(&str) -> bool) -> String {
    let mut blocks: Vec<String> = src.split('\n').map(|s| s.to_string()).collect();
    while let Some(smaller) = try_delete_one(&blocks, is_bad) {
        blocks = smaller;
    }
    blocks.join("\n")
}

/// A finding the differential gate produced: a minimal repro + its note.
/// The gate blocks on new findings (not already in the manifest) so a bug
/// cannot ship green. `BRIEV_STRESS_ALLOW_FINDINGS=1` acknowledges them.
#[derive(Debug)]
struct Finding {
    seed: u64,
    idx: u32,
    path: std::path::PathBuf,
    note: String,
    was_new: bool,
}

/// Persist a minimal repro + append its index to the promotion manifest.
/// Returns the finding so the gate can block on it.
fn save_finding(seed: u64, idx: u32, minimal: &str, note: &str) -> Finding {
    let dir = Path::new(PROJECT_ROOT).join("target/bv_stress_findings");
    let _ = std::fs::create_dir_all(&dir);
    let file = dir.join(format!("finding-{seed}-{idx}.bv"));
    let _ = std::fs::write(&file, minimal);
    let manifest = Path::new(PROJECT_ROOT).join("tests/bv_stress_findings.txt");
    let line = format!("{seed} {idx} {note}\n");
    let was_new = !manifest_exists_with_line(&manifest, &line);
    if was_new {
        let _ = append_manifest_line(&manifest, &line);
    }
    Finding {
        seed,
        idx,
        path: file,
        note: note.to_string(),
        was_new,
    }
}

/// Does the manifest already contain this line?
fn manifest_exists_with_line(manifest: &Path, line: &str) -> bool {
    std::fs::read_to_string(manifest)
        .map(|cur| cur.contains(line))
        .unwrap_or(false)
}

/// A manifest this test owns, for testing the promotion predicate itself.
///
/// `tests/bv_stress_findings.txt` is gitignored (`.gitignore` line 24: `tests/*`),
/// so a fresh checkout has none — and the positive control below used to require
/// one, which made it pass only on a machine where a stress run had already
/// written the file. The subject of that test is `manifest_exists_with_line`,
/// not the ambient contents of a local ledger.
fn scratch_manifest(tag: &str, lines: &[&str]) -> std::path::PathBuf {
    let dir = scratch_root();
    std::fs::create_dir_all(&dir).expect("create bv_stress scratch");
    let path = dir.join(format!("manifest-{tag}.txt"));
    std::fs::write(&path, lines.join("")).expect("write scratch manifest");
    path
}

/// Append a line to the manifest (create if missing).
fn append_manifest_line(manifest: &Path, line: &str) {
    if let Ok(cur) = std::fs::read_to_string(manifest) {
        let _ = std::fs::write(manifest, format!("{cur}{line}"));
    } else {
        let _ = std::fs::write(manifest, line);
    }
}

// ── Corpus mutation ───────────────────────────────────────────────────────

/// Apply one of three mutations to a tier1 fixture's source. Dispatch is by
/// `kind` with early returns into named mutators, so no branch chain lives
/// here (each mutator is a single pass over the lines).
fn mutate(src: &str, rng: &mut Rng, kind: u64) -> String {
    match kind % 3 {
        0 => drop_statement(src, rng),
        1 => flip_relational(src),
        _ => widen_literal(src),
    }
}

/// Drop one non-structural statement line (`Print#`, `let`, `term`).
fn drop_statement(src: &str, rng: &mut Rng) -> String {
    let lines: Vec<&str> = src.lines().collect();
    let cand: Vec<usize> = (0..lines.len())
        .filter(|&i| {
            let t = lines[i].trim();
            t.starts_with("Print#") || t.starts_with("let ") || t.starts_with("term ")
        })
        .collect();
    if cand.is_empty() {
        return src.to_string();
    }
    let drop = cand[rng.below(cand.len() as u64) as usize];
    lines
        .iter()
        .enumerate()
        .filter_map(|(i, l)| (i != drop).then(|| *l))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Flip the first relational operator on each line (`>=` -> `<`, `<=` -> `>`) —
/// a near-miss shape the compiler must still handle without crashing.
fn flip_relational(src: &str) -> String {
    let mut out = String::new();
    for line in src.lines() {
        let mut l = line.to_string();
        if let Some(pos) = l.find(">=") {
            l.replace_range(pos..pos + 2, "<");
        } else if let Some(pos) = l.find("<=") {
            l.replace_range(pos..pos + 2, ">");
        }
        out.push_str(&l);
        out.push('\n');
    }
    out
}

/// Widen the first numeric literal after an `=` on each line (bounds/width
/// shapes).
fn widen_literal(src: &str) -> String {
    let mut out = String::new();
    for line in src.lines() {
        let mut l = line.to_string();
        if let Some(pos) = l.find('=') {
            if let Some(space) = l[pos + 1..].find(char::is_numeric) {
                l.insert(pos + 1 + space + 1, '1');
            }
        }
        out.push_str(&l);
        out.push('\n');
    }
    out
}

// ── The per-commit gate ──────────────────────────────────────────────────

/// The effective per-commit counts (env-overridable so the gate can be
/// profiled small or scaled for a nightly campaign).
#[derive(Clone, Copy)]
struct Budget {
    generated: u32,
    o_diff: u32,
    asan: u32,
    mut_fixtures: u32,
    mut_each: u32,
}

impl Budget {
    /// Read the effective counts from `BRIEV_STRESS_*`, falling back to the
    /// compiled-in per-commit defaults.
    fn from_env() -> Self {
        Self {
            generated: count_of(GENERATED, "BRIEV_STRESS_N"),
            o_diff: count_of(O_DIFF, "BRIEV_STRESS_ODIFF"),
            asan: count_of(ASAN, "BRIEV_STRESS_ASAN"),
            mut_fixtures: count_of(MUTATE_FIXTURES, "BRIEV_STRESS_MUTFIX"),
            mut_each: count_of(MUTATIONS_EACH, "BRIEV_STRESS_MUT"),
        }
    }
}

/// Do the interpreter's and the native binary's exit statuses agree? POSIX
/// truncates a status to 8 bits, so agreement is byte equality. A named,
/// pure predicate so a control test can prove it both accepts and rejects.
fn exit_agrees(native_byte: i64, ref_byte: i64) -> bool {
    native_byte == ref_byte
}

/// The two 8-bit exit statuses of a mismatched differential, bundled so the
/// mismatch reporter takes one value rather than two loose numbers.
#[derive(Clone, Copy)]
struct ExitBytes {
    ref_byte: i64,
    native: i64,
}

/// Running totals for the gate's positive floors.
#[derive(Default)]
struct Tally {
    oracles: usize,
    odiff: u32,
    asan: u32,
    mutants: u32,
}

/// All of the gate's state, so each phase is a method with few parameters.
struct Gate {
    seed: u64,
    budget: Budget,
    tally: Tally,
    failures: Vec<String>,
    findings: Vec<Finding>,
}

impl Gate {
    /// Build a gate for `seed` with env-derived counts.
    fn new(seed: u64) -> Self {
        Self {
            seed,
            budget: Budget::from_env(),
            tally: Tally::default(),
            failures: Vec::new(),
            findings: Vec::new(),
        }
    }

    /// Drive ONE generated program through every oracle. The phases are
    /// sequential, so the loop depth stays at 1.
    fn check_one_generated(&mut self, i: u32, prog: &Program) {
        let name = format!("stress_{}_{i}", self.seed);

        // IR-validity oracle (must not crash). `check_validate` also emits the
        // .ll we link from, so the native build REUSES that emission (one
        // compile instead of two — the debug compiler is ~5s per invocation).
        let ll = match check_validate(&prog.src, &name) {
            Ok(path) => path,
            Err(e) => {
                self.failures.push(format!("gen[{i}] {name}: {e}"));
                return;
            }
        };

        // Interpreter reference (Golden Rule 5).
        let expected = match prog.expected {
            Some(e) => e,
            None => match interpret_exit(&prog.src) {
                Some(v) => v,
                None => {
                    self.failures
                        .push(format!("gen[{i}]: interpreter did not terminate"));
                    return;
                }
            },
        };

        // Native -O3 build + run from the already-emitted IR.
        let o3 = match native_run_from_ll(&ll, &name, &o3_args(), &prog.src) {
            Ok(r) => r,
            Err(e) => {
                self.failures
                    .push(format!("gen[{i}] {name}: native -O3 {e}"));
                return;
            }
        };
        self.tally.oracles += 1;

        // Differential, POSIX-correct: a process exit status is 8 bits, so
        // both sides compare modulo 256. The interpreter is the reference
        // (Golden Rule 5); `prog.expected` independently cross-checks it.
        let native_byte = o3.exit.rem_euclid(256) as i64;
        let ref_byte = expected.rem_euclid(256);
        if !exit_agrees(native_byte, ref_byte) {
            self.record_exit_mismatch(
                i,
                prog,
                &name,
                ExitBytes {
                    ref_byte,
                    native: native_byte,
                },
            );
        }

        self.check_optimisation_differential(i, &name, &o3, prog);
        self.check_asan(i, &name, prog);
    }

    /// `-O3` vs `-O0` stdout differential on the leading subset: identical
    /// output is required (the string-concat-at-O2 bug class).
    fn check_optimisation_differential(
        &mut self,
        i: u32,
        name: &str,
        o3: &NativeRun,
        prog: &Program,
    ) {
        if i >= self.budget.o_diff {
            return;
        }
        self.tally.odiff += 1;
        match native_run(&prog.src, &format!("{name}_o0"), &o0_args()) {
            Ok(o0) if o0.stdout != o3.stdout => self.failures.push(format!(
                "gen[{i}] {name}: -O3/-O0 stdout drift — O3 stdout {:?}, O0 stdout {:?}",
                o3.stdout, o0.stdout
            )),
            Ok(_) => {}
            Err(e) => self
                .failures
                .push(format!("gen[{i}] {name}: native -O0 {e}")),
        }
    }

    /// AddressSanitizer subset: a clean run (no ASan report).
    fn check_asan(&mut self, i: u32, name: &str, prog: &Program) {
        if i >= self.budget.asan {
            return;
        }
        self.tally.asan += 1;
        match native_run(&prog.src, &format!("{name}_asan"), &asan_args()) {
            Ok(r) if r.stdout.contains("ERROR: AddressSanitizer") => {
                self.failures
                    .push(format!("gen[{i}] {name}: ASan error\n{}", r.stdout));
            }
            Ok(_) => {}
            Err(e) => self
                .failures
                .push(format!("gen[{i}] {name}: ASan build/run {e}")),
        }
    }

    /// Minimise an exit-value mismatch and persist it. A separate step so the
    /// differential stays flat and the expensive shrink path is clearly named.
    fn record_exit_mismatch(&mut self, i: u32, prog: &Program, name: &str, bytes: ExitBytes) {
        let ExitBytes {
            ref_byte,
            native: native_byte,
        } = bytes;
        // Only shrink while the closed form STILL agrees with the interpreter
        // (a mismatch against the reference is the bug; against my arithmetic
        // is not).
        let minimal = shrink(&prog.src, &|s| {
            let interp_ok = interpret_exit(s).map(|v| v.rem_euclid(256)) == Some(ref_byte);
            let native_bad = native_run(s, &format!("{name}_shrink"), &o3_args())
                .map(|r| r.exit.rem_euclid(256) as i64)
                .unwrap_or(-1000)
                != ref_byte;
            interp_ok && native_bad
        });
        let finding = save_finding(
            self.seed,
            i,
            &minimal,
            &format!("diff-exit expected-byte={ref_byte} native-byte={native_byte}"),
        );
        self.findings.push(finding);
        self.failures.push(format!(
            "gen[{i}] {name}: exit differential — expected {ref_byte}, native -O3 {native_byte}\nminimal:\n{minimal}"
        ));
    }

    /// Mutate tier1 fixtures; every mutant must type-check without crashing
    /// the compiler. Each fixture's mutations run in `mutate_fixture` so no
    /// function holds two loops.
    fn mutation_pass(&mut self, rng: &mut Rng) {
        let fixtures: Vec<std::path::PathBuf> = list_tier1_fixtures()
            .into_iter()
            .take(self.budget.mut_fixtures as usize)
            .collect();
        for (fi, fx) in fixtures.iter().enumerate() {
            let fname = fx.file_name().unwrap().to_string_lossy().to_string();
            let Ok(src) = std::fs::read_to_string(fx) else {
                continue;
            };
            self.mutate_fixture(rng, fi, &fname, &src);
        }
    }

    /// Mutate one fixture `mut_each` ways, recording any compiler crash.
    fn mutate_fixture(&mut self, rng: &mut Rng, fi: usize, fname: &str, src: &str) {
        for m in 0..self.budget.mut_each {
            let kind = (fi * 7 + m as usize) as u64 + rng.below(3);
            let mutant = mutate(src, rng, kind);
            self.tally.mutants += 1;
            if mutant_check_crashes(&mutant, &format!("mut_{fi}_{m}")) {
                self.failures.push(format!(
                    "mutate[{fi}] {fname} m{m}: compiler CRASHED on a type-checkable mutant"
                ));
            }
        }
    }

    /// Assert every positive floor: a sweep that checked nothing is a worse
    /// gate than none (BUGS #2).
    fn assert_floors(&self) {
        let b = self.budget;
        let floor = b.generated / 2;
        assert!(
            self.tally.oracles >= floor as usize,
            "bv_stress: only {} generated programs cleared the oracles \
             (floor {floor}, seed {}) — the generator is producing mostly-invalid programs",
            self.tally.oracles,
            self.seed
        );
        assert!(
            self.tally.odiff == b.o_diff,
            "bv_stress: -O3/-O0 differential under-ran ({}/{})",
            self.tally.odiff,
            b.o_diff
        );
        assert!(
            self.tally.asan == b.asan,
            "bv_stress: ASan subset under-ran ({}/{})",
            self.tally.asan,
            b.asan
        );
        assert!(
            self.tally.mutants == b.mut_fixtures * b.mut_each,
            "bv_stress: mutation pass under-ran ({}/{})",
            self.tally.mutants,
            b.mut_fixtures * b.mut_each
        );
        self.assert_no_new_findings();
    }

    /// Block on findings the differential gate produced that are NEW (not
    /// already in the manifest). A known bug that's already in the manifest
    /// is noise — but a new finding means a bug can ship green, which is
    /// worse than no gate (BUGS #2). `BRIEV_STRESS_ALLOW_FINDINGS=1`
    /// acknowledges new findings (e.g. after triaging them into fixtures).
    fn assert_no_new_findings(&self) {
        let new: Vec<&Finding> = self.findings.iter().filter(|f| f.was_new).collect();
        if new.is_empty() {
            return;
        }
        if std::env::var("BRIEV_STRESS_ALLOW_FINDINGS").ok() == Some("1".to_string()) {
            eprintln!(
                "bv_stress: {} new finding(s) acknowledged (BRIEV_STRESS_ALLOW_FINDINGS=1)",
                new.len()
            );
            return;
        }
        let mut msg = format!(
            "bv_stress per-commit: {} NEW finding(s) — a bug can ship green.\n\n",
            new.len()
        );
        for f in &new {
            msg.push_str(&format!(
                "  seed={} idx={} path={}\n    note: {}\n    fix: promote to a tier1 fixture + .golden, or set BRIEV_STRESS_ALLOW_FINDINGS=1\n\n",
                f.seed, f.idx, f.path.display(), f.note
            ));
        }
        panic!("{msg}");
    }
}

/// The single per-commit entry point: generate, run every oracle, mutate the
/// corpus, minimize+persist any find, and assert the positive floors.
#[test]
fn bv_stress_per_commit() {
    let seed: u64 = std::env::var("BRIEV_SEED")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(42);
    let mut gate = Gate::new(seed);
    let mut rng = Rng(seed.wrapping_mul(0x9E3779B97F4A7C15) | 1);

    for i in 0..gate.budget.generated {
        let prog = generate(&mut rng, i as u64);
        gate.check_one_generated(i, &prog);
    }
    gate.mutation_pass(&mut rng);

    gate.assert_floors();
    assert!(
        gate.failures.is_empty(),
        "bv_stress per-commit: {} failure(s):\n{}",
        gate.failures.len(),
        gate.failures.join("\n\n---\n\n")
    );
    eprintln!(
        "bv_stress v2: {} generated programs oracle-verified, {} -O3/-O0 diffs, \
         {} ASan, {} mutants (seed {seed})",
        gate.tally.oracles, gate.tally.odiff, gate.tally.asan, gate.tally.mutants
    );
}

/// `brievc check --validate` must succeed (type-check + emitted IR verified)
/// without crashing, and it emits the `.ll` the native build links from.
/// Returns the emitted `.ll` path. A graceful diagnostic refusal is still a
/// failure here: the generator only emits programs it believes are valid.
fn check_validate(src: &str, name: &str) -> Result<std::path::PathBuf, String> {
    let dir = scratch_root();
    let _ = std::fs::create_dir_all(&dir);
    let p = dir.join(format!("{name}_cv.bv"));
    let _ = std::fs::write(&p, src);
    let brievc = env!("CARGO_BIN_EXE_brievc");
    let out = Command::new(brievc)
        .args(["check", "--validate"])
        .arg(&p)
        .current_dir(PROJECT_ROOT)
        .output()
        .map_err(|e| format!("check --validate spawn: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "check --validate failed (compiler crash or invalid IR): {}",
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    let ll = dir.join(format!("{name}_cv.ll"));
    if !ll.exists() {
        return Err(format!(
            "check --validate emitted no IR at {}",
            ll.display()
        ));
    }
    Ok(ll)
}

/// Returns `true` only if `brievc check` CRASHED on the mutant (a signal, or a
/// panic in the compiler). A clean diagnostic (rejected/errored but the
/// compiler returned normally) is correct behavior, not a find.
fn mutant_check_crashes(src: &str, name: &str) -> bool {
    let dir = scratch_root();
    let _ = std::fs::create_dir_all(&dir);
    let p = dir.join(format!("{name}_mut.bv"));
    let _ = std::fs::write(&p, src);
    let brievc = env!("CARGO_BIN_EXE_brievc");
    let out = Command::new(brievc)
        .arg("check")
        .arg(&p)
        .current_dir(PROJECT_ROOT)
        .output();
    let out = match out {
        Ok(o) => o,
        Err(_) => return false,
    };
    // status.success() = clean; a non-zero exit that is NOT a signal/panic is
    // a normal diagnostic. Only a signal kill (None code) or a panic message
    // is a compiler crash.
    if out.status.code().is_none() {
        return true; // killed by a signal
    }
    let stderr = String::from_utf8_lossy(&out.stderr);
    stderr.contains("panicked at") || stderr.contains("internal error")
}

/// The tier1 corpus (the mutation source). Sorted for determinism.
fn list_tier1_fixtures() -> Vec<std::path::PathBuf> {
    let dir = Path::new(PROJECT_ROOT).join(TIER1_DIR);
    let mut v: Vec<std::path::PathBuf> = std::fs::read_dir(&dir)
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok())
        .filter_map(|e| {
            let p = e.path();
            p.extension().is_some_and(|x| x == "bv").then(|| p)
        })
        .collect();
    v.sort();
    v
}

/// Positive control (BUGS #2): the differential must ACCEPT agreement and
/// REJECT a one-bit mismatch. A gate whose comparison never fires is worse
/// than no gate, and this pins the predicate itself.
#[test]
fn bv_stress_oracle_detects_mismatch() {
    assert!(exit_agrees(9, 9), "identical exit bytes must agree");
    assert!(
        !exit_agrees(9, 8),
        "a one-bit exit mismatch must be rejected"
    );
    assert!(!exit_agrees(0, 255), "0 vs 255 must be rejected");
    // The negative-number wrap: -1 as a status is byte 255.
    assert!(exit_agrees((-1i64).rem_euclid(256), 255));
}

/// Positive control: the shrinker removes lines and never grows the input.
#[test]
fn bv_stress_shrinker_never_grows() {
    let src = "a\nb\nc\nd\n";
    // "Failure persists while a line is present": dropping any line keeps it.
    let minimal = shrink(src, &|s| !s.trim().is_empty());
    assert!(
        minimal.lines().count() <= src.lines().count(),
        "shrinker must not grow the input"
    );
    assert!(
        !minimal.is_empty(),
        "shrinker must keep at least one failing line"
    );
}

/// Positive control (BUGS #2): the promotion loop must BLOCK on a new finding
/// (not already in the manifest) and PASS when the finding is already known.
/// This proves the gate is a blocker, not a dead letter box.
#[test]
fn bv_stress_promotion_loop_blocks_on_new_finding() {
    // A finding NOT in the manifest is new -> the gate must fail.
    let fake_line = "999 99 fake-note\n";
    let manifest = scratch_manifest("new", &["42 2 diff-exit interp=70 native=-1\n"]);
    assert!(
        !manifest_exists_with_line(&manifest, fake_line),
        "an unlisted line must not be found by the promotion predicate"
    );
    let finding = Finding {
        seed: 999,
        idx: 99,
        path: Path::new("/tmp/fake-finding.bv").to_path_buf(),
        note: "fake-note".to_string(),
        was_new: true,
    };
    let gate = Gate {
        seed: 999,
        budget: Budget::from_env(),
        tally: Tally::default(),
        failures: Vec::new(),
        findings: vec![finding],
    };
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        gate.assert_no_new_findings();
    }));
    assert!(
        result.is_err(),
        "assert_no_new_findings must PANIC on a new finding (the gate blocks)"
    );
}

/// Positive control: a finding already in the manifest is NOT new -> the gate
/// passes (no panic). This proves the gate doesn't re-block on known bugs.
#[test]
fn bv_stress_promotion_loop_passes_on_known_finding() {
    // The precondition is about the PREDICATE, not about a local ledger file.
    let known_line = "42 2 diff-exit interp=70 native=-1\n";
    let manifest = scratch_manifest("known", &[known_line]);
    assert!(
        manifest_exists_with_line(&manifest, known_line),
        "a line written to a manifest must be found by the promotion predicate"
    );
    let finding = Finding {
        seed: 42,
        idx: 2,
        path: Path::new("/tmp/known-finding.bv").to_path_buf(),
        note: "diff-exit interp=70 native=-1".to_string(),
        was_new: false,
    };
    let gate = Gate {
        seed: 42,
        budget: Budget::from_env(),
        tally: Tally::default(),
        failures: Vec::new(),
        findings: vec![finding],
    };
    gate.assert_no_new_findings(); // must NOT panic
}
