//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//

//! Issue #324: an exported defn that calls a *pure* callable txn with a
//! String parameter must keep the stateless C ABI. Treating every txn as
//! stateful forced a hidden `BrievState*` into the export; a one-argument
//! ctypes caller then left the String pointer in the state slot, and the txn
//! read the caller's residue as a String header (intermittent SIGSEGV).
//!
//! The control export calls a txn that genuinely reaches `counter`, so this
//! regression also pins that body-derived statefulness still adds `%state`
//! where it is needed.

mod common;

use std::process::Command;

const PROJECT_ROOT: &str = env!("CARGO_MANIFEST_DIR");

fn has(cmd: &str) -> bool {
    Command::new(cmd).arg("--version").output().is_ok()
}

#[test]
fn pure_txn_export_keeps_stateless_c_abi_and_repeated_calls_survive() {
    for tool in ["cc", "ar", "llc", "clang"] {
        if !has(tool) {
            eprintln!("SKIP: {} not available", tool);
            return;
        }
    }
    let brievc = env!("CARGO_BIN_EXE_brievc");
    let out_dir = common::scratch_root("issue324_txn_string_export");
    let _ = std::fs::remove_dir_all(&out_dir);
    std::fs::create_dir_all(&out_dir).unwrap();

    let source = r#"
import "glue/c.bv";

txn tick(s: String, i: Int) [i < 2][i == 2] -> Int {
    let ignored: Int = s::Length;
    i += 1;
    term 2;
};

let counter: Int = 0;
txn bump(s: String) [counter < 1][counter == 1] -> Int {
    let ignored: Int = s::Length;
    counter += 1;
    term 2;
};

export defn call_min(s: CStr) -> Int {
    let v: String = s as String;
    term tick(v, 0);
};

export defn call_state(s: CStr) -> Int {
    let v: String = s as String;
    term bump(v);
};
"#;
    let bv = out_dir.join("min.bv");
    std::fs::write(&bv, source).unwrap();

    let build = Command::new(brievc)
        .args([
            "build",
            bv.to_str().unwrap(),
            "--library",
            "--stdlib-path",
            &format!("{PROJECT_ROOT}/lib"),
            "--out",
            out_dir.to_str().unwrap(),
        ])
        .output()
        .expect("failed brievc build --library");
    assert!(
        build.status.success(),
        "build failed:\n{}",
        String::from_utf8_lossy(&build.stderr)
    );

    let bindings = Command::new(brievc)
        .args([
            "bindings",
            bv.to_str().unwrap(),
            "c",
            "--out",
            out_dir.to_str().unwrap(),
        ])
        .output()
        .expect("failed brievc bindings");
    assert!(
        bindings.status.success(),
        "bindings failed:\n{}",
        String::from_utf8_lossy(&bindings.stderr)
    );

    let header_dir = out_dir.join("min-bindings");
    let header = std::fs::read_to_string(header_dir.join("briev_types.h")).unwrap();
    assert!(
        header.contains("int64_t call_min(int64_t s);"),
        "pure txn caller must expose the clean one-argument C ABI:\n{header}"
    );
    assert!(
        header.contains("int64_t call_state(BrievState* state, int64_t s);"),
        "state-reaching txn caller must keep the state parameter:\n{header}"
    );

    let driver_c = out_dir.join("driver.c");
    std::fs::write(
        &driver_c,
        r#"
#include "briev_types.h"
#include <stdint.h>
#include <stdio.h>

static int64_t host_ptr(const char* p) {
    return (int64_t)(uintptr_t)p;
}

int main(void) {
    for (int i = 0; i < 500; i++) {
        int64_t got = call_min(host_ptr("aa"));
        if (got != 2) {
            fprintf(stderr, "call_min iteration %d returned %lld\n", i, (long long)got);
            return 1;
        }
    }
    BrievState* state = __briev_init_state();
    if (!state) return 2;
    int64_t got = call_state(state, host_ptr("aa"));
    __glue_release(state);
    if (got != 2) {
        fprintf(stderr, "call_state returned %lld\n", (long long)got);
        return 3;
    }
    puts("ok");
    return 0;
}
"#,
    )
    .unwrap();

    let driver = out_dir.join("driver");
    let cc = Command::new("cc")
        .arg("-O2")
        .arg("-o")
        .arg(&driver)
        .arg(&driver_c)
        .arg(format!("-I{}", header_dir.display()))
        .arg(out_dir.join("libmin.a"))
        .output()
        .expect("failed cc");
    assert!(
        cc.status.success(),
        "cc failed:\n{}",
        String::from_utf8_lossy(&cc.stderr)
    );

    let run = Command::new(&driver)
        .output()
        .expect("failed to run driver");
    assert!(
        run.status.success(),
        "driver failed (exit {:?}):\nstdout:\n{}\nstderr:\n{}",
        run.status.code(),
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run.stderr)
    );
    assert!(String::from_utf8_lossy(&run.stdout).contains("ok"));

    let _ = std::fs::remove_dir_all(&out_dir);
}
