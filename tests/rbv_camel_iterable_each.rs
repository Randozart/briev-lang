// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
mod common;

use std::path::Path;
use std::process::Command;

const ROOT: &str = env!("CARGO_MANIFEST_DIR");

fn has(cmd: &str) -> bool {
    Command::new(cmd).arg("--version").output().is_ok()
}

fn run_build(brievc: &str, source: &Path, out: &Path, split: bool) -> std::process::Output {
    let mut command = Command::new(brievc);
    command
        .current_dir(ROOT)
        .env("BRIEV_HOME", ROOT)
        .arg("build")
        .arg(source);
    if split {
        command.arg("--split");
    }
    command
        .arg("--out")
        .arg(out)
        .arg("--stdlib-path")
        .arg("lib")
        .arg("--config-dir")
        .arg("config");
    command.output().expect("spawn brievc")
}

#[test]
fn camel_case_b_each_iterable_keeps_case_and_rejects_invalid_iterables() {
    if !has("node") || !has("llc") || !has("wasm-ld") {
        eprintln!("SKIP: node, llc or wasm-ld unavailable");
        return;
    }
    let brievc = env!("CARGO_BIN_EXE_brievc");
    let root = common::scratch_root("rbv_camel_iterable_each");
    let out = root.join("valid_split");
    let bundle = root.join("valid_bundle");
    std::fs::create_dir_all(&out).unwrap();
    std::fs::create_dir_all(&bundle).unwrap();

    let fixture = Path::new(ROOT).join("tests/fixtures/rbv_camel_iterable_each.rbv");
    let build = run_build(brievc, &fixture, &out, true);
    assert!(
        build.status.success(),
        "camelCase b-each fixture build failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&build.stdout),
        String::from_utf8_lossy(&build.stderr)
    );

    let shim = std::fs::read_to_string(out.join("rbv_camel_iterable_each.mjs")).unwrap();
    assert!(
        shim.contains("iterable: \"memorySidecarCells\"")
            && shim.contains("__view_items_memorySidecarCells"),
        "compiler must preserve camelCase iterable identity:\n{shim}"
    );
    assert!(
        !shim.contains("memorysidecarcells"),
        "case-folded iterable identity must not leak into the shim:\n{shim}"
    );

    let bundle_build = run_build(brievc, &fixture, &bundle, false);
    assert!(
        bundle_build.status.success(),
        "bundled camelCase b-each fixture build failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&bundle_build.stdout),
        String::from_utf8_lossy(&bundle_build.stderr)
    );

    let browser_harness = Path::new(ROOT).join("tests/rbv_camel_iterable_each_browser.mjs");
    let browser = Command::new("node")
        .arg(&browser_harness)
        .arg(bundle.join("rbv_camel_iterable_each.html"))
        .output()
        .expect("spawn browser harness");
    if browser.status.code() == Some(3) {
        eprintln!(
            "SKIP: browser assertions unavailable:\n{}",
            String::from_utf8_lossy(&browser.stdout)
        );
    } else {
        assert!(
            browser.status.success(),
            "camelCase b-each browser regression failed:\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&browser.stdout),
            String::from_utf8_lossy(&browser.stderr)
        );
    }

    let errors = root.join("errors");
    std::fs::create_dir_all(&errors).unwrap();
    let undefined = errors.join("undefined_iterable.rbv");
    std::fs::write(
        &undefined,
        "let count: Int = 0;\n<view>\n<ul><li b-each:cell=\"missingCells\" b-key=\"cell\">x</li></ul>\n</view>\n",
    )
    .unwrap();
    let undefined_build = run_build(brievc, &undefined, &errors.join("undefined_out"), false);
    assert!(
        !undefined_build.status.success(),
        "undefined b-each iterable must fail compilation"
    );
    let undefined_err = String::from_utf8_lossy(&undefined_build.stderr);
    assert!(
        undefined_err.contains("error[SRBV009]")
            && undefined_err.contains("b-each:cell=\"missingCells\"")
            && undefined_err.contains("undefined iterable 'missingCells'"),
        "undefined iterable diagnostic must identify the directive:\n{undefined_err}"
    );

    let scalar = errors.join("scalar_iterable.rbv");
    std::fs::write(
        &scalar,
        "let count: Int = 0;\n<view>\n<ul><li b-each:cell=\"count\" b-key=\"cell\">x</li></ul>\n</view>\n",
    )
    .unwrap();
    let scalar_build = run_build(brievc, &scalar, &errors.join("scalar_out"), false);
    assert!(
        !scalar_build.status.success(),
        "scalar b-each iterable must fail compilation"
    );
    let scalar_err = String::from_utf8_lossy(&scalar_build.stderr);
    assert!(
        scalar_err.contains("error[SRBV012]")
            && scalar_err.contains("b-each:cell=\"count\"")
            && scalar_err.contains("non-iterable"),
        "scalar iterable diagnostic must identify the directive:\n{scalar_err}"
    );
}
