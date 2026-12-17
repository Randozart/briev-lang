//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//
//! Issue #301: the standalone `parallel` iteration keyword must reach LLVM as
//! a real licence, not be a silently ignored annotation.
//!
//! These tests inspect the emitted `.ll` (the contract the backend owns) and
//! exercise the compiled binary through both HIR and AST emission modes.

mod common;

use std::path::PathBuf;
use std::process::Command;

fn project_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn build(tag: &str, src: &str, hir: &str) -> (PathBuf, String) {
    let out = common::scratch_root("parallel_iteration").join(tag);
    std::fs::create_dir_all(&out).expect("create scratch dir");
    let source = out.join(format!("{tag}.bv"));
    std::fs::write(&source, src).expect("write source");
    let result = Command::new(env!("CARGO_BIN_EXE_brievc"))
        .env("BRIEV_HIR_EMIT", hir)
        .args([
            "build",
            &source.to_string_lossy(),
            "--out",
            &out.to_string_lossy(),
            "--stdlib-path",
            &project_root().join("lib").to_string_lossy(),
        ])
        .output()
        .expect("spawn brievc");
    assert!(
        result.status.success(),
        "{tag}: build failed:\n{}\n{}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );
    let ll = std::fs::read_to_string(out.join(format!("{tag}.ll"))).expect("read emitted .ll");
    (out, ll)
}

fn run(out: &PathBuf, tag: &str, hir: &str) -> String {
    let result = Command::new(out.join(tag))
        .env("BRIEV_HIR_EMIT", hir)
        .output()
        .expect("run compiled fixture");
    assert!(
        result.status.success(),
        "{tag}: binary failed:\n{}",
        String::from_utf8_lossy(&result.stderr)
    );
    String::from_utf8_lossy(&result.stdout).into_owned()
}

fn parallel_map_src() -> &'static str {
    r#"
let a: Int[8];
let b: Int[8];
node work [beginprogram][true] {
    parallel r in 0..8 { b[r] = a[r] + 1; };
    endprogram 0;
};
"#
}

fn foreach_map_src() -> &'static str {
    r#"
let a: Int[8];
let b: Int[8];
node work [beginprogram][true] {
    foreach r in 0..8 { b[r] = a[r] + 1; };
    endprogram 0;
};
"#
}

fn parallel_fold_src() -> &'static str {
    r#"
let total: Float = 0.0;
node work [beginprogram][true] {
    parallel r in 0..4 { total = total + 1.0; };
    Print#((total as Int) as String);
    endprogram 0;
};
"#
}

fn foreach_fold_src() -> &'static str {
    r#"
let total: Float = 0.0;
node work [beginprogram][true] {
    foreach r in 0..4 { total = total + 1.0; };
    Print#((total as Int) as String);
    endprogram 0;
};
"#
}

#[test]
fn parallel_float_fold_gets_reassociation_licence() {
    let (_out, ir) = build("parallel_fold", parallel_fold_src(), "1");
    assert!(
        ir.contains("fadd reassoc contract float"),
        "parallel float fold must carry the reassociation licence:\n{ir}"
    );
    assert!(
        ir.contains("llvm.loop.vectorize.enable\", i1 true"),
        "parallel fold must carry the vectorize licence:\n{ir}"
    );
    assert!(
        !ir.contains("llvm.loop.parallel_accesses"),
        "a carried scalar accumulator must not be marked memory-parallel:\n{ir}"
    );
}

#[test]
fn plain_foreach_fold_stays_precise() {
    let (_out, ir) = build("foreach_fold", foreach_fold_src(), "1");
    assert!(
        !ir.contains("reassoc contract"),
        "default foreach must stay precise:\n{ir}"
    );
    assert!(
        ir.contains("fadd float"),
        "the control fixture must still contain its float add:\n{ir}"
    );
    assert!(
        !ir.contains("llvm.loop.vectorize.enable"),
        "default foreach must not gain parallel loop metadata:\n{ir}"
    );
}

#[test]
fn parallel_independent_map_gets_access_group_and_parallel_metadata() {
    let (_out, ir) = build("parallel_map", parallel_map_src(), "1");
    assert!(
        ir.contains("llvm.loop.parallel_accesses"),
        "proven independent map must carry llvm.loop.parallel_accesses:\n{ir}"
    );
    assert!(
        ir.contains("!llvm.access.group !"),
        "the loop's state/global memory must be in the access group:\n{ir}"
    );
    assert!(
        ir.contains("llvm.loop.vectorize.enable\", i1 true"),
        "the parallel map must enable vectorization:\n{ir}"
    );
}

#[test]
fn parallel_map_with_pure_callee_gets_parallel_metadata() {
    let src = r#"
let a: Int[8];
let b: Int[8];
defn step(x: Int) -> Int { term x + 1; };
node work [beginprogram][true] {
    parallel r in 0..8 { b[r] = step(a[r]); };
    endprogram 0;
};
"#;
    let (_out, ir) = build("parallel_map_call", src, "1");
    assert!(
        ir.contains("llvm.loop.parallel_accesses"),
        "pure-callee map must carry the parallel-access licence:\n{ir}"
    );
    assert!(
        ir.lines()
            .any(|line| line.contains("call i64 @step(") && line.contains("!llvm.access.group")),
        "the pure call must be in the loop's access group:\n{ir}"
    );
}

#[test]
fn plain_foreach_map_stays_unmarked() {
    let (_out, ir) = build("foreach_map", foreach_map_src(), "1");
    assert!(
        !ir.contains("llvm.loop.parallel_accesses"),
        "default foreach must not claim memory parallelism:\n{ir}"
    );
    assert!(
        !ir.contains("!llvm.access.group"),
        "default foreach must not gain access-group metadata:\n{ir}"
    );
    assert!(
        !ir.contains("llvm.loop.vectorize.enable"),
        "default foreach must remain metadata-free:\n{ir}"
    );
}

#[test]
fn seq_foreach_disables_vectorization() {
    let src = r#"
let a: Int[8];
let b: Int[8];
node work [beginprogram][true] {
    seq foreach r in 0..8 { b[r] = a[r] + 1; };
    endprogram 0;
};
"#;
    let (_out, ir) = build("seq_map", src, "1");
    assert!(
        ir.contains("llvm.loop.vectorize.enable\", i1 false"),
        "seq foreach must explicitly disable vectorization:\n{ir}"
    );
    assert!(
        !ir.contains("llvm.loop.parallel_accesses"),
        "seq foreach must not carry a parallel-access licence:\n{ir}"
    );
}

#[test]
fn parallel_map_matches_foreach_output_both_emission_modes() {
    let result_src = r#"
let b: Int[8];
node work [beginprogram][true] {
    parallel r in 0..8 { b[r] = r * 3; };
    let sum: Int = b[0] + b[1] + b[2] + b[3];
    Print#(sum);
    endprogram 0;
};
"#;
    for hir in ["1", "0"] {
        let tag = format!("parallel_run_{hir}");
        let (out, _ir) = build(&tag, result_src, hir);
        assert_eq!(run(&out, &tag, hir), "18", "HIR mode {hir}");
    }
}
