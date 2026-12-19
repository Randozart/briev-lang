// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
mod common;

use std::path::Path;
use std::process::Command;

const ROOT: &str = env!("CARGO_MANIFEST_DIR");

fn has(cmd: &str) -> bool {
    Command::new(cmd).arg("--version").output().is_ok()
}

fn build_fixture(brievc: &str, stem: &str, out: &Path, split: bool) {
    let fixture = Path::new(ROOT).join(format!("tests/fixtures/{stem}.rbv"));
    let mut command = Command::new(brievc);
    command
        .current_dir(ROOT)
        .env("BRIEV_HOME", ROOT)
        .args(["build", &fixture.to_string_lossy()]);
    if split {
        command.arg("--split");
    }
    let build = command
        .args(["--out", &out.to_string_lossy()])
        .args(["--stdlib-path", "lib", "--config-dir", "config"])
        .output()
        .expect("spawn brievc");
    assert!(
        build.status.success(),
        "{stem} build failed:\n{}",
        String::from_utf8_lossy(&build.stderr)
    );
}

#[test]
fn rbv_issue_303_305_compiler_runtime_and_browser_regressions() {
    if !has("node") || !has("llc") || !has("wasm-ld") {
        eprintln!("SKIP: node, llc or wasm-ld unavailable");
        return;
    }
    let brievc = env!("CARGO_BIN_EXE_brievc");
    let out = common::scratch_root("rbv_issue_303_305");
    let _ = std::fs::remove_dir_all(&out);
    let split_out = out.join("split");
    let bundle_out = out.join("bundle");
    std::fs::create_dir_all(&split_out).unwrap();
    std::fs::create_dir_all(&bundle_out).unwrap();

    for stem in [
        "rbv_issue303_plain_struct_each",
        "rbv_issue303_string_item_trigger",
        "rbv_issue304_visibility",
        "rbv_issue305_nested_siblings",
    ] {
        build_fixture(brievc, stem, &split_out, true);
        build_fixture(brievc, stem, &bundle_out, false);
    }

    // #303a: the shim must reconstruct typed struct fields for plain `struct`
    // rows instead of falling back to a scalar snapshot reader.
    let plain_shim =
        std::fs::read_to_string(split_out.join("rbv_issue303_plain_struct_each.mjs")).unwrap();
    assert!(
        plain_shim.contains(r#"item["id"] = this._readString"#)
            && plain_shim.contains(r#"item["ordinal"] = Number"#),
        "plain struct b-each must project typed fields in the shim:\n{plain_shim}"
    );
    assert!(
        plain_shim.contains("const __row = snapPtr + 8 + i * 2 * 8;"),
        "plain struct rows must use the two-field row stride:\n{plain_shim}"
    );

    // #303b: item trigger metadata carries the callable signature category and
    // every evaluated argument goes through the ABI marshaller.
    let trigger_shim =
        std::fs::read_to_string(split_out.join("rbv_issue303_string_item_trigger.mjs")).unwrap();
    assert!(
        trigger_shim.contains(r#"paramKinds: ["string"]"#)
            && trigger_shim.contains("_marshalTxnArg((ib.paramKinds || [])[i], v)"),
        "String item trigger must carry and invoke its marshalling kind:\n{trigger_shim}"
    );
    assert!(
        trigger_shim.contains(r#"if (kind === "string") return this._writeString"#),
        "shim must write String arguments into wasm linear memory:\n{trigger_shim}"
    );

    // #304: negated and multi-field conditions must register every field and
    // keep the shared visibility assignment polarity.
    let visibility_shim =
        std::fs::read_to_string(split_out.join("rbv_issue304_visibility.mjs")).unwrap();
    assert!(
        visibility_shim.contains("!(Boolean(__briev_v0))")
            && visibility_shim.contains("Boolean(__briev_v0) && Boolean(__briev_v1)")
            && visibility_shim.contains("applyVisibility"),
        "visibility conditions must evaluate negation and all conjunction fields:\n{visibility_shim}"
    );
    assert!(
        !visibility_shim.contains("view directive errors"),
        "visibility fixture must build without directive errors"
    );

    // #305: both nested sibling wrappers and both bindings must remain in the
    // emitted item template.
    let nested_shim =
        std::fs::read_to_string(split_out.join("rbv_issue305_nested_siblings.mjs")).unwrap();
    assert!(
        nested_shim.contains(r#"class=\"name\""#)
            && nested_shim.contains(r#"class=\"desc\""#)
            && nested_shim.contains(r#"expr: "row.id""#)
            && nested_shim.contains(r#"expr: "row.label""#),
        "nested same-tag siblings and their bindings must survive template capture:\n{nested_shim}"
    );

    let wasm_harness = Path::new(ROOT).join("tests/rbv_issue_303_305_wasm.mjs");
    let wasm_run = Command::new("node")
        .arg(&wasm_harness)
        .arg(&split_out)
        .output()
        .expect("spawn Node wasm runtime harness");
    assert!(
        wasm_run.status.success(),
        "WASM runtime regression failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&wasm_run.stdout),
        String::from_utf8_lossy(&wasm_run.stderr)
    );

    // Browser assertions are authoritative for DOM projection/visibility when
    // Playwright and an executable Chromium are present. The script exits 3 for
    // an unavailable browser so an environment gap is reported, not hidden.
    let browser_harness = Path::new(ROOT).join("tests/rbv_issue_303_305_browser.mjs");
    let browser_run = Command::new("node")
        .arg(&browser_harness)
        .arg(&bundle_out)
        .output()
        .expect("spawn headless browser harness");
    assert!(
        browser_run.status.code() != Some(1),
        "headless browser regression failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&browser_run.stdout),
        String::from_utf8_lossy(&browser_run.stderr)
    );
    if browser_run.status.code() == Some(3) {
        eprintln!(
            "SKIP: browser assertions unavailable ({}):\n{}",
            browser_harness.display(),
            String::from_utf8_lossy(&browser_run.stdout)
        );
    } else {
        assert!(
            browser_run.status.success(),
            "browser harness exited unexpectedly:\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&browser_run.stdout),
            String::from_utf8_lossy(&browser_run.stderr)
        );
    }
}
