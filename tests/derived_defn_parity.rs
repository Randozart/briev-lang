//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//
//! Reference-only `:=` derived defns execute the referenced body in both
//! engines, including renamed parameters, chains, and derived obj members.
//!
//! 2026-12-23: the backend used to emit the empty authored body (returning
//! zero, or panicking on member return types), and the interpreter ignored
//! the derivation entirely. The shared frontend rewrite now turns a
//! reference-only definition into the call its chain names; the interpreter
//! applies the same body at registration for direct AST loading.
#![cfg(all(target_os = "linux", target_arch = "x86_64"))]
use std::{fs, path::Path, process::Command};

const SOURCE: &str = r#"
import "std/io.bv";
defn ref(x: Int) -> Int { term x + 1; };
defn g(alpha: Int) -> Int := ref;
defn f(beta: Int) -> Int := g;
defn helper(a: Box, x: Int) -> Int { term a.v + x; };
obj Box {
    v: Int;
    defn plus(this: Box, x: Int) -> Int := helper;
};
node main [beginprogram][true] {
    Print#((f(2) * 10 + g(5)) as String);
    Print#("\n");
    let b: Box = Box { v: 10 };
    Print#((b.plus(5)) as String);
    Print#("\n");
    endprogram 0;
};
"#;

fn checked(command: &mut Command) -> std::process::Output {
    let output = command.output().expect("start derived defn regression");
    assert!(
        output.status.success(),
        "{command:?}: {}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    output
}

fn verify_native(hir: bool) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("derived_defn.bv");
    fs::write(&input, SOURCE).unwrap();

    let mut compiler = Command::new(env!("CARGO_BIN_EXE_brievc"));
    compiler
        .current_dir(root)
        .env("BRIEV_HOME", root)
        .env("BRIEV_HIR_EMIT", if hir { "1" } else { "0" })
        .arg("build")
        .arg(&input)
        .arg("--llvm")
        .args(["--stdlib-path", "lib", "--config-dir", "config", "--out"])
        .arg(directory.path());
    checked(&mut compiler);

    let ll = directory.path().join("derived_defn.ll");
    for level in ["-O0", "-O3"] {
        let binary = directory.path().join(format!("probe{level}"));
        checked(
            Command::new("clang")
                .arg(level)
                .arg(&ll)
                .arg(root.join("lib/runtime/briev_rt.c"))
                .args(["-lm", "-ldl", "-o"])
                .arg(&binary),
        );
        let output = checked(Command::new("timeout").arg("20").arg(&binary));
        assert_eq!(output.stdout, b"36\n15\n", "HIR={hir} {level}");
    }
}

#[test]
fn derived_defn_bodies_execute_in_native_ast_and_hir() {
    for hir in [false, true] {
        verify_native(hir);
    }
}

#[test]
fn derived_defn_bodies_execute_in_test_blocks() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("derived_test.bv");
    fs::write(
        &input,
        r#"
defn ref(x: Int) -> Int { term x + 1; };
defn g(alpha: Int) -> Int := ref;
defn f(beta: Int) -> Int := g;
defn helper(a: Box, x: Int) -> Int { term a.v + x; };
obj Box {
    v: Int;
    defn plus(this: Box, x: Int) -> Int := helper;
};
test derived_body {
    expect f(2) == 3;
    expect g(5) == 6;
    let b: Box = Box { v: 10 };
    expect b.plus(5) == 15;
};
"#,
    )
    .unwrap();
    let output = checked(
        Command::new(env!("CARGO_BIN_EXE_brievc"))
            .current_dir(root)
            .env("BRIEV_HOME", root)
            .arg("test")
            .arg(&input)
            .args(["--tests-only", "--out"])
            .arg(directory.path().join("out")),
    );
    let log = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(log.contains("TEST derived_body#1 PASS"), "{log}");
    assert!(log.contains("1/1 tests passed"), "{log}");
}

#[test]
fn missing_derived_target_is_an_explicit_compile_error() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("missing_derived.bv");
    fs::write(
        &input,
        "defn f(x: Int) -> Int := missing_ref;\n\
         node main [beginprogram][true] { endprogram 0; };\n",
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_brievc"))
        .current_dir(root)
        .env("BRIEV_HOME", root)
        .arg("check")
        .arg(&input)
        .args(["--stdlib-path", "lib", "--config-dir", "config"])
        .output()
        .expect("spawn brievc check");
    assert!(!output.status.success(), "missing reference must fail");
    let log = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        log.contains("missing_ref") && log.contains("not defined in this program"),
        "the diagnostic names the missing derivation target:\n{log}"
    );
}
