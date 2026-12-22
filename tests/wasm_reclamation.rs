//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//
// Regression: wasm32 discarded allocations must be reclaimed by a
// proof-directed region so repeated browser transactions do not exhaust
// linear memory or wrap i32 string pointers.
mod common;

use std::path::Path;
use std::process::Command;

const ROOT: &str = env!("CARGO_MANIFEST_DIR");

#[test]
fn wasm32_reclaims_discarded_allocations_across_transactions() {
    for tool in ["node", "llc", "wasm-ld"] {
        if Command::new(tool).arg("--version").output().is_err() {
            eprintln!("SKIP: {tool} unavailable");
            return;
        }
    }
    let out = common::scratch_root("wasm_reclamation");
    let _ = std::fs::remove_dir_all(&out);
    std::fs::create_dir_all(&out).unwrap();
    let fixture = Path::new(ROOT).join("tests/fixtures/wasm_reclamation.rbv");
    let build = Command::new(env!("CARGO_BIN_EXE_brievc"))
        .args([
            "build",
            &fixture.to_string_lossy(),
            "--split",
            "--out",
            &out.to_string_lossy(),
        ])
        .output()
        .expect("spawn brievc");
    assert!(
        build.status.success(),
        "fixture build failed:\n{}",
        String::from_utf8_lossy(&build.stderr)
    );
    let wasm = out.join("wasm_reclamation.wasm");
    let run = Command::new("node")
        .arg(Path::new(ROOT).join("tests/wasm_reclamation.mjs"))
        .arg(&wasm)
        .status()
        .expect("spawn node harness");
    assert!(run.success(), "wasm reclamation runtime regression failed");
}
