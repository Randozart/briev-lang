// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception

use std::process::Command;

#[test]
fn reclamation_explanation_reports_an_escape_without_changing_emission() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("ownership.bv");
    std::fs::write(
        &source,
        r#"
defn escaped_offset() -> Ptr {
    let base: Ptr = Malloc#(32);
    Store#(base, 42, 8);
    term PtrAdd#(base, 8);
}
node start [beginprogram][true] {
    Print#(escaped_offset() as Int);
    endprogram 0;
}
"#,
    )
    .unwrap();

    let build = |flags: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_brievc"))
            .args(["build", "--llvm", "--out"])
            .arg(dir.path())
            .arg(&source)
            .args(flags)
            .output()
            .unwrap()
    };
    let plain = build(&[]);
    let plain_stderr = String::from_utf8_lossy(&plain.stderr);
    assert!(plain.status.success(), "{plain_stderr}");
    assert!(!plain_stderr.contains("reclaim:"));
    let ir_path = dir.path().join("ownership.ll");
    let plain_ir = std::fs::read(&ir_path).unwrap();
    std::fs::remove_file(&ir_path).unwrap();

    let explained = build(&["--explain=reclaim"]);
    let stderr = String::from_utf8_lossy(&explained.stderr);
    assert_eq!(explained.status, plain.status, "{stderr}");
    assert_eq!(explained.stdout, plain.stdout);
    assert_eq!(std::fs::read(ir_path).unwrap(), plain_ir);
    assert!(
        stderr.lines().any(
            |line| line.starts_with("reclaim: callable 'escaped_offset':")
                && line.contains("an allocation can escape through an interior address")
        ),
        "{stderr}"
    );
}
