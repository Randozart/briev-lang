//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//

//! #312: `--no-std` must compile integer-only programs without the CLI
//! prelude anchor dragging in std/cli.bv's fresh_string/str_to_int/str_to_float
//! dependencies, while the normal prelude still loads for import-free roots.

#![cfg(all(target_os = "linux", target_arch = "x86_64"))]

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn build(source: &str, args: &[&str]) -> (tempfile::TempDir, Output) {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("probe.bv");
    fs::write(&input, source).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_brievc"))
        .env("BRIEV_HOME", root())
        .arg("build")
        .arg(&input)
        .args(["--stdlib-path", "lib", "--config-dir", "config", "--out"])
        .arg(dir.path())
        .args(args)
        .output()
        .unwrap();
    (dir, output)
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

const INTEGER_ONLY: &str = r#"
let base: Int = 5;
let scaled: Int = base * 2 + 1;
defn add(a: Int, b: Int) -> Int { term a + b; };
let answer: Int = add(scaled, base);
"#;

#[test]
fn integer_only_program_builds_without_std_prelude() {
    let (dir, output) = build(INTEGER_ONLY, &["--no-std"]);
    let error = stderr(&output);
    assert!(
        output.status.success(),
        "integer-only --no-std build failed:\n{error}"
    );
    assert!(
        dir.path().join("probe").is_file(),
        "the build must emit its executable:\n{error}"
    );
    for helper in ["fresh_string", "str_to_int", "str_to_float"] {
        assert!(
            !error.contains(helper),
            "--no-std must not report a missing {helper} helper:\n{error}"
        );
    }
}

#[test]
fn import_free_prelude_program_still_builds() {
    // `List<Int>` comes from std/collections.bv, which only the normal
    // prelude injects. There is no user import and no entry!/args! macro, so
    // this pins that the prelude no longer depends on the removed cli.bv
    // anchor.
    let source = r#"
defn count_items() -> Int {
    let values: List<Int> = [1, 2, 3];
    term values::Length;
};
let result: Int = count_items();
"#;
    let (_dir, output) = build(source, &[]);
    let error = stderr(&output);
    assert!(
        output.status.success(),
        "import-free .bv program must still receive the prelude:\n{error}"
    );
}

#[test]
fn entry_macro_program_still_builds_with_native_prelude() {
    let source = r#"
let done: Bool = false;
node run [entry!("run")][done] {
    done = true;
    term;
};
"#;
    let (dir, output) = build(source, &[]);
    let error = stderr(&output);
    assert!(
        output.status.success(),
        "entry!/args! must still resolve through the native prelude:\n{error}"
    );
    assert!(
        dir.path().join("probe").is_file(),
        "executable missing:\n{error}"
    );
}
