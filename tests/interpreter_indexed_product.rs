// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//! Reference-interpreter regression for indexed product field access.
//!
//! `rows[i].key` used to clone the complete `rows` vector for every index and
//! field projection before reading the selected leaf. Scans over stored rows
//! therefore became superlinear in both vector length and iteration count.
//! The test exercises the live-binding projection path through a real `test`
//! block without asserting a fragile wall-clock threshold.

use std::process::Command;

#[test]
fn indexed_product_fields_scan_lists_correctly() {
    let src = r#"
struct Row {
    key: Int;
    value: Int;
};

let baseValue: Int = 10;

defn readBaseValue() -> Int {
    term baseValue;
};

defn viaBaseValueReader() -> Int {
    term readBaseValue();
};

defn parseDecimal(s: String) -> Int {
    term s as Int;
};

obj Holder {
    value: Int;
    defn total() -> Int {
        term baseValue + value;
    };
};

defn replaceRows(rows: List<Row>, key: Int, value: Int) -> List<Row> {
    let next: List<Row> = [];
    let replaced: Bool = false;
    foreach i in 0..rows::Length {
        when rows[i].key == key {
            next <- Row { key: key, value: value };
            replaced = true;
        };
        when rows[i].key != key {
            next <- rows[i];
        };
    };
    when !replaced {
        next <- Row { key: key, value: value };
    };
    term next;
};

defn rowTotal(rows: List<Row>) -> Int {
    let total: Int = 0;
    foreach i in 0..rows::Length {
        total += rows[i].value;
    };
    term total;
};

test indexed_products_scan {
    let rows: List<Row> = [];
    foreach i in 0..200 {
        rows <- Row { key: i, value: i };
    };
    foreach round in 0..20 {
        rows = replaceRows(rows, round, round + 1000);
    };
    expect rowTotal(rows) == 39900;
};

test transitive_dynamic_scope_dependencies {
    expect viaBaseValueReader() == 10;
};

test method_dispatch_dynamic_scope_dependencies {
    let holder: Holder = Holder { value: 5 };
    expect holder.total() == 15;
};

test implicit_cast_dynamic_scope_dependencies {
    expect parseDecimal("7") == 7;
};
"#;
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("indexed_product.bv");
    std::fs::write(&source, src).unwrap();
    let out = dir.path().join("out");
    let output = Command::new(env!("CARGO_BIN_EXE_brievc"))
        .args(["test"])
        .arg(&source)
        .arg("--out")
        .arg(&out)
        .arg("--tests-only")
        .env("BRIEV_HOME", env!("CARGO_MANIFEST_DIR"))
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("spawn brievc test");
    let mut log = String::from_utf8_lossy(&output.stdout).into_owned();
    log.push_str(&String::from_utf8_lossy(&output.stderr));
    assert!(output.status.success(), "fixture failed:\n{log}");
    assert!(log.contains("TEST indexed_products_scan#1 PASS"), "{log}");
    assert!(
        log.contains("TEST transitive_dynamic_scope_dependencies#1 PASS"),
        "{log}"
    );
    assert!(
        log.contains("TEST method_dispatch_dynamic_scope_dependencies#1 PASS"),
        "{log}"
    );
    assert!(
        log.contains("TEST implicit_cast_dynamic_scope_dependencies#1 PASS"),
        "{log}"
    );
    assert!(log.contains("4/4 tests passed"), "{log}");
}
