// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//! End-to-end CSS asset import output for RBV pages.

use std::process::Command;

fn toolchain_available() -> bool {
    ["llc", "wasm-ld"]
        .iter()
        .all(|tool| Command::new(tool).arg("--version").output().is_ok())
}

fn build(page: &std::path::Path, out: &std::path::Path, split: bool) {
    std::fs::create_dir_all(out).unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_brievc"));
    command.arg("build").arg(page).arg("--out").arg(out);
    if split {
        command.arg("--split");
    }
    let output = command.output().unwrap();
    assert!(
        output.status.success(),
        "build failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn css_imports_emit_once_before_inline_styles_in_bundle_and_split_outputs() {
    if !toolchain_available() {
        eprintln!("SKIP: llc or wasm-ld unavailable");
        return;
    }

    let dir = tempfile::tempdir().unwrap();
    let page = dir.path().join("page.rbv");
    std::fs::write(
        &page,
        "import \"theme.css\";\nimport \"override.css\";\nimport \"./theme.css\";\nlet ready: Bool = true;\n<view><main b-class=\"ready\">ok</main></view>\n<style>.inline { color: coral; }</style>\n",
    )
    .unwrap();
    std::fs::write(dir.path().join("theme.css"), ".theme { color: teal; }").unwrap();
    std::fs::write(
        dir.path().join("override.css"),
        ".override { color: gold; }",
    )
    .unwrap();
    let expected_css =
        ".theme { color: teal; }\n.override { color: gold; }\n.inline { color: coral; }";

    let bundle_out = dir.path().join("bundle");
    build(&page, &bundle_out, false);
    let bundled = std::fs::read_to_string(bundle_out.join("page.html")).unwrap();
    let theme = bundled
        .find(".theme { color: teal; }")
        .expect("imported theme CSS");
    let override_rule = bundled
        .find(".override { color: gold; }")
        .expect("second imported CSS");
    let inline = bundled
        .find(".inline { color: coral; }")
        .expect("inline CSS");
    assert!(
        theme < override_rule && override_rule < inline,
        "first-import order then inline CSS must be preserved:\n{bundled}"
    );
    assert_eq!(bundled.matches(".theme { color: teal; }").count(), 1);
    assert_eq!(bundled.matches(".override { color: gold; }").count(), 1);
    assert_eq!(bundled.matches(".inline { color: coral; }").count(), 1);
    assert!(!bundled.contains("<link rel=\"stylesheet\""));

    let split_out = dir.path().join("split");
    build(&page, &split_out, true);
    let split_html = std::fs::read_to_string(split_out.join("page.html")).unwrap();
    let split_css = std::fs::read_to_string(split_out.join("page.css")).unwrap();
    assert!(split_html.contains("<link rel=\"stylesheet\" href=\"page.css\">"));
    assert_eq!(
        split_html
            .matches("<link rel=\"stylesheet\" href=\"page.css\">")
            .count(),
        1
    );
    assert!(!split_html.contains("<style>"));
    assert_eq!(split_css, expected_css);
}
