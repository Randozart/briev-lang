//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//
//! Float division is IEEE. Integer `/` and `%` require a compile-time proof
//! that the divisor is nonzero (SPEC §2.4, 2026-12-23); an unproven divisor is
//! rejected before code generation, and a proven integer division lowers
//! directly with no runtime zero-divisor guard.
//!
//! The 2026-11-14 backend emitted a `fcmp oeq den, 0.0` + trap before every
//! float division to match the interpreter. Measured on `nbody_newton` that cost
//! 3.2x, because an observed divisor cannot be algebraically simplified. Float
//! `/0` remains IEEE (`±inf`/`NaN`).
//!
//! Integer `sdiv`/`srem` at zero is poison in LLVM: the old runtime guard was a
//! repair after the fact. The compiler now rejects every integer operation whose
//! divisor is not proven nonzero, so surviving divisions need no guard.

mod common;

use std::path::PathBuf;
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
fn unproven_integer_division_is_a_compile_error() {
    // The divisor is read from the environment, so the compiler cannot prove it
    // nonzero. It must reject the program before emitting a runtime break.
    let src = r#"import "std/env.bv";

node main [beginprogram][true] {
    let z: Int = get_env_int("DEN");
    let d: Int = 1 / z;
    Print#(d as String);
    endprogram 0;
};
"#;
    let out = build("int_div_unproven", src);
    let stderr = String::from_utf8_lossy(&out.stderr).to_string();
    assert!(
        !out.status.success(),
        "an unproven integer divisor must be rejected at compile time"
    );
    assert!(
        stderr.contains("integer division by zero"),
        "the diagnostic must name the failure (SPEC 2.4), got: {stderr}"
    );
    assert!(
        stderr.contains("not proven nonzero") && stderr.contains("when z != 0"),
        "the diagnostic must state the missing proof and the fix, got: {stderr}"
    );
}

#[test]
fn constrained_integer_lhs_still_requires_divisor_proof() {
    let src = r#"import "std/env.bv";

node main [beginprogram][true] {
    let z: Int = get_env_int("DEN");
    let x: Int in 0..10 = 5;
    let d: Int = x / z;
    Print#(d as String);
    endprogram 0;
};
"#;
    let out = build("int_div_constrained", src);
    let stderr = String::from_utf8_lossy(&out.stderr).to_string();
    assert!(
        !out.status.success(),
        "a constrained integer lhs must still require a divisor proof"
    );
    assert!(
        stderr.contains("not proven nonzero") && stderr.contains("`z`"),
        "the constrained operation must name the unproven divisor, got: {stderr}"
    );
}

#[test]
fn proven_integer_division_emits_no_runtime_guard() {
    // The contract discharges the divisor proof for `100 / z`; the emitted
    // function therefore contains the division and no zero-divisor branch.
    let src = r#"defn div_by(z: Int) [z != 0][true] -> Int {
    term 100 / z;
};
node main [beginprogram][true] {
    Print#(div_by(4));
    endprogram 0;
};
"#;
    let ir = build_ok("int_div_proven", src);
    assert!(
        ir.contains(" = sdiv "),
        "the fixture emitted no integer division:\n{ir}"
    );
    assert!(
        !ir.contains("divzero") && !ir.contains("divcont"),
        "a proven integer division must not emit a runtime zero guard:\n{ir}"
    );
    let run = Command::new(root().join("int_div_proven"))
        .output()
        .expect("spawn binary");
    assert_eq!(String::from_utf8_lossy(&run.stdout).trim(), "25");
}

#[test]
fn explicit_trap_path_discharges_integer_division() {
    // `when z == 0 { trap; };` establishes `z != 0` on the fall-through path.
    let src = r#"import "std/env.bv";

node main [beginprogram][true] {
    let z: Int = get_env_int("DEN");
    when z == 0 { trap; };
    let d: Int = 1 / z;
    Print#(d as String);
    endprogram 0;
};
"#;
    let ir = build_ok("int_div_trap_guard", src);
    assert!(
        ir.contains(" = sdiv "),
        "the fixture emitted no division:\n{ir}"
    );
    assert!(
        !ir.contains("divzero") && !ir.contains("divcont"),
        "the explicit trap path must replace, not duplicate, the runtime guard:\n{ir}"
    );
    let ok = Command::new(root().join("int_div_trap_guard"))
        .env("DEN", "2")
        .output()
        .expect("spawn binary");
    assert!(ok.status.success());
    assert_eq!(String::from_utf8_lossy(&ok.stdout).trim(), "0");
    let trapped = Command::new(root().join("int_div_trap_guard"))
        .env("DEN", "0")
        .output()
        .expect("spawn binary");
    assert!(
        !trapped.status.success(),
        "the explicit trap path must abort when the divisor is zero"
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
fn constant_and_init_initializers_obey_integer_division_obligation() {
    // Top-level const/init initializers are expressions too. They must reach
    // the same checked-binding surface as `let`, not bypass inference.
    for (tag, declaration) in [
        ("int_div_const_init_const", "const Z: Int = 1 / 0;"),
        ("int_div_const_init_init", "init Z: Int = 1 / 0;"),
    ] {
        let src = format!(
            "{declaration}\nnode main [beginprogram][true] {{\n    endprogram 0;\n}};\n"
        );
        let out = build(tag, &src);
        let stderr = String::from_utf8_lossy(&out.stderr).to_string();
        assert!(
            !out.status.success(),
            "`{declaration}` must be rejected at compile time"
        );
        assert!(
            stderr.contains("integer division by zero"),
            "the declaration initializer must obey SPEC 2.4, got: {stderr}"
        );
    }
}

#[test]
fn constant_divisor_still_divides() {
    // The compiler proves the literal 4 nonzero, so the division lowers without
    // a zero-divisor compare or trap; the optimiser then folds 100 / 4 to 25.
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
        !ir.contains(" = icmp eq i64 4, 0")
            && !ir.contains(" = icmp eq i32 4, 0")
            && !ir.contains("divzero")
            && !ir.contains("divcont"),
        "a literal nonzero divisor must lower without a guard:\n{ir}"
    );
    let run = Command::new(root().join("int_div_const"))
        .output()
        .expect("spawn binary");
    assert_eq!(String::from_utf8_lossy(&run.stdout).trim(), "25");
}
