//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//
use std::{fs, process::Command};

const READ_EXAMPLE: &str = r#"import "std/io.bv";

node entry [beginprogram][true] {
    let value: Int = ReadPhysReg#("sp");
    Print#(value > 0);
    endprogram 0;
};
"#;

const WRITE_EXAMPLE: &str = r#"import "std/io.bv";

node entry [beginprogram][true] {
    let before: Int = 0;
    let value: Int = WritePhysReg#("r0", before + 1);
    Print#(value > 0);
    endprogram 0;
};
"#;

#[test]
fn wasm32_physreg_errors_are_cli_diagnostics() {
    let dir = tempfile::tempdir().unwrap();
    for (stem, source, register) in [("read", READ_EXAMPLE, "sp"), ("write", WRITE_EXAMPLE, "r0")] {
        let source_path = dir.path().join(format!("{stem}.bv"));
        let out_path = dir.path().join(format!("{stem}.ll"));
        fs::write(&source_path, source).unwrap();

        let output = Command::new(env!("CARGO_BIN_EXE_brievc"))
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .arg("build")
            .arg(&source_path)
            .arg("--stdlib-path")
            .arg("lib")
            .arg("--llvm")
            .arg("--triple")
            .arg("wasm32-unknown-wasi")
            .arg("--out")
            .arg(dir.path())
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        let quoted = format!("`{register}`");

        assert!(!output.status.success(), "{stderr}");
        assert!(stderr.contains(quoted.as_str()), "{stderr}");
        assert!(stderr.contains("wasm32"), "{stderr}");
        assert!(!stderr.contains("{name}"), "{stderr}");
        assert!(!stderr.contains("{family}"), "{stderr}");
        assert!(
            stderr.contains("write the target's own spelling"),
            "{stderr}"
        );
        assert!(
            stderr.contains("remove ReadPhysReg#/WritePhysReg#"),
            "{stderr}"
        );
        assert!(!stderr.contains("bad-registers.dbvl"), "{stderr}");
        assert!(!stderr.contains("panicked at"), "{stderr}");
        assert!(!out_path.exists(), "diagnostic must precede output write");
    }
}
