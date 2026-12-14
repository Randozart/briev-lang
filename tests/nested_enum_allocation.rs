//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//
//! Nested enum images must preserve every live payload word.
#![cfg(all(target_os = "linux", target_arch = "x86_64"))]
use std::{path::Path, process::Command};

fn checked(command: &mut Command) -> std::process::Output {
    let output = command.output().expect("start nested enum regression");
    assert!(
        output.status.success(),
        "{command:?}: {}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    output
}

#[test]
fn nested_enum_collection_images_are_in_bounds() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let has_valgrind = Command::new("valgrind")
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success());
    for hir in [false, true] {
        check_emission(root, hir, has_valgrind);
    }
}

fn check_emission(root: &Path, hir: bool, has_valgrind: bool) {
    let directory = tempfile::tempdir().unwrap();
    build_fixture(
        root,
        hir,
        "tests/fixtures/nested_enum_allocation.bv",
        directory.path(),
    );
    for level in ["-O0", "-O3"] {
        let binary = directory.path().join(format!("probe{level}"));
        checked(
            Command::new("clang")
                .arg(level)
                .arg(directory.path().join("nested_enum_allocation.ll"))
                .arg(root.join("lib/runtime/briev_rt.c"))
                .args(["-lm", "-ldl", "-o"])
                .arg(&binary),
        );
        checked(
            Command::new("timeout")
                .arg("20")
                .arg(&binary)
                .env("VALUE", "42"),
        );
        if has_valgrind {
            checked(
                Command::new("timeout")
                    .args(["90", "valgrind", "--error-exitcode=91", "--leak-check=no"])
                    .arg(&binary)
                    .env("VALUE", "42"),
            );
        }
    }
}

fn build_fixture(root: &Path, hir: bool, fixture: &str, directory: &Path) {
    checked(
        Command::new(env!("CARGO_BIN_EXE_brievc"))
            .current_dir(root)
            .env("BRIEV_HOME", root)
            .env("BRIEV_HIR_EMIT", if hir { "1" } else { "0" })
            .args([
                "build",
                fixture,
                "--stdlib-path",
                "lib",
                "--config-dir",
                "config",
                "--out",
            ])
            .arg(directory),
    );
}

#[test]
fn nested_enum_results_keep_independent_payloads() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    for hir in [false, true] {
        let directory = tempfile::tempdir().unwrap();
        build_fixture(root, hir, "tests/fixtures/enum_live.bv", directory.path());
        let binary = directory.path().join("enum_live");
        let output = checked(Command::new("timeout").arg("15").arg(binary));
        assert_eq!(
            output.stdout, b"37\n42\n19\n42\n23\nnegative\n",
            "hir={hir}"
        );
    }
}

// 2026-12-14 (#196): the normal link hid an out-of-bounds field load.
// Keep independent optimization levels until the verifier proves image bounds.
#[test]
fn generic_match_preserves_fields_across_link_modes() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let expected = include_bytes!("tier1/generic_struct_match.golden");
    for hir in [false, true] {
        let directory = tempfile::tempdir().unwrap();
        let dir = directory.path();
        build_fixture(root, hir, "tests/tier1/generic_struct_match.bv", dir);
        let run = |binary: &Path| checked(Command::new("timeout").arg("15").arg(binary));
        assert_eq!(
            run(&dir.join("generic_struct_match")).stdout,
            expected,
            "hir={hir}"
        );
        for level in ["-O0", "-O2", "-O3"] {
            let binary = dir.join(format!("generic{level}"));
            checked(
                Command::new("clang")
                    .arg(level)
                    .arg(dir.join("generic_struct_match.ll"))
                    .arg(root.join("lib/runtime/briev_rt.c"))
                    .args(["-lm", "-ldl", "-o"])
                    .arg(&binary),
            );
            assert_eq!(run(&binary).stdout, expected, "hir={hir}, {level}");
        }
    }
}
