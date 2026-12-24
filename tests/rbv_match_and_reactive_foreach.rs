// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//! Closing regressions for grouped string `match` arms and reactive `foreach`
//! over a list-returning call. The native fixture covers Briev's reference test
//! path; the RBV fixture and Chromium harness cover generated web output and
//! update behavior.

mod common;

use std::path::Path;
use std::process::Command;

const ROOT: &str = env!("CARGO_MANIFEST_DIR");

fn has(cmd: &str) -> bool {
    Command::new(cmd).arg("--version").output().is_ok()
}

fn run_native_tests(brievc: &str, fixture: &Path, out: &Path) -> std::process::Output {
    Command::new(brievc)
        .current_dir(ROOT)
        .env("BRIEV_HOME", ROOT)
        .arg("test")
        .arg(fixture)
        .arg("--out")
        .arg(out)
        .arg("--tests-only")
        .output()
        .expect("spawn brievc test")
}

fn run_build(brievc: &str, source: &Path, out: &Path) -> std::process::Output {
    Command::new(brievc)
        .current_dir(ROOT)
        .env("BRIEV_HOME", ROOT)
        .arg("build")
        .arg(source)
        .arg("--out")
        .arg(out)
        .arg("--stdlib-path")
        .arg("lib")
        .arg("--config-dir")
        .arg("config")
        .output()
        .expect("spawn brievc build")
}

fn output_text(output: &std::process::Output) -> String {
    let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&output.stderr));
    text
}

#[test]
fn grouped_string_match_and_list_returning_foreach_native() {
    let brievc = env!("CARGO_BIN_EXE_brievc");
    let root = common::scratch_root("rbv_match_and_reactive_foreach_native");
    let out = root.join("out");
    let fixture = Path::new(ROOT).join("tests/fixtures/grouped_match_and_reactive_foreach.bv");
    let result = run_native_tests(brievc, &fixture, &out);
    let log = output_text(&result);
    assert!(result.status.success(), "native fixture failed:\n{log}");
    assert!(
        log.contains("TEST grouped_string_match_selects_each_alternative_and_fallback#1 PASS"),
        "{log}"
    );
    assert!(
        log.contains("TEST reactive_foreach_over_list_returning_call#1 PASS"),
        "{log}"
    );
    assert!(log.contains("2/2 tests passed"), "{log}");
}

#[test]
fn grouped_string_match_and_list_returning_foreach_rbv_browser() {
    if !has("node") || !has("llc") || !has("wasm-ld") {
        eprintln!("SKIP: node, llc or wasm-ld unavailable");
        return;
    }
    let brievc = env!("CARGO_BIN_EXE_brievc");
    let root = common::scratch_root("rbv_match_and_reactive_foreach_browser");
    let out = root.join("bundle");
    std::fs::create_dir_all(&out).unwrap();
    let fixture = Path::new(ROOT).join("tests/fixtures/rbv_match_and_reactive_foreach.rbv");
    let build = run_build(brievc, &fixture, &out);
    assert!(
        build.status.success(),
        "RBV fixture build failed:\n{}",
        output_text(&build)
    );
    let html = out.join("rbv_match_and_reactive_foreach.html");
    assert!(html.exists(), "missing bundled page: {}", html.display());

    let harness = Path::new(ROOT).join("tests/rbv_match_and_reactive_foreach_browser.mjs");
    let browser = Command::new("node")
        .arg(&harness)
        .arg(&html)
        .output()
        .expect("spawn browser harness");
    let log = output_text(&browser);
    assert!(
        browser.status.code() != Some(1),
        "browser regression failed:\n{log}"
    );
    if browser.status.code() == Some(3) {
        eprintln!("SKIP: browser assertions unavailable:\n{log}");
    } else {
        assert!(
            browser.status.success(),
            "browser harness exited unexpectedly:\n{log}"
        );
    }
}
