// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
mod common;

use std::path::Path;
use std::process::Command;

#[test]
fn web_frames_dispatch_member_and_qualified_nodes() {
    for tool in ["node", "llc", "wasm-ld"] {
        if Command::new(tool).arg("--version").output().is_err() {
            eprintln!("SKIP: {tool} unavailable");
            return;
        }
    }
    let out = common::scratch_root("rbv_nodes");
    std::fs::create_dir_all(&out).unwrap();
    for file in [
        "examples/readme/thermal-monitor.rbv",
        "tests/fixtures/rbv_mounted_sensor.rbv",
    ] {
        let html = out
            .join(Path::new(file).file_name().unwrap())
            .with_extension("html");
        let build = Command::new(env!("CARGO_BIN_EXE_brievc"))
            .args(["build", file, "--out"])
            .arg(&out)
            .status()
            .unwrap();
        assert!(build.success(), "{file} failed to compile");
        let run = Command::new("node")
            .arg("tests/rbv_nodes.mjs")
            .arg(html)
            .status()
            .unwrap();
        assert!(run.success(), "{file} failed its frame assertions");
    }
}
