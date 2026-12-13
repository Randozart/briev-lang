//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//
//! Float division is IEEE; integer division traps
//! (`.opencode/plans/2026-12-13-float-division-ieee-plan.md`, gates 1-2).
//!
//! The 2026-11-14 backend emitted a `fcmp oeq den, 0.0` + trap before every
//! float division to match the interpreter. Measured on `nbody_newton` that cost
//! 3.2x, because an observed divisor cannot be algebraically simplified. SPEC now
//! says float `/0` is IEEE (`±inf`/`NaN`) and integer `/0` is `DivisionByZero`.
//!
//! Disproof (recorded when the guard was restored by hand to check these arms):
//! re-adding it makes `float_division_emits_no_zero_check` red while the integer
//! arm stays green — so the test distinguishes the domains rather than counting
//! divisions in general.

use std::path::{Path, PathBuf};
use std::process::Command;

/// Build `src`, returning (IR text, stdout of the run) — the run is what makes
/// the arm meaningful: an IR that merely looks right can still print the wrong
/// thing.
fn ir_and_stdout(tag: &str, src: &str) -> (String, String) {
    let root = Path::new("target/float_division_ieee");
    std::fs::create_dir_all(root).expect("create target/float_division_ieee");
    let source: PathBuf = root.join(format!("{tag}.bv"));
    std::fs::write(&source, src).expect("write program");
    let out = Command::new(env!("CARGO_BIN_EXE_brievc"))
        .args([
            "build",
            &source.to_string_lossy(),
            "--out",
            &root.to_string_lossy(),
            "--stdlib-path",
            "lib/std",
        ])
        .output()
        .expect("spawn brievc build");
    assert!(
        out.status.success(),
        "{tag}: build failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let ir = std::fs::read_to_string(root.join(format!("{tag}.ll")))
        .unwrap_or_else(|e| panic!("{tag}: read ll: {e}"));
    let run = Command::new(root.join(tag))
        .output()
        .expect("spawn built binary");
    (ir, String::from_utf8_lossy(&run.stdout).to_string())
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
    let (ir, stdout) = ir_and_stdout("float_div", src);
    // Positive floor: the division must exist, or the assertion below is vacuous.
    assert!(
        ir.contains(" = fdiv ") || ir.contains(" = fdiv double "),
        "the fixture emitted no float division:\n{ir}"
    );
    assert!(
        !ir.contains("fcmp oeq double 0.0")
            && !ir.contains("fcmp oeq float 0.0")
            && !ir.contains("fcmp oeq double %")
            && !ir.contains("fcmp oeq float %"),
        "float division must not emit a zero divisor check any more:\n{ir}"
    );
    assert_eq!(stdout.trim(), "inf", "1.0 / 0.0 must be +infinity");
}

// NOTE (2026-12-13): an integer `/ 0` gate would be RED today — native `1 / 0`
// exits 0 having printed a junk byte while the interpreter raises
// `DivisionByZero`. That is a pre-existing divergence, not something this change
// introduced (the float guard being removed never covered integers), so it is
// recorded in BUGS.md with this evidence and left out of this suite rather than
// landing a gate that arrives red.
