// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//! GitHub #320: the compiler lowers a condition table to a statement-position
//! `match`; `--verify-bodies` must prove its pure numeric term arms instead of
//! skipping the table as an unsupported expression.
use std::path::Path;

const SOURCE: &str = r#"
defn guards(x: Int) [true][term == 0 || term == 1] -> Int {
    when x == 0 { term 1; };
    term 0;
};

defn table(x: Int) [true][term == 0 || term == 1] -> Int {
    when {
        x == 0 => { term 1; },
        _ => { term 0; },
    };
};
"#;

#[test]
fn issue_320_condition_table_is_proven_end_to_end() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("when-table.bv");
    let out = dir.path().join("out");
    let report_path = dir.path().join("report.json");
    std::fs::write(&source, SOURCE).unwrap();

    let status = std::process::Command::new(env!("CARGO_BIN_EXE_brievc"))
        .arg("build")
        .arg(&source)
        .args(["--llvm", "--out"])
        .arg(&out)
        .arg("--verify-report")
        .arg(&report_path)
        .env("BRIEV_HOME", env!("CARGO_MANIFEST_DIR"))
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("spawn brievc");
    assert!(
        report_path.exists(),
        "report must be written: {}\nstdout:\n{}\nstderr:\n{}",
        Path::new(&report_path).display(),
        String::from_utf8_lossy(&status.stdout),
        String::from_utf8_lossy(&status.stderr)
    );
    let report: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&report_path).unwrap()).unwrap();
    assert!(
        status.status.success(),
        "both issue-320 defns should prove\n{report}\nstderr:\n{}",
        String::from_utf8_lossy(&status.stderr)
    );
    for name in ["guards", "table"] {
        assert!(
            report["proven"]
                .as_array()
                .unwrap()
                .iter()
                .any(|entry| entry["name"] == name),
            "expected `{name}` to be proven: {report}"
        );
        assert!(
            report["skipped"]
                .as_array()
                .unwrap()
                .iter()
                .all(|entry| entry["name"] != name),
            "expected no skip for `{name}`: {report}"
        );
    }
}
