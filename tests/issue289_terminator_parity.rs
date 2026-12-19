// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//! Issue #289 Slice 2: compiler-backed terminator diagnostics and source-format
//! parity fixtures.
//!
//! Every fixture is written into a temporary directory and built/run through
//! the real `brievc` binary. The assertions pin observable CLI behavior:
//! exact output bytes for `.bv` and formatted `.f.bv` programs, exact
//! terminator locations, and recovery after correcting the same source path.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const PROJECT_ROOT: &str = env!("CARGO_MANIFEST_DIR");

fn write_source(dir: &Path, name: &str, source: &str) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, source).expect("write fixture source");
    path
}

fn brievc(args: &[&str], cache: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_brievc"))
        .args(args)
        .env("XDG_CACHE_HOME", cache)
        .output()
        .expect("spawn brievc")
}

fn output_text(output: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

fn assert_check_ok(source: &Path, cache: &Path) {
    let lib = Path::new(PROJECT_ROOT).join("lib");
    let output = brievc(
        &[
            "check",
            source.to_str().expect("utf-8 source path"),
            "--stdlib-path",
            lib.to_str().expect("utf-8 lib path"),
        ],
        cache,
    );
    assert!(
        output.status.success(),
        "check failed for {}:\n{}",
        source.display(),
        output_text(&output)
    );
}

fn assert_check_fails(source: &Path, cache: &Path, expected: &str) -> String {
    let lib = Path::new(PROJECT_ROOT).join("lib");
    let output = brievc(
        &[
            "check",
            source.to_str().expect("utf-8 source path"),
            "--stdlib-path",
            lib.to_str().expect("utf-8 lib path"),
        ],
        cache,
    );
    let text = output_text(&output);
    assert!(
        !output.status.success(),
        "check unexpectedly passed:\n{text}"
    );
    assert!(text.contains(expected), "expected {expected:?} in:\n{text}");
    assert!(!text.contains("0:0"), "location was lost to 0:0:\n{text}");
    text
}

fn build_and_run(source: &Path, out_dir: &Path, cache: &Path) -> Vec<u8> {
    std::fs::create_dir_all(out_dir).expect("create output directory");
    let lib = Path::new(PROJECT_ROOT).join("lib");
    let build = brievc(
        &[
            "build",
            source.to_str().expect("utf-8 source path"),
            "--out",
            out_dir.to_str().expect("utf-8 output path"),
            "--stdlib-path",
            lib.to_str().expect("utf-8 lib path"),
        ],
        cache,
    );
    assert!(
        build.status.success(),
        "build failed for {}:\n{}",
        source.display(),
        output_text(&build)
    );
    let binary = out_dir.join(source.file_stem().expect("source file stem"));
    let run = Command::new(&binary)
        .output()
        .expect("run compiled fixture");
    assert!(
        run.status.success(),
        "compiled fixture failed for {}:\n{}",
        source.display(),
        output_text(&run)
    );
    run.stdout
}

#[test]
fn bv_and_formatted_greetings_produce_the_same_bytes() {
    let dir = tempfile::tempdir().expect("tempdir");
    let cache = dir.path().join("cache");
    let bv = write_source(dir.path(), "greeting.bv", "println!(\"Hello World\");\n");
    let fbv = write_source(dir.path(), "greeting.f.bv", "println!(\"Hello World\")\n");

    let bv_output = build_and_run(&bv, &dir.path().join("out-bv"), &cache);
    let fbv_output = build_and_run(&fbv, &dir.path().join("out-fbv"), &cache);

    assert_eq!(bv_output, b"Hello World\n");
    assert_eq!(fbv_output, bv_output);
}

#[test]
fn empty_println_emits_exactly_one_newline() {
    let dir = tempfile::tempdir().expect("tempdir");
    let cache = dir.path().join("cache");
    let bv = write_source(dir.path(), "blank.bv", "println!();\n");
    let fbv = write_source(dir.path(), "blank.f.bv", "println!()\n");

    assert_eq!(
        build_and_run(&bv, &dir.path().join("out-bv"), &cache),
        b"\n"
    );
    assert_eq!(
        build_and_run(&fbv, &dir.path().join("out-fbv"), &cache),
        b"\n"
    );
}

#[test]
fn terminator_diagnostics_report_useful_lines_and_columns() {
    let dir = tempfile::tempdir().expect("tempdir");
    let cache = dir.path().join("cache");

    let missing = write_source(dir.path(), "missing.bv", "println!(\"Hello World\")");
    assert_check_fails(
        &missing,
        &cache,
        "line 1: expected Semicolon, found end of file at 1:24",
    );

    let multiline = write_source(
        dir.path(),
        "multiline.bv",
        "let x: Int = 1;\nprintln!(\"x\")",
    );
    assert_check_fails(
        &multiline,
        &cache,
        "line 2: expected Semicolon, found end of file at 2:14",
    );

    let illegal = write_source(dir.path(), "illegal.f.bv", "println!(\"Hello World\");");
    assert_check_fails(
        &illegal,
        &cache,
        "formatted-source error: invalid expression: semicolon terminators (';') are forbidden in formatted (.f) sources; delimit blocks with indentation instead at 1:24",
    );
}

#[test]
fn corrected_source_at_the_same_path_checks_and_runs() {
    let dir = tempfile::tempdir().expect("tempdir");
    let cache = dir.path().join("cache");
    let cases = [
        (
            "retry.bv",
            "println!(\"Hello World\")",
            "println!(\"Hello World\");\n",
        ),
        (
            "retry.f.bv",
            "println!(\"Hello World\");",
            "println!(\"Hello World\")\n",
        ),
    ];

    for (name, invalid, corrected) in cases {
        let path = write_source(dir.path(), name, invalid);
        let lib = Path::new(PROJECT_ROOT).join("lib");
        let failed = brievc(
            &[
                "check",
                path.to_str().expect("utf-8 source path"),
                "--stdlib-path",
                lib.to_str().expect("utf-8 lib path"),
            ],
            &cache,
        );
        assert!(
            !failed.status.success(),
            "{name}: first check unexpectedly passed:\n{}",
            output_text(&failed)
        );

        std::fs::write(&path, corrected).expect("rewrite corrected source");
        assert_check_ok(&path, &cache);
        let output = build_and_run(&path, &dir.path().join(format!("out-{name}")), &cache);
        assert_eq!(output, b"Hello World\n", "{name}");
    }
}
