//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//
//! Float division is IEEE; integer division traps at runtime and is rejected at
//! compile time when the divisor is a literal zero.
//! (`.opencode/plans/2026-12-13-float-division-ieee-plan.md`,
//! `.opencode/plans/2026-12-13-division-and-bug-fix-pipeline.md`.)
//!
//! The 2026-11-14 backend emitted a `fcmp oeq den, 0.0` + trap before every
//! float division to match the interpreter. Measured on `nbody_newton` that cost
//! 3.2x, because an observed divisor cannot be algebraically simplified. SPEC now
//! says float `/0` is IEEE (`±inf`/`NaN`) and integer `/0` is `DivisionByZero`.
//!
//! Integer division is the other half: `sdiv`/`srem` at a zero divisor is poison
//! in LLVM, so without a guard the optimiser deletes the division (measured: a
//! program computing `1 / 0` exited 0 having printed one junk byte).

mod common;

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// The directory every arm builds into.
fn root() -> PathBuf {
    let p = common::scratch_root("float_division_ieee");
    std::fs::create_dir_all(&p).expect("create target/float_division_ieee");
    p
}

/// Write `src` as `<tag>.bv` and compile it, returning the raw compiler output.
fn build(tag: &str, src: &str) -> Output {
    let dir = root();
    let source: PathBuf = dir.join(format!("{tag}.bv"));
    std::fs::write(&source, src).expect("write program");
    Command::new(env!("CARGO_BIN_EXE_brievc"))
        .args([
            "build",
            &source.to_string_lossy(),
            "--out",
            &dir.to_string_lossy(),
            "--stdlib-path",
            "lib/std",
        ])
        .output()
        .expect("spawn brievc build")
}

/// Compile, requiring success, and return the emitted IR.
fn build_ok(tag: &str, src: &str) -> String {
    let out = build(tag, src);
    assert!(
        out.status.success(),
        "{tag}: build failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    std::fs::read_to_string(root().join(format!("{tag}.ll")))
        .unwrap_or_else(|e| panic!("{tag}: read ll: {e}"))
}

#[test]
fn float_division_emits_no_zero_check_and_yields_infinity() {
    // `d` stays live through the guard, so the division cannot be eliminated;
    // the program prints only if `1.0 / 0.0` is positive infinity.
    let src = r#"node main [beginprogram][true] {
    let d: Float64 = 1.0 / 0.0;
    when d > 0.0 { Print#("inf"); };
    endprogram 0;
};
"#;
    let ir = build_ok("float_div", src);
    // Positive floor: the division must exist, or the assertion below is vacuous.
    assert!(
        ir.contains(" = fdiv "),
        "the fixture emitted no float division:\n{ir}"
    );
    assert!(
        !ir.contains("fcmp oeq double 0.0")
            && !ir.contains("fcmp oeq float 0.0")
            && !ir.contains("fcmp oeq double %")
            && !ir.contains("fcmp oeq float %"),
        "float division must not emit a zero divisor check any more:\n{ir}"
    );
    let run = Command::new(root().join("float_div"))
        .output()
        .expect("spawn binary");
    assert_eq!(
        String::from_utf8_lossy(&run.stdout).trim(),
        "inf",
        "1.0 / 0.0 must be +infinity"
    );
}

#[test]
fn integer_division_by_a_runtime_zero_fails_at_runtime() {
    // The divisor is read from the environment, so it is not a literal and the
    // compile-time rejection must not fire — this arm is about the emitted guard.
    let src = r#"import "std/env.bv";

node main [beginprogram][true] {
    let z: Int = get_env_int("DEN");
    let d: Int = 1 / z;
    Print#(d as String);
    endprogram 0;
};
"#;
    let ir = build_ok("int_div_dynamic", src);
    // Positive floor: the guard is what we are testing, so require the division.
    assert!(
        ir.contains(" = sdiv "),
        "the fixture emitted no integer division:\n{ir}"
    );
    assert!(
        ir.contains(" = icmp eq i64 ") || ir.contains(" = icmp eq i32 "),
        "integer division must emit a zero-divisor compare:\n{ir}"
    );
    let run = Command::new(root().join("int_div_dynamic"))
        .env("DEN", "0")
        .output()
        .expect("spawn binary");
    assert!(
        !run.status.success(),
        "integer 1/0 must not exit successfully; stdout was {:?}",
        String::from_utf8_lossy(&run.stdout)
    );
}

#[test]
fn literal_zero_divisor_is_a_compile_error() {
    // `sdiv … 0` is poison, so a trap cannot be relied on: the program must be
    // rejected. Both operators, both with the actionable message.
    for (tag, op) in [("int_div_literal", "/"), ("int_mod_literal", "%")] {
        let src = format!(
            "node main [beginprogram][true] {{\n    let d: Int = 1 {op} 0;\n    Print#(d as String);\n    endprogram 0;\n}};\n"
        );
        let out = build(tag, &src);
        let stderr = String::from_utf8_lossy(&out.stderr).to_string();
        assert!(
            !out.status.success(),
            "`1 {op} 0` must be rejected at compile time, but it built"
        );
        assert!(
            stderr.contains("integer division by zero"),
            "the diagnostic must say why (SPEC 2.4), got: {stderr}"
        );
    }
}

#[test]
fn constant_divisor_still_divides() {
    // The emitter cannot see that a register holds 4, so it emits the guard; the
    // optimiser then folds it (measured: the linked binary has no `idiv` and no
    // trap branch for `100 / 4` — the division itself folds to 25). What must hold
    // is the value, and that no guard compares against a literal divisor.
    let src = r#"node main [beginprogram][true] {
    let d: Int = 100 / 4;
    Print#(d as String);
    endprogram 0;
};
"#;
    let ir = build_ok("int_div_const", src);
    assert!(
        ir.contains(" = sdiv "),
        "the fixture emitted no integer division:\n{ir}"
    );
    assert!(
        !ir.contains(" = icmp eq i64 4, 0") && !ir.contains(" = icmp eq i32 4, 0"),
        "the guard must compare the divisor, not a literal zero:\n{ir}"
    );
    let run = Command::new(root().join("int_div_const"))
        .output()
        .expect("spawn binary");
    assert_eq!(String::from_utf8_lossy(&run.stdout).trim(), "25");
}
