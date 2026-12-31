// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//! End-to-end RBV regression for item-scoped expression controls.

use std::path::Path;
use std::process::Command;

const ROOT: &str = env!("CARGO_MANIFEST_DIR");

fn has(cmd: &str) -> bool {
    Command::new(cmd).arg("--version").output().is_ok()
}

#[test]
fn b_each_item_expression_controls_render_and_update() {
    if !has("node") || !has("llc") || !has("wasm-ld") {
        eprintln!("SKIP: node, llc or wasm-ld unavailable");
        return;
    }
    let out = std::env::temp_dir().join(format!(
        "rbv_item_expression_controls_{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&out);
    std::fs::create_dir_all(&out).unwrap();
    let fixture = Path::new(ROOT).join("tests/fixtures/rbv_item_expression_controls.rbv");
    let build = Command::new(env!("CARGO_BIN_EXE_brievc"))
        .current_dir(ROOT)
        .env("BRIEV_HOME", ROOT)
        .args([
            "build",
            &fixture.to_string_lossy(),
            "--out",
            &out.to_string_lossy(),
        ])
        .args(["--stdlib-path", "lib", "--config-dir", "config"])
        .output()
        .expect("spawn brievc");
    assert!(
        build.status.success(),
        "fixture build failed:\n{}",
        String::from_utf8_lossy(&build.stderr)
    );
    let html = std::fs::read_to_string(out.join("rbv_item_expression_controls.html")).unwrap();
    assert!(
        html.contains("visible: item =>") && html.contains("itemCompare"),
        "generated page must include the bounded item evaluator"
    );

    let harness = Path::new(ROOT).join("tests/rbv_item_expression_controls_browser.mjs");
    let browser = Command::new("node")
        .arg(&harness)
        .arg(&out)
        .env(
            "PLAYWRIGHT_MODULE",
            std::env::var("PLAYWRIGHT_MODULE").unwrap_or_else(|_| "playwright".to_string()),
        )
        .output()
        .expect("spawn headless browser harness");
    assert!(
        browser.status.code() != Some(1),
        "headless browser regression failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&browser.stdout),
        String::from_utf8_lossy(&browser.stderr)
    );
    if browser.status.code() == Some(3) {
        eprintln!(
            "SKIP: browser assertions unavailable:\n{}",
            String::from_utf8_lossy(&browser.stdout)
        );
    } else {
        assert!(
            browser.status.success(),
            "browser harness exited unexpectedly:\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&browser.stdout),
            String::from_utf8_lossy(&browser.stderr)
        );
    }
}
