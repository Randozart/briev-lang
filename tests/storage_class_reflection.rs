// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//! `x::StorageClass` — SPEC §17.2 reflection, implemented 2026-12-10.
//!
//! Plan: `.opencode/plans/2026-12-10-type-facts-storage-class.md` §3 Stage 2.
//!
//! Briev has **no canonical layout**, and a declared `coll` need not exist: the
//! compiler may fold or inline it away. So `::StorageClass` answers what the
//! compiler made of a value *at this point*, as a compile-time constant, and
//! `NotMaterialized` is a real answer — watching it must never change what the
//! compiler chose (plan R3).
//!
//! These are end-to-end tests: the program is built and RUN, so the number that
//! reaches stdout is the number the compiler emitted.

use std::path::PathBuf;
use std::process::Command;

/// Numbers from `config/storage-class.toml` (append-only).
const NOT_MATERIALIZED: i64 = 1;
const INLINE: i64 = 2;
const HEAP_GROWABLE: i64 = 3;
const STATIC: i64 = 5;

const ARM_NUMBERS: [i64; 5] = [1, 2, 3, 4, 5];

/// Write the program, build it into a fresh dir, run it, return stdout.
fn build_and_run(tag: &str, src: &str) -> (String, String) {
    let mut path: PathBuf = std::env::temp_dir();
    path.push(format!("storage_class_{}_{}.bv", tag, std::process::id()));
    std::fs::write(&path, src).expect("write fixture");
    let stem = path.file_stem().unwrap().to_string_lossy().to_string();

    let mut out_dir: PathBuf = std::env::temp_dir();
    out_dir.push(format!("storage_class_out_{}_{}", tag, std::process::id()));
    let _ = std::fs::remove_dir_all(&out_dir);
    std::fs::create_dir_all(&out_dir).expect("out dir");

    let build = Command::new(env!("CARGO_BIN_EXE_brievc"))
        .args([
            "build",
            &path.to_string_lossy(),
            "--out",
            &out_dir.to_string_lossy(),
        ])
        .output()
        .expect("spawn brievc");
    assert!(
        build.status.success(),
        "build failed: {}{}",
        String::from_utf8_lossy(&build.stdout),
        String::from_utf8_lossy(&build.stderr)
    );
    let ll = std::fs::read_to_string(out_dir.join(format!("{stem}.ll"))).unwrap_or_default();
    let run = Command::new(out_dir.join(&stem))
        .output()
        .expect("run program");
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_dir_all(&out_dir);
    (
        format!(
            "{}{}",
            String::from_utf8_lossy(&run.stdout),
            String::from_utf8_lossy(&run.stderr)
        ),
        ll,
    )
}

/// Invariant: a value the compiler materialised on the heap reports
/// `HeapGrowable`, and the accessor is a compile-time constant — the IR holds an
/// `add i64 0, 3`, never a load or a helper call.
#[test]
fn heap_allocated_value_reports_heap_growable() {
    let (stdout, ll) = build_and_run(
        "heap",
        r#"
node main [beginprogram][true] {
    let buf: Int = Alloc#(16) as Int;
    Store#(buf, 7, 8);
    Print#(buf::StorageClass);
    Print#(Load#(buf, 8));
    Free#(buf as Ptr<Bit<8>>);
    endprogram 0;
}
"#,
    );
    assert_eq!(
        stdout,
        format!("{HEAP_GROWABLE}7"),
        "a heap allocation must report HeapGrowable ({HEAP_GROWABLE}); got {stdout:?}"
    );
    assert!(
        ll.contains(&format!("add i64 0, {HEAP_GROWABLE}")),
        "the accessor must be a compile-time constant (`add i64 0, {HEAP_GROWABLE}`)"
    );
}

/// Invariant 15 (Stage 2b): a scalar's storage IS the value, so it reports
/// `InlineFixed` — not `NotMaterialized`, which claims there is no storage.
#[test]
fn scalar_reports_inline() {
    let (stdout, _) = build_and_run(
        "scalar",
        r#"
node main [beginprogram][true] {
    let x: Int = 41;
    Print#(x::StorageClass);
    endprogram 0;
}
"#,
    );
    assert_eq!(
        stdout,
        format!("{INLINE}"),
        "a scalar's storage is inline; expected InlineFixed ({INLINE}), got {stdout:?}"
    );
}

/// The owner's point, pinned: a DECLARED coll may end up with no collection
/// behind it. The test therefore asserts the answer is a valid arm rather than
/// one specific shape — encoding today's materialisation choice here would make
/// the gate fire on a legitimate optimisation.
#[test]
fn declared_coll_reports_a_valid_arm() {
    let (stdout, _) = build_and_run(
        "coll",
        r#"
node main [beginprogram][true] {
    let xs: List<Int> = [1, 2, 3];
    // Print ONLY the arm: `Print#` concatenates without a separator, so a second
    // value would make the digits ambiguous.
    Print#(xs::StorageClass);
    endprogram 0;
}
"#,
    );
    let arm: i64 = stdout.trim().parse().expect("the program prints one arm number");
    assert!(
        ARM_NUMBERS.contains(&arm),
        "a declared coll must report a valid StorageClass arm (one of {ARM_NUMBERS:?}), got {arm} in {stdout:?}"
    );
}

/// Invariant 14 (Stage 2b): a string literal points at compile-time storage, so it
/// reports `Static` — real storage that the program must NOT free. Before Stage 2b
/// this said `NotMaterialized`, which claimed there was no storage at all.
#[test]
fn storage_class_static_for_literals() {
    let (stdout, _) = build_and_run(
        "literal",
        r#"
node main [beginprogram][true] {
    Print#("hello"::StorageClass);
    endprogram 0;
}
"#,
    );
    assert_eq!(
        stdout,
        format!("{STATIC}"),
        "a literal's storage exists at compile time; expected Static ({STATIC}), got {stdout:?}"
    );
}
