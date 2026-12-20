//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//

//! Issue #327: a wasm RBV transaction must lower a `foreach` directly over a
//! nested struct-field collection (`file.module.bodies`) through the
//! collection's op Count/op At surface, not panic because its declared type
//! was one field level away.

mod common;

use briev_compiler::ir_verify::{IrVerify, verify_llvm_ir};
use std::path::Path;
use std::process::Command;

const ROOT: &str = env!("CARGO_MANIFEST_DIR");

fn has(cmd: &str) -> bool {
    Command::new(cmd).arg("--version").output().is_ok()
}

fn build_fixture(brievc: &str, out: &Path, hir_mode: &str) -> String {
    let fixture = Path::new(ROOT).join("tests/fixtures/issue327_nested_foreach.rbv");
    let build = Command::new(brievc)
        .current_dir(ROOT)
        .env("BRIEV_HOME", ROOT)
        .env("BRIEV_HIR_EMIT", hir_mode)
        .args([
            "build",
            &fixture.to_string_lossy(),
            "--split",
            "--out",
            &out.to_string_lossy(),
            "--stdlib-path",
            "lib",
            "--config-dir",
            "config",
        ])
        .output()
        .expect("spawn brievc");
    assert!(
        build.status.success(),
        "issue #327 build failed (BRIEV_HIR_EMIT={hir_mode}):\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&build.stdout),
        String::from_utf8_lossy(&build.stderr)
    );
    let ll = out.join("issue327_nested_foreach.ll");
    let ir = std::fs::read_to_string(&ll).expect("missing wasm LLVM IR");
    assert!(
        ir.contains("target triple = \"wasm32-"),
        "issue #327 must target wasm32:\n{ir}"
    );
    let loop_headers = ir
        .lines()
        .filter(|line| {
            let label = line.trim();
            label.starts_with("foreach.hdr") && label.ends_with(':')
        })
        .count();
    assert!(
        loop_headers >= 2,
        "both nested foreach loops must be emitted:\n{ir}"
    );
    match verify_llvm_ir(
        &ir,
        ll.to_string_lossy().as_ref(),
        "issue327_nested_foreach.ll",
    ) {
        IrVerify::Ok { .. } => {}
        IrVerify::Invalid(message) => {
            panic!("issue #327 emitted invalid wasm32 IR (BRIEV_HIR_EMIT={hir_mode}): {message}")
        }
    }
    ir
}

#[test]
fn nested_struct_field_foreach_builds_and_sums_on_wasm32() {
    if !["node", "llc", "wasm-ld"].iter().all(|tool| has(tool)) {
        eprintln!("SKIP: node, llc or wasm-ld unavailable");
        return;
    }
    let brievc = env!("CARGO_BIN_EXE_brievc");
    let root = common::scratch_root("issue327_nested_foreach_wasm");
    for (hir_mode, tag) in [("0", "hir0"), ("1", "hir1")] {
        let out = root.join(tag);
        std::fs::create_dir_all(&out).unwrap();
        let _ = build_fixture(brievc, &out, hir_mode);
        let run = Command::new("node")
            .arg(Path::new(ROOT).join("tests/issue327_nested_foreach_wasm.mjs"))
            .arg(out.join("issue327_nested_foreach.wasm"))
            .output()
            .expect("spawn wasm runtime harness");
        assert!(
            run.status.success(),
            "issue #327 wasm runtime failed (BRIEV_HIR_EMIT={hir_mode}):\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&run.stdout),
            String::from_utf8_lossy(&run.stderr)
        );
    }
}
