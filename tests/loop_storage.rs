//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//

use std::process::Command;

#[test]
fn nested_counters_and_shadowed_locals_survive_repeated_wasm_calls() {
    if ["node", "llc", "wasm-ld", "opt"]
        .iter()
        .any(|tool| Command::new(tool).arg("--version").output().is_err())
    {
        eprintln!("SKIP: Wasm runtime or LLVM tools unavailable");
        return;
    }
    let root = tempfile::tempdir_in("target").unwrap();
    for mode in ["0", "1"] {
        let out = root.path().join(mode);
        std::fs::create_dir_all(&out).unwrap();
        let build = Command::new(env!("CARGO_BIN_EXE_brievc"))
            .env("BRIEV_HOME", env!("CARGO_MANIFEST_DIR"))
            .env("BRIEV_HIR_EMIT", mode)
            .args([
                "build",
                "tests/fixtures/loop_storage.rbv",
                "--split",
                "--out",
            ])
            .arg(&out)
            .output()
            .unwrap();
        assert!(
            build.status.success(),
            "HIR {mode}: {}",
            String::from_utf8_lossy(&build.stderr)
        );
        let run = Command::new("node")
            .arg("tests/loop_storage.mjs")
            .arg(out.join("loop_storage.wasm"))
            .output()
            .unwrap();
        assert!(
            run.status.success(),
            "HIR {mode}: {}",
            String::from_utf8_lossy(&run.stderr)
        );
    }
}
