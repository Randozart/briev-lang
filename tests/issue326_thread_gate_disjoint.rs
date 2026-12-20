//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//

//! #326: the thread gate must distinguish disjoint per-worker globals from a
//! genuine shared write. All workers in the A4Q seam read `A4Q` through
//! `get_env_int`, whose read-only `Environ#` intrinsic was misclassified as an
//! observable sink; every pair was therefore refused as unordered output even
//! though only worker 0 performed FFI and the buffers were disjoint.

use std::process::{Command, Output};

fn build(dir: &tempfile::TempDir, name: &str, source: &str) -> Output {
    let input = dir.path().join(format!("{name}.bv"));
    std::fs::write(&input, source).unwrap();
    Command::new(env!("CARGO_BIN_EXE_brievc"))
        .args(["build", "--llvm", "--out"])
        .arg(dir.path())
        .arg(&input)
        .output()
        .unwrap()
}

fn source(shared_body: &str) -> String {
    format!(
        r#"
import {{ get_env_int }} from "std/env.bv";

let a4q_w0: Int[16];
let rbd1: Int[16];
let p0: Int = 0;
let p1: Int = 0;

frgn ffi_prepare(x: Int) -> Int from #System;

async on thread 0 node bin0 [p0 == 0][p0 == 1] {{
    let v: Int = get_env_int("A4Q");
    a4q_w0[0] = ffi_prepare(v);
    p0 = 1;
    term;
}};
async on thread 1 node bin1 [p1 == 0][p1 == 1] {{
    let v: Int = get_env_int("A4Q");
    {shared_body}
    p1 = 1;
    term;
}};
"#
    )
}

#[test]
fn disjoint_per_worker_globals_with_one_ffi_worker_are_accepted() {
    let dir = tempfile::tempdir().unwrap();
    let output = build(&dir, "disjoint", &source("rbd1[0] = v;"));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "build refused disjoint workers:\n{stderr}"
    );
    assert!(!stderr.contains("thread gate:"), "{stderr}");
}

#[test]
fn a_shared_global_write_remains_a_thread_gate_error() {
    let dir = tempfile::tempdir().unwrap();
    let output = build(&dir, "shared", &source("a4q_w0[0] = v + 1;"));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !output.status.success(),
        "shared write was accepted:\n{stderr}"
    );
    assert!(stderr.contains("thread gate:"), "{stderr}");
    assert!(
        stderr.contains("'a4q_w0'") && stderr.contains("both write it"),
        "{stderr}"
    );
}
