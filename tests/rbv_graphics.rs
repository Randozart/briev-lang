// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//! Check and build must agree before the host can publish a page.
use std::{fs, path::Path, process::Command};

const PAINT: &str = include_str!("../examples/gpu/graphics/paint.abv");
const PAGE: &str = include_str!("fixtures/webgl_import.rbv");

fn fixture() -> (tempfile::TempDir, String) {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("paint.abv"), PAINT).unwrap();
    let source = PAGE.replace("../../examples/gpu/graphics/paint.abv", "./paint.abv");
    (dir, source)
}

fn run(dir: &Path, mode: &str, flags: &str) -> Result<(), String> {
    let out = Command::new(env!("CARGO_BIN_EXE_brievc"))
        .arg(mode)
        .arg(dir.join("page.rbv"))
        .args(flags.split_whitespace())
        .output()
        .unwrap();
    out.status
        .success()
        .then_some(())
        .ok_or_else(|| String::from_utf8_lossy(&out.stderr).into_owned())
}

fn reject(dir: &Path, page: &str, flags: &str, reason: &str) {
    fs::write(dir.join("page.rbv"), page).unwrap();
    for mode in ["check", "build"] {
        let diagnostic = run(dir, mode, flags).unwrap_err();
        assert!(diagnostic.contains(reason), "{mode}: {diagnostic}");
        assert!(!dir.join("page.html").exists());
    }
}

#[test]
fn draw_constructor_routes_rates_by_local_name_and_embeds_the_descriptor() {
    let (dir, page) = fixture();
    let root = dir.path();
    let second = PAINT.replace("defn paint(", "defn other(");
    fs::write(root.join("other.abv"), second).unwrap();
    let page = format!("import {{ second: other }} from \"./other.abv\";\n{page}");
    reject(
        root,
        &page,
        "--vertex clip,tint",
        "ambiguous graphics input",
    );
    let rates = "--vertex makePaint.clip,makePaint.tint,second.clip --draw second.tint";
    run(root, "check", rates).unwrap();
    run(root, "build", &format!("{rates} --split")).unwrap();
    let wasm = fs::read(root.join("page.wasm")).unwrap();
    assert!(String::from_utf8_lossy(&wasm).contains("sourceGraph"));
    assert!(!root.join("paint.host.json").exists());
}

#[test]
fn invalid_rates_and_duplicate_entries_are_rejected_before_publication() {
    let (dir, page) = fixture();
    let root = dir.path();
    reject(root, &page, "", "missing binding");
    reject(
        root,
        &page,
        "--vertex clip,tint --draw clip",
        "duplicate binding",
    );
    reject(root, &page, "--draw missing.clip", "unknown imported draw");
    reject(root, &page, "--draw", "requires an input list");
    let duplicate = format!("import {{ another: paint }} from \"././paint.abv\";\n{page}");
    reject(root, &duplicate, "", "duplicate graphics entry");
    let collision = page.replace("makePaint", "paint");
    reject(root, &collision, "--vertex clip,tint", "already bound");
    let missing = page.replace("makePaint: paint", "makePaint: absent");
    reject(
        root,
        &missing,
        "--vertex clip,tint",
        "unknown graphics entry",
    );
}

#[test]
fn cyclic_helpers_fail_at_the_import_boundary() {
    let (dir, page) = fixture();
    let root = dir.path();
    fs::write(
        root.join("paint.abv"),
        format!("import {{ f }} from \"./a.bv\";\n{PAINT}"),
    )
    .unwrap();
    fs::write(root.join("a.bv"), "import { f } from \"./b.bv\";").unwrap();
    fs::write(root.join("b.bv"), "import { f } from \"./a.bv\";").unwrap();
    reject(root, &page, "--vertex clip,tint", "cyclic graphics import");
}
