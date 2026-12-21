// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//! Regression for #313: bounds written with constant shifts must prove the
//! same way as their decimal equivalents in `--verify-bodies`.

use std::process::Command;

fn build_report(source: &str) -> (i32, serde_json::Value) {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("shift_bounds.bv");
    std::fs::write(&file, source).unwrap();
    let report = dir.path().join("report.json");
    let output = Command::new(env!("CARGO_BIN_EXE_brievc"))
        .args(["build"])
        .arg(&file)
        .args(["--stdlib-path"])
        .arg(format!("{}/lib", env!("CARGO_MANIFEST_DIR")))
        .args(["--verify-bodies", "--verify-report"])
        .arg(&report)
        .args(["--llvm", "--out"])
        .arg(dir.path().join("out"))
        .env("BRIEV_HOME", env!("CARGO_MANIFEST_DIR"))
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("spawn brievc");
    let json = serde_json::from_slice(&std::fs::read(&report).expect("verify report written"))
        .expect("valid verify report JSON");
    (output.status.code().unwrap_or(-1), json)
}

#[test]
fn constant_shift_bounds_match_decimal_bounds() {
    let source = r#"
defn probe_mantissa(exp11: Int, mant: Int)
    [exp11 >= 0 && exp11 <= 2047 && mant >= 0 && mant < 1 << 52]
    [term >= 1 && term < 1 << 53]
    -> Int
{
    when exp11 == 0 && mant == 0 { term 1; };
    when exp11 == 0 && mant > 0 { term mant; };
    term mant + (1 << 52);
};

defn probe_mantissa_decimal(exp11: Int, mant: Int)
    [exp11 >= 0 && exp11 <= 2047 && mant >= 0 && mant < 4503599627370496]
    [term >= 1 && term < 9007199254740992]
    -> Int
{
    when exp11 == 0 && mant == 0 { term 1; };
    when exp11 == 0 && mant > 0 { term mant; };
    term mant + 4503599627370496;
};
"#;
    let (code, report) = build_report(source);
    assert_eq!(
        code, 0,
        "advisory verifier output must not fail the build: {report}"
    );
    let proven = report["proven"].as_array().expect("proven array");
    for name in ["probe_mantissa", "probe_mantissa_decimal"] {
        assert!(
            proven.iter().any(|entry| entry["name"] == name),
            "{name} must prove from constant-shift bounds: {report}"
        );
    }
    assert_eq!(
        report["violated"].as_array().map(Vec::len),
        Some(0),
        "{report}"
    );
}

#[test]
fn dynamic_bounds_keep_strict_proof_boundary() {
    let valid = r#"
defn probe_dynamic_bound_valid(x: Int, hi: Int)
    [x >= 0 && x < hi]
    [term >= 0 && term < hi]
    -> Int
{
    term x;
};
"#;
    let (code, report) = build_report(valid);
    assert_eq!(
        code, 0,
        "advisory verifier output must not fail the build: {report}"
    );
    let proven = report["proven"].as_array().expect("proven array");
    assert!(
        proven
            .iter()
            .any(|entry| entry["name"] == "probe_dynamic_bound_valid"),
        "strictly below a dynamic bound must prove: {report}"
    );
    assert_eq!(
        report["violated"].as_array().map(Vec::len),
        Some(0),
        "{report}"
    );

    let invalid = r#"
defn probe_dynamic_bound_invalid(x: Int, hi: Int)
    [x >= 0 && x < hi]
    [term >= 0 && term < hi]
    -> Int
{
    term x + 1;
};
"#;
    let (code, report) = build_report(invalid);
    assert_eq!(
        code, 0,
        "advisory verifier output must not fail the build: {report}"
    );
    // A counterexample depending on the input remains advisory. Pin the
    // declaration itself so an unrelated failure cannot satisfy the control.
    let unproven = report["unproven"].as_array().expect("unproven array");
    assert!(
        unproven
            .iter()
            .any(|entry| entry["name"] == "probe_dynamic_bound_invalid"),
        "x + 1 reaches the dynamic bound at x == hi - 1: {report}"
    );
    assert!(
        !report["proven"]
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| entry["name"] == "probe_dynamic_bound_invalid")
    );
}
