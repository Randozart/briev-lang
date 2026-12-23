//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//
//! Fixed-size arrays are values in the IR, but indexing requires storage.
//!
//! 2026-12-23: a by-value defn result such as `mk()[0]` was emitted as a GEP
//! over an aggregate value (invalid IR), and a local bound to an array result
//! lost writes because each indexed access materialized a separate temporary.
//! The backend must derive real storage for both direct results and local
//! array bindings while preserving Briev's by-value copy semantics.
#![cfg(all(target_os = "linux", target_arch = "x86_64"))]
use std::{fs, path::Path, process::Command};

const SOURCE: &str = r#"
defn make() -> Int[4] {
    let a: Int[4];
    a[0] = 7;
    a[1] = 8;
    a[2] = 9;
    a[3] = 10;
    term a;
};
defn make2() -> Int[2][3] {
    let m: Int[2][3];
    m[0][0] = 1; m[0][1] = 2; m[0][2] = 3;
    m[1][0] = 4; m[1][1] = 5; m[1][2] = 6;
    term m;
};
coll struct Box { data: Int[4]; };
defn boxed() -> Box { term Box { data: make() }; };
defn get_data(b: Box) -> Int[4] { term b.data; };
defn via_param(a: Int[4]) -> Int { term a[1]; };
defn main() [true][term >= 0] -> Int {
    println!(make()[0]);
    let a: Int[4] = make();
    a[1] = 11;
    let b: Int[4] = a;
    b[2] = 13;
    println!(a[1] * 100 + b[2]);
    println!(make2()[1][2]);
    println!(via_param(make()));
    let box: Box = boxed();
    println!(via_param(box.data));
    let returned: Int[4] = get_data(box);
    returned[0] = 55;
    println!(returned[0]);
    let c: Int[4] = box.data;
    c[0] = 99;
    println!(box.data[0] * 100 + c[0]);
    let copybox: Box = boxed();
    copybox.data = box.data;
    copybox.data[0] = 33;
    println!(box.data[0] * 100 + copybox.data[0]);
    let literal_copy: Box = Box { data: box.data };
    literal_copy.data[0] = 44;
    println!(box.data[0] * 100 + literal_copy.data[0]);
    let sum: Int = 0;
    foreach i in 0..4 { sum = sum + make()[1]; };
    println!(sum);
    term 0;
};
node start [beginprogram][true] { main(); endprogram 0; };
"#;

fn checked(command: &mut Command) -> std::process::Output {
    let output = command
        .output()
        .expect("start fixed-array aggregate regression");
    assert!(
        output.status.success(),
        "{command:?}: {}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    output
}

fn verify_mode(hir: bool) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("fixed_array_aggregate.bv");
    fs::write(&input, SOURCE).unwrap();

    let mut compiler = Command::new(env!("CARGO_BIN_EXE_brievc"));
    compiler
        .current_dir(root)
        .env("BRIEV_HOME", root)
        .env("BRIEV_HIR_EMIT", if hir { "1" } else { "0" })
        .arg("build")
        .arg(&input)
        .arg("--llvm")
        .args(["--stdlib-path", "lib", "--config-dir", "config", "--out"])
        .arg(directory.path());
    checked(&mut compiler);

    let ll = directory.path().join("fixed_array_aggregate.ll");
    for level in ["-O0", "-O3"] {
        let binary = directory.path().join(format!("probe{level}"));
        checked(
            Command::new("clang")
                .arg(level)
                .arg(&ll)
                .arg(root.join("lib/runtime/briev_rt.c"))
                .args(["-lm", "-ldl", "-o"])
                .arg(&binary),
        );
        let output = checked(Command::new("timeout").arg("20").arg(&binary));
        assert_eq!(
            output.stdout, b"7\n1113\n6\n8\n8\n55\n799\n733\n744\n32\n",
            "HIR={hir} {level}"
        );
    }
}

#[test]
fn local_fixed_array_results_support_indexing() {
    for hir in [false, true] {
        verify_mode(hir);
    }
}
