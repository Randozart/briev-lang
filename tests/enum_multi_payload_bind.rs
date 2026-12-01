// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//! Issue #175 regression: binding two or more pointer-typed payload fields of a
//! multi-field enum variant in `match` must lower to valid IR and run.
//!
//! Before the fix, binding `A(x, y)` on `enum E { A(String, String) }` loaded the
//! payload tuple element as a raw `i64` and bound it under the declared `String`
//! type, so the concatenation emitted `ptrtoint ptr <i64>`. LLVM rejected the
//! module and the build failed — the defect was a build failure, not a wrong
//! result, so `build.status.success()` is the core assertion here.

use std::path::Path;
use std::process::Command;

#[test]
fn multi_pointer_payload_fields_bind_and_run() {
    let root = env!("CARGO_MANIFEST_DIR");
    let fixture = Path::new(root).join("tests/fixtures/enum_multi_payload_bind.bv");
    let directory = tempfile::tempdir().expect("create fixture output directory");
    let out = directory.path();

    let build = Command::new(env!("CARGO_BIN_EXE_brievc"))
        .args([
            "build",
            fixture.to_str().unwrap(),
            "--out",
            out.to_str().unwrap(),
        ])
        .output()
        .expect("run brievc");
    assert!(
        build.status.success(),
        "build failed (invalid IR / codegen defect):\n{}",
        String::from_utf8_lossy(&build.stderr)
    );

    let binary = out.join("enum_multi_payload_bind");
    let run = Command::new(&binary).output().expect("run fixture");
    let stdout = String::from_utf8_lossy(&run.stdout);
    assert!(run.status.success(), "fixture trapped:\n{stdout}");
    for expected in [
        "pair=alpha",
        "triple=abc",
        "flagged=yes",
        "spaced=xy",
        "wrapped=twoone",
    ] {
        assert!(
            stdout.contains(expected),
            "missing {expected:?} in fixture output:\n{stdout}"
        );
    }
}
