// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//! Regression coverage for statement-position `when` condition tables lowered
//! through the LLVM backend. The interpreter tests preserve guards by design;
//! this compiles, links and runs the same shape so lost guards cannot hide.

use std::process::Command;

const PROJECT_ROOT: &str = env!("CARGO_MANIFEST_DIR");

const SOURCE: &str = r#"
node main [beginprogram][true] {
    let first: Int = 0;
    when {
        false => { first = 1; },
        true => { first = 2; },
        true => { first = 3; },
        _ => { first = 4; },
    };
    println!(first);

    let second: Int = 0;
    when {
        false => { second = 10; },
        _ => { second = 20; },
    };
    println!(second);
    endprogram 0;
}
"#;

fn has_command(name: &str) -> bool {
    Command::new(name).arg("--version").output().is_ok()
}

#[test]
fn compiled_when_table_keeps_arm_guards() {
    if !has_command("clang") {
        eprintln!("SKIP: clang not available");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("when-table.bv");
    let out_dir = dir.path().join("out");
    std::fs::create_dir_all(&out_dir).unwrap();
    std::fs::write(&source, SOURCE).unwrap();

    let build = Command::new(env!("CARGO_BIN_EXE_brievc"))
        .args([
            "build",
            &source.to_string_lossy(),
            "--llvm",
            "--out",
            &out_dir.to_string_lossy(),
            "--stdlib-path",
            &format!("{PROJECT_ROOT}/lib/std"),
        ])
        .output()
        .expect("spawn brievc build");
    assert!(
        build.status.success(),
        "build failed:\n{}",
        String::from_utf8_lossy(&build.stderr)
    );

    let ll = out_dir.join("when-table.ll");
    let exe = out_dir.join("when-table");
    let link = Command::new("clang")
        .arg(&ll)
        .arg(format!("{PROJECT_ROOT}/lib/runtime/briev_rt.c"))
        .arg("-lm")
        .arg("-o")
        .arg(&exe)
        .output()
        .expect("spawn clang");
    assert!(
        link.status.success(),
        "link failed:\n{}",
        String::from_utf8_lossy(&link.stderr)
    );

    let run = Command::new(&exe)
        .output()
        .expect("run compiled when table");
    assert!(
        run.status.success(),
        "run failed:\n{}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&run.stdout).trim(),
        "2\n20",
        "statement-position when guards were lost during codegen"
    );
}
