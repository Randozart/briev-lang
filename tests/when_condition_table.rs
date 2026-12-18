// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//! End-to-end interpreter coverage for multi-branch `when` condition tables
//! and the value-dispatch match forms they lower beside.

use std::process::Command;

fn run_tests(src: &str) -> (bool, String) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("when_table.bv"), src).unwrap();
    let out = dir.path().join("out");
    let output = Command::new(env!("CARGO_BIN_EXE_brievc"))
        .args(["test"])
        .arg(dir.path())
        .arg("--out")
        .arg(&out)
        .arg("--tests-only")
        .env("BRIEV_HOME", env!("CARGO_MANIFEST_DIR"))
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("spawn brievc test");
    let mut log = String::from_utf8_lossy(&output.stdout).into_owned();
    log.push_str(&String::from_utf8_lossy(&output.stderr));
    (output.status.success(), log)
}

#[test]
fn when_table_selects_first_true_arm_and_skips_others() {
    let src = r#"
test first_true_wins {
    let result: Int = 0;
    when {
        false => { result = 1; },
        true => { result = 2; },
        true => { result = 3; },
        _ => { result = 4; },
    };
    expect result == 2;
};

test explicit_fallback_runs {
    let result: Int = 0;
    when {
        false => { result = 1; },
        _ => { result = 7; },
    };
    expect result == 7;
};

test existing_when_block_condition_still_works {
    let result: Int = 0;
    when { true } {
        result = 9;
    };
    expect result == 9;
};
"#;
    let (ok, log) = run_tests(src);
    assert!(ok, "condition-table interpreter tests failed:\n{log}");
    assert!(log.contains("3/3 tests passed"), "{log}");
}

#[test]
fn match_guards_ranges_and_alternatives_disagree_cleanly() {
    let src = r#"
test match_value_dispatch_forms {
    let value: Int = 5;
    let selected: Int = match value {
        0 | 2 => 10,
        3..=5 => 20,
        n when n > 10 => 30,
        _ => 40,
    };
    expect selected == 20;
    let fallback: Int = match value {
        0 | 2 => 10,
        n when n > 10 => 30,
        _ => 40,
    };
    expect fallback == 40;
};
"#;
    let (ok, log) = run_tests(src);
    assert!(ok, "match dispatch interpreter test failed:\n{log}");
    assert!(log.contains("1/1 tests passed"), "{log}");
}
