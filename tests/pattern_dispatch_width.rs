//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//

use std::path::{Path, PathBuf};
use std::process::Command;

const SOURCE: &str = r#"
let observed: Int = 0;

defn classify(value: Int) -> Int {
    term match value {
        0 | 2 => 1,
        17 ..= 19 => 2,
        23 .. 25 => 3,
        10 .. 13 => 4,
        6 ..= 8 => 5,
        _ => 6,
    };
};

node main [observed == 0][observed == 59] {
    observed = classify(0) + classify(2) + classify(17) + classify(18) + classify(19) + classify(23) + classify(24) + classify(25) + classify(10) + classify(11) + classify(12) + classify(13) + classify(6) + classify(7) + classify(8) + classify(99);
    endprogram observed;
};
"#;

fn build_artifact(dir: &Path, stem: &str, extra_args: &[&str]) -> PathBuf {
    let source_path = dir.canonicalize().unwrap().join(format!("{stem}.bv"));
    std::fs::write(&source_path, SOURCE).unwrap();

    let build = Command::new(env!("CARGO_BIN_EXE_brievc"))
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .arg("build")
        .arg(&source_path)
        .arg("--stdlib-path")
        .arg("lib")
        .args(extra_args)
        .arg("--out")
        .arg(dir)
        .output()
        .unwrap();

    assert!(
        build.status.success(),
        "compile failed ({}): {}",
        build.status,
        String::from_utf8_lossy(&build.stderr)
    );

    let out_path = dir.join(stem);
    let out_path = if extra_args.is_empty() {
        out_path
    } else {
        out_path.with_extension("ll")
    };
    assert!(
        out_path.is_file(),
        "missing artifact {}",
        out_path.display()
    );
    out_path
}

#[test]
fn pattern_dispatch_width_native_and_wasi_llvm() {
    let dir = tempfile::tempdir().unwrap();

    let native = build_artifact(dir.path(), "native_dispatch", &[]);
    let run = Command::new(&native).output().unwrap();
    assert_eq!(
        run.status.code(),
        Some(59),
        "native program failed: {}",
        String::from_utf8_lossy(&run.stderr)
    );

    build_artifact(
        dir.path(),
        "wasi_dispatch",
        &["--triple", "wasm32-unknown-wasi", "--llvm"],
    );
}
