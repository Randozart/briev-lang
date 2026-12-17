// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
mod common;

use std::path::Path;
use std::process::Command;

const ROOT: &str = env!("CARGO_MANIFEST_DIR");

#[test]
fn conditional_string_owner_runs_without_invalid_free_in_wasm() {
    for tool in ["node", "llc", "wasm-ld"] {
        if Command::new(tool).arg("--version").output().is_err() {
            eprintln!("SKIP: {tool} unavailable");
            return;
        }
    }
    let out = common::scratch_root("rbv_owned_storage_wasm");
    let _ = std::fs::remove_dir_all(&out);
    std::fs::create_dir_all(&out).unwrap();
    let fixture = Path::new(ROOT).join("tests/fixtures/owned_storage_control_flow_wasm.rbv");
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
    let wasm = out.join("owned_storage_control_flow_wasm.wasm");
    let run = Command::new("node")
        .arg(Path::new(ROOT).join("tests/rbv_owned_storage_wasm.mjs"))
        .arg(&wasm)
        .status()
        .expect("spawn node harness");
    assert!(run.success(), "wasm runtime regression failed");
}
