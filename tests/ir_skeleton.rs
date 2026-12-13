// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//! IR skeleton differential testing (Stage 2, 2026-12-08).
//!
//! Pins the *shape* of emitted LLVM IR for high-risk codegen paths, so
//! silent IR drift (IR-valid but structurally wrong) is caught per-commit —
//! the class behind the wasm32 27-module saga and cross-lane divergence.
//!
//! The normalizer strips volatile details (register names, attribute numbers,
//! basic-block labels) and keeps opcodes, types, and control-flow structure
//! exactly. Each pinned fixture has a `.ir.skeleton` sidecar with the
//! canonical skeleton.
//!
//! Refresh: `UPDATE_SKELETONS=1 cargo test --test ir_skeleton`

mod common;

use std::path::Path;
use std::process::Command;

const PROJECT_ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"));
const TIER1_DIR: &str = "tests/tier1";

/// Canonical skeleton of a `.ll` file: strip volatile details, keep structure.
fn skeleton(ir: &str) -> String {
    let mut out = String::with_capacity(ir.len());
    let mut reg_counter: usize = 0;
    let mut attr_counter: usize = 0;

    for line in ir.lines() {
        let line = line.trim_end();
        // Skip module-level metadata (target datalayout, triple, module ID)
        if line.starts_with("target ")
            || line.starts_with("source_filename")
            || line.starts_with("; ModuleID")
        {
            continue;
        }

        // Normalize register names
        let line = normalize_registers(line, &mut reg_counter);
        // Normalize attribute numbers
        let line = normalize_attributes(&line, &mut attr_counter);
        // Normalize block labels
        let line = normalize_blocks(&line);

        out.push_str(&line);
        out.push('\n');
    }

    out
}

/// Replace %tN register names with ordinals.
fn normalize_registers(line: &str, counter: &mut usize) -> String {
    let mut out = String::with_capacity(line.len());
    let mut i = 0;
    while i < line.len() {
        let c = line.as_bytes()[i];
        if c == b'%' && i + 1 < line.len() && line.as_bytes()[i + 1] == b't' {
            let start = i + 2;
            let mut j = start;
            while j < line.len() && line.as_bytes()[j].is_ascii_digit() {
                j += 1;
            }
            if j > start {
                *counter += 1;
                out.push_str(&format!("%t{}", *counter));
                i = j;
            } else {
                out.push('%');
                i += 1;
            }
        } else {
            out.push(c as char);
            i += 1;
        }
    }
    out
}

/// Replace #N attribute numbers.
fn normalize_attributes(line: &str, counter: &mut usize) -> String {
    let mut out = String::with_capacity(line.len());
    let mut i = 0;
    while i < line.len() {
        let c = line.as_bytes()[i];
        if c == b'#' && i + 1 < line.len() && line.as_bytes()[i + 1].is_ascii_digit() {
            let start = i + 1;
            let mut j = start;
            while j < line.len() && line.as_bytes()[j].is_ascii_digit() {
                j += 1;
            }
            *counter += 1;
            out.push_str(&format!("#{}", *counter));
            i = j;
        } else {
            out.push(c as char);
            i += 1;
        }
    }
    out
}

/// Replace basic block labels %N with %BB.
fn normalize_blocks(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut i = 0;
    while i < line.len() {
        let c = line.as_bytes()[i];
        if c == b'%' && i + 1 < line.len() && line.as_bytes()[i + 1].is_ascii_digit() {
            let start = i + 1;
            let mut j = start;
            while j < line.len() && line.as_bytes()[j].is_ascii_digit() {
                j += 1;
            }
            if j < line.len() && line.as_bytes()[j] == b':' {
                out.push_str("%BB");
                i = j;
            } else if i > 0 && line.as_bytes()[i - 1] == b' ' {
                out.push_str("%BB");
                i = j;
            } else {
                out.push_str(&line[i..j]);
                i = j;
            }
        } else {
            out.push(c as char);
            i += 1;
        }
    }
    out
}

/// Compile a fixture to IR using brievc --llvm.
/// Compile one fixture into its own scratch directory and return the IR.
///
/// 2026-12-09 (race): the scratch dir was the single shared
/// `target/ir_skeleton_tmp`, wiped at the start of every call. Rust runs the
/// tests in one binary on threads, so `ir_skeleton_refresh` (the
/// `UPDATE_SKELETONS=1` writer) deleted the directory while
/// `ir_skeleton_sweep` was compiling into it. The sweep then read a
/// half-written file — or another fixture's — and reported drift on fixtures
/// that were byte-identical, which is how this gate "failed" 20 fixtures and
/// then, after a refresh that changed only 14, still "failed" 6. One directory
/// per fixture, never removed globally, makes the two tests independent.
fn compile_to_ir(name: &str) -> Result<String, String> {
    // 2026-12-13 (plan 2026-12-13-scratch-isolation): per-process root. Two
    // concurrent gate runs shared `target/ir_skeleton_tmp` and one wiped the
    // other's per-fixture directory between writing the `.ll` and reading it —
    // "failed to read IR: No such file or directory" on 4 fixtures.
    let out_dir = common::scratch_root("ir_skeleton_tmp").join(name);
    let _ = std::fs::remove_dir_all(&out_dir);
    std::fs::create_dir_all(&out_dir).unwrap();

    let bv_path = Path::new(PROJECT_ROOT)
        .join(TIER1_DIR)
        .join(format!("{name}.bv"));
    let out_path = out_dir.join(format!("{name}.ll"));

    let brievc_path = Path::new(PROJECT_ROOT).join("target/release/brievc");
    // 2026-12-11: the pins are compiled by the RELEASE binary, and nothing used
    // to check that it matched src/. A stale binary therefore validated pins the
    // current compiler would not produce: the sweep stayed green across commits
    // that legitimately changed emission (the ownership switch), and only showed
    // the drift once the binary was rebuilt. Ask the compiler itself, and refuse
    // to run rather than vouch for an artifact nobody built.
    let fresh = Command::new(&brievc_path)
        .arg("freshness")
        .output()
        .map_err(|e| format!("cannot run brievc freshness: {e}"))?;
    if !fresh.status.success() {
        return Err(format!(
            "target/release/brievc is STALE — rebuild it (`cargo build --release --bin brievc`) \
             before trusting the pins: {}",
            format!(
                "{}{}",
                String::from_utf8_lossy(&fresh.stdout),
                String::from_utf8_lossy(&fresh.stderr)
            )
            .trim()
        ));
    }
    let status = Command::new(&brievc_path)
        .arg("build")
        .arg(&bv_path)
        .arg("--llvm")
        .arg("--out")
        .arg(&out_dir)
        .current_dir(PROJECT_ROOT)
        .output()
        .map_err(|e| format!("failed to run brievc: {e}"))?;

    if !status.status.success() {
        let stderr = String::from_utf8_lossy(&status.stderr);
        return Err(format!("brievc failed: {stderr}"));
    }

    let ir = std::fs::read_to_string(&out_path).map_err(|e| format!("failed to read IR: {e}"))?;

    let _ = std::fs::remove_dir_all(&out_dir);
    Ok(ir)
}
/// The high-risk fixtures selected by bug history.
const HIGH_RISK_FIXTURES: &[&str] = &[
    "match_arm_binding_leak",
    "ptr_match_phi",
    "diverging_arm_match",
    "struct_match_return",
    "generic_struct_match",
    "float32_storage_width",
    "float64_precision",
    "explicit_float_literal_width",
    "unused_result_free",
    "nested_local_dominance",
    "physreg_roundtrip",
    "struct_bare_let_storage",
    "alloc_small_node",
    "arena_smoke",
    "arena_free_cast",
    "divergent_loop_attrs",
    "defer_tail_call",
    "string_concat_probe",
    "enum_local_return",
    "enum_state_lifetime",
    // 2026-12-10: `wait` is the first statement whose HIR arm once emitted
    // NOTHING while the AST arm evaluated the condition, so the default HIR
    // lane dropped the observable clock read (plan
    // 2026-12-10-w6-wait-gate-and-statement-equality.md). The pin holds the
    // `briev_clock_monotonic_ns` call inside @main.
    "wait_timing_gate",
];

/// Report the first differing line, so a drift message names the change.
///
/// 2026-12-09: the message used to say only "drifted" plus two line counts. All
/// six fixtures that failed here had identical counts, so the message carried no
/// information at all — the operator had to bisect by eye. A gate that says
/// "something changed" without saying what is one step from being ignored.
fn first_difference(expected: &str, actual: &str) -> String {
    for (index, (want, got)) in expected.lines().zip(actual.lines()).enumerate() {
        if want != got {
            return format!(
                "  first difference at line {}:\n    expected: {}\n    actual:   {}",
                index + 1,
                want,
                got
            );
        }
    }
    format!(
        "  no differing line among {} shared lines (trailing-content difference)",
        expected.lines().count().min(actual.lines().count())
    )
}

/// Per-commit gate: compile each high-risk fixture, normalize, compare.
///
/// 2026-12-09: a fixture in `HIGH_RISK_FIXTURES` without a `.ir.skeleton`
/// sidecar is a FAILURE, not a skip. The pins were ignored by `.gitignore`
/// until this commit, so a fresh checkout had zero pins: the sweep "passed"
/// every fixture it never checked and then failed its own floor. A missing
/// pin is an unguarded codegen path.
/// 2026-12-10: under `UPDATE_SKELETONS=1` the sweep used to race the refresh:
/// both tests run on threads, so the sweep read pins the refresh had not yet
/// rewritten and the refresh run failed at its own gate. Now the sweep states
/// loudly that it validated NOTHING in update mode, and the operator runs it
/// again without the variable — the alternative (silently passing) is exactly
/// the "gate that inspects nothing" this file exists to prevent.
#[test]
fn ir_skeleton_sweep() {
    if std::env::var("UPDATE_SKELETONS").is_ok() {
        eprintln!(
            "SKIP: UPDATE_SKELETONS is set — this run REWROTE the pins and did not \
             validate them. Re-run without UPDATE_SKELETONS=1 for the verdict."
        );
        return;
    }
    let mut pinned = 0;
    let mut failures: Vec<String> = Vec::new();

    for name in HIGH_RISK_FIXTURES {
        let skeleton_path = Path::new(PROJECT_ROOT)
            .join(TIER1_DIR)
            .join(format!("{name}.ir.skeleton"));

        if !skeleton_path.exists() {
            failures.push(format!(
                "{name}: no pinned skeleton at {} — pin it with UPDATE_SKELETONS=1 \
                 (an unpinned high-risk fixture is not guarded)",
                skeleton_path.display()
            ));
            continue;
        }

        match compile_to_ir(name) {
            Ok(ir) => {
                let canonical = skeleton(&ir);
                let expected = std::fs::read_to_string(&skeleton_path).unwrap();
                if canonical != expected {
                    failures.push(format!(
                        "{name}: IR skeleton drifted from {} (got {} lines, expected {} lines)\
                         {}",
                        skeleton_path.display(),
                        canonical.lines().count(),
                        expected.lines().count(),
                        first_difference(&expected, &canonical)
                    ));
                } else {
                    pinned += 1;
                }
            }
            Err(e) => {
                failures.push(format!("{name}: {e}"));
            }
        }
    }

    assert!(
        failures.is_empty(),
        "IR skeleton sweep: {} failing fixture(s):\n{}",
        failures.len(),
        failures.join("\n")
    );
    assert!(
        pinned >= 15,
        "IR skeleton floor: {} < 15 — the IR-shape gate is inspecting nothing",
        pinned
    );
    eprintln!("IR skeleton: {} pinned fixtures verified", pinned);
}

/// Control test: a planted wrong opcode must fail the skeleton comparison.
#[test]
fn ir_skeleton_detects_drift() {
    let dir = common::scratch_root("ir_skeleton_control");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let bv = r#"
let done: Bool = false;
node main [done == false][done == true] {
    let x: Int = 5;
    let y: Int = 3;
    let z: Int = x + y;
    Print#(z);
    done = true;
    term;
};
"#;
    std::fs::write(dir.join("control.bv"), bv).unwrap();

    let out_dir = common::scratch_root("ir_skeleton_control_tmp");
    let _ = std::fs::remove_dir_all(&out_dir);
    std::fs::create_dir_all(&out_dir).unwrap();

    let brievc_path = Path::new(PROJECT_ROOT).join("target/release/brievc");
    let status = Command::new(&brievc_path)
        .arg("build")
        .arg(dir.join("control.bv"))
        .arg("--llvm")
        .arg("--out")
        .arg(&out_dir)
        .current_dir(PROJECT_ROOT)
        .output()
        .expect("failed to run brievc");

    if !status.status.success() {
        let stderr = String::from_utf8_lossy(&status.stderr);
        panic!("brievc failed: {stderr}");
    }

    let ir = std::fs::read_to_string(out_dir.join("control.ll")).unwrap();
    let canonical = skeleton(&ir);

    let drifted = canonical.replace("add i64", "sub i64");
    assert_ne!(
        canonical, drifted,
        "planted drift must differ from the original skeleton"
    );

    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&out_dir);
}

/// Refresh all skeleton pins with UPDATE_SKELETONS=1.
#[test]
fn ir_skeleton_refresh() {
    if std::env::var("UPDATE_SKELETONS").is_err() {
        eprintln!("SKIP: set UPDATE_SKELETONS=1 to refresh skeleton pins");
        return;
    }

    for name in HIGH_RISK_FIXTURES {
        match compile_to_ir(name) {
            Ok(ir) => {
                let canonical = skeleton(&ir);
                let path = Path::new(PROJECT_ROOT)
                    .join(TIER1_DIR)
                    .join(format!("{name}.ir.skeleton"));
                std::fs::write(&path, canonical).unwrap();
                eprintln!("refreshed {} skeleton: {}", name, path.display());
            }
            Err(e) => {
                eprintln!("failed to refresh {} skeleton: {e}", name);
            }
        }
    }
}
