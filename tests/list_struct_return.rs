//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//
//! A `defn` that creates a `List<struct>`, appends to it, and returns it must
//! hand back live element storage.
//!
//! 2026-11-28: `dest <- value` was invisible to the owned-storage release pass,
//! so an owned local named inside the inserted value (a struct's nested `List`
//! field, or a directly inserted nested list) was destroyed at the defn's exit
//! while the returned container still referenced it. The caller read a freed
//! handle and the program segfaulted. See BUGS.md 2026-11-22.
//!
//! Building the fixture fails if the IR is invalid; the -O0/-O3 run pins the
//! values and, before the fix, crashed with SIGSEGV.
#![cfg(all(target_os = "linux", target_arch = "x86_64"))]
use std::{path::Path, process::Command};

fn checked(command: &mut Command) -> std::process::Output {
    let output = command
        .output()
        .expect("start list-struct-return regression");
    assert!(
        output.status.success(),
        "{command:?}: {}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    output
}

fn verify_mode(hir: bool, fixture: &str, expected: &[u8]) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let directory = tempfile::tempdir().unwrap();
    let mut compiler = Command::new(env!("CARGO_BIN_EXE_brievc"));
    compiler.env("BRIEV_HIR_EMIT", if hir { "1" } else { "0" });
    checked(
        compiler
            .current_dir(root)
            .env("BRIEV_HOME", root)
            .arg("build")
            .arg(format!("tests/fixtures/load/{fixture}.bv"))
            .args(["--stdlib-path", "lib", "--config-dir", "config", "--out"])
            .arg(directory.path()),
    );

    let ll = directory.path().join(format!("{fixture}.ll"));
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
        let output = checked(
            Command::new("timeout")
                .env("BRIEV_ADDRESS_VALUE", "runtime")
                .arg("20")
                .arg(&binary),
        );
        assert_eq!(output.stdout, expected);
    }
}

#[test]
fn list_struct_return_executes() {
    for hir in [false, true] {
        verify_mode(hir, "list_struct_return", b"a 11\n7\n");
    }
}

#[test]
fn reflected_local_address_round_trips() {
    for hir in [false, true] {
        verify_mode(hir, "reflected_local_address", b"originalruntime");
    }
}

#[test]
fn member_assignment_copies_the_entire_returned_record() {
    for hir in [false, true] {
        verify_mode(hir, "returned_struct_member", b"new\n");
        verify_mode(hir, "returned_struct_offset", b"11\n7\n11\n13\n");
    }
}
