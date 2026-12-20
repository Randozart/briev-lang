//===----------------------------------------------------------------------===//
//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//
//===----------------------------------------------------------------------===//

use std::{fs, path::Path, process::Command};

const GOOD_AND_BAD_SOURCE: &str = r#"import { Result } from "std/result";
struct Point { x: Int; };
struct Pair { child: Point; };
defn project(value: Pair, failed: Bool) -> Result<Point, String> {
    when failed { term Err("bad"); };
    term Ok(value.child);
};
let source: Pair = Pair { child: Point { x: 17 } };
let good: Result<Point,String> = project(source, false);
let bad: Result<Point,String> = project(source, true);
let first: Int = match good { Ok(p) => p.x, Err(_) => 0 };
let second: Int = match bad { Ok(_) => 0, Err(_) => 2 };
endprogram first + second;
"#;

const DIRECT_SOURCE: &str = r#"import { Result } from "std/result";
struct Point { x: Int; };
struct Pair { child: Point; };
defn project(value: Pair, failed: Bool) -> Result<Point, String> {
    when failed { term Err("bad"); };
    term Ok(value.child);
};
let source: Pair = Pair { child: Point { x: 17 } };
let good: Result<Point,String> = project(source, false);
let bad: Result<Point,String> = project(source, true);
let first: Int = match project(source, false) { Ok(p) => p.x, Err(_) => 0 };
let second: Int = match bad { Ok(_) => 0, Err(_) => 2 };
endprogram first + second;
"#;

fn build_and_run(root: &Path, name: &str, source: &str) {
    let source_path = root.join(format!("{name}.bv"));
    let out_path = root.join(name);

    fs::write(&source_path, source).unwrap();
    assert!(
        !out_path.exists(),
        "stale artifact at {}",
        out_path.display()
    );

    let build = Command::new(env!("CARGO_BIN_EXE_brievc"))
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .arg("build")
        .arg(&source_path)
        .arg("--stdlib-path")
        .arg("lib")
        .arg("--out")
        .arg(&out_path)
        .output()
        .unwrap();

    assert!(
        build.status.success(),
        "compile failed ({}): {}",
        build.status,
        String::from_utf8_lossy(&build.stderr)
    );
    let out_path = out_path.join(name);
    assert!(
        out_path.is_file(),
        "missing artifact {}",
        out_path.display()
    );

    let run = Command::new(&out_path).output().unwrap();
    assert_eq!(
        run.status.code(),
        Some(19),
        "native program failed: {}",
        String::from_utf8_lossy(&run.stderr)
    );
}

#[test]
fn initializer_dependency_in_native_outputs() {
    let dir = tempfile::tempdir().unwrap();
    build_and_run(dir.path(), "good_and_bad", GOOD_AND_BAD_SOURCE);
    build_and_run(dir.path(), "direct_call", DIRECT_SOURCE);
}
