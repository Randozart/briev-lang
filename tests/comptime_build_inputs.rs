// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception

use std::process::Command;

#[test]
fn composite_consumes_build_inputs_before_runtime() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("build_inputs.bv");
    std::fs::write(&source, include_str!("fixtures/comptime_build_inputs.bv")).unwrap();
    let build = |prompt: &str, allow: bool| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_brievc"));
        command
            .arg("build")
            .arg(&source)
            .arg("--out")
            .arg(dir.path())
            .env("BRIEV_HOME", env!("CARGO_MANIFEST_DIR"))
            .env("BRIEV_TEST_BUILD_PROMPT", prompt);
        if allow {
            command.arg("--allow-sys-query");
        }
        command.output().unwrap()
    };
    let denied = build("first build", false);
    assert!(!denied.status.success());
    assert!(String::from_utf8_lossy(&denied.stderr).contains("requires capability 'SysQuery'"));

    for prompt in ["first build", "second build"] {
        let compiled = build(prompt, true);
        assert!(
            compiled.status.success(),
            "{}",
            String::from_utf8_lossy(&compiled.stderr)
        );
        let result = Command::new(dir.path().join("build_inputs"))
            .env("BRIEV_TEST_BUILD_PROMPT", "runtime value")
            .output()
            .unwrap();
        assert!(result.status.success());
        assert_eq!(
            String::from_utf8(result.stdout).unwrap(),
            format!("{prompt}\n20\n10\n30\nwork step\n")
        );
    }
}
