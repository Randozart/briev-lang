//===----------------------------------------------------------------------===//
//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//
//===----------------------------------------------------------------------===//

use std::process::Command;

#[test]
fn global_receiver_in_object_method_is_retained() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("global_receiver.bv");
    std::fs::write(
        &source,
        r#"import "std/meta.bv";
obj Provider { defn answer() -> Int { term 7; } }
let provider: Provider = Provider {};
obj Forward { defn forward() -> Int { term provider.answer(); } }
node start [beginprogram][true] {
    let instance: Forward = Forward {};
    endprogram instance.forward();
}
"#,
    )
    .unwrap();

    let compiled = Command::new(env!("CARGO_BIN_EXE_brievc"))
        .arg("build")
        .arg(&source)
        .arg("--out")
        .arg(dir.path())
        .env("BRIEV_HOME", env!("CARGO_MANIFEST_DIR"))
        .output()
        .unwrap();
    assert!(
        compiled.status.success(),
        "{}",
        String::from_utf8_lossy(&compiled.stderr)
    );

    let execution = Command::new(dir.path().join("global_receiver"))
        .output()
        .unwrap();
    assert_eq!(
        execution.status.code(),
        Some(7),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&execution.stdout),
        String::from_utf8_lossy(&execution.stderr)
    );
}
