//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//
//! Projection intrinsics
//! (`.opencode/plans/2026-12-11-projection-and-layout-ratchet.md` §3).
//!
//! `StringData#(s)` exists so a program can obtain a String's byte region
//! without dropping to the raw floor and adding the header offset by hand. The
//! header is a compiler fact; the `+ 8` belonged in the backend, not in 52
//! stdlib sites.
//!
//! The gate is EXECUTION equality, not IR equality: the projection emits a
//! `getelementptr` while the arithmetic emits `ptrtoint`/`add`/`inttoptr`, so the
//! IR legitimately differs. What must match is the byte a program observes —
//! compared here by running both forms and diffing stdout.

mod common;

use std::path::PathBuf;
use std::process::Command;

/// Build and run one program, returning its stdout.
fn stdout_of(tag: &str, src: &str) -> String {
    let root_buf = common::scratch_root("projections");
    let root = root_buf.as_path();
    std::fs::create_dir_all(root).expect("create target/projections");
    let source: PathBuf = root.join(format!("{tag}.bv"));
    std::fs::write(&source, src).expect("write program");
    let out = Command::new(env!("CARGO_BIN_EXE_brievc"))
        .args([
            "build",
            &source.to_string_lossy(),
            "--out",
            &root.to_string_lossy(),
            "--stdlib-path",
            "lib/std",
        ])
        .output()
        .expect("spawn brievc build");
    assert!(
        out.status.success(),
        "{tag}: build failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let binary = root.join(tag);
    let run = Command::new(&binary)
        .output()
        .unwrap_or_else(|e| panic!("{tag}: cannot run {}: {e}", binary.display()));
    assert!(
        run.status.success(),
        "{tag}: exited {:?}: {}",
        run.status,
        String::from_utf8_lossy(&run.stderr)
    );
    String::from_utf8_lossy(&run.stdout).to_string()
}

#[test]
fn string_data_matches_the_header_arithmetic() {
    // A: the projection. B: the arithmetic it replaces. Both read the first byte
    // of "AB" (ASCII 65) and print it.
    let projected = stdout_of(
        "string_data_projection",
        r#"
node main [beginprogram][true] {
    let s: String = "AB";
    let p: Ptr<Bit<8>> = StringData#(s);
    Print#(Load#(p as Int, 1));
    endprogram 0;
}
"#,
    );
    let arithmetic = stdout_of(
        "string_data_arithmetic",
        r#"
node main [beginprogram][true] {
    let s: String = "AB";
    let b: Int = Load#((s as Data) as Int + 8, 1);
    Print#(b);
    endprogram 0;
}
"#,
    );
    assert_eq!(
        projected, arithmetic,
        "the projection must address the same byte as the header arithmetic"
    );
    // Non-vacuous: the byte was actually read (65 == 'A'), so the comparison
    // cannot pass on two empty outputs.
    assert_eq!(projected.trim(), "65", "the first byte of \"AB\" is 'A'");
}

#[test]
fn string_projection_agrees_in_interpreted_and_native_execution() {
    let name = "string_projection_abi";
    let source = r#"
defn literal_layout(s: String) -> Bool {
    let p: Int = StringData#(s) as Int;
    let header: Int = (s as Data) as Int;
    term p - header == 8 && StringData#(s) as Int - p == 0 &&
        Load#(header, 8) == 3 && Load#(p, 1) == 65 &&
        Load#(p + 1, 1) == 195 && Load#(p + 2, 1) == 169 && Load#(p + 3, 1) == 0;
};
defn heap_layout() -> Bool {
    let header: Int = Alloc#(10) as Int;
    Store#(header, 1, 8);
    Store#(header + 8, 65, 1);
    Store#(header + 9, 0, 1);
    let s: String = (header as Data) as String;
    let second: String = (header as Data) as String;
    let p: Int = StringData#(s) as Int;
    Store#(p, 66, 1);
    term p - ((s as Data) as Int) == 8 && Load#(header + 8, 1) == 65 &&
        Load#(StringData#(second) as Int, 1) == 65 && s == "B";
};
defn layout() -> Bool {
    term literal_layout("Aé") && heap_layout() && Load#(StringData#("") as Int, 1) == 0;
};
test string_layout { expect layout(); };
node main [beginprogram][true] { Print#(layout()); endprogram 0; };
"#;
    assert_eq!(stdout_of(name, source).trim(), "true");
    let file = common::scratch_root("projections").join(format!("{name}.bv"));
    let result = Command::new(env!("CARGO_BIN_EXE_brievc"))
        .arg("test")
        .arg(file)
        .output()
        .expect("run interpreter tests");
    assert!(
        result.status.success(),
        "{}{}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );
}
