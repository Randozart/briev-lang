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
const STATIC: i64 = 5;
const HEAP_GROWABLE: i64 = 3;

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
    let arm: i64 = stdout
        .trim()
        .parse()
        .expect("the program prints one arm number");
    assert!(
        ARM_NUMBERS.contains(&arm),
        "a declared coll must report a valid StorageClass arm (one of {ARM_NUMBERS:?}), got {arm} in {stdout:?}"
    );
}

/// Invariant 14 (corrected 2026-12-11 by measurement): a STRING LITERAL
/// EXPRESSION reports `Static`. At that point the compiler holds the read-only
/// constant (`bitcast <{ i64, [N x i8] }>* @str to ptr`) and has made no
/// allocation for it — there is nothing to free.
///
/// This is per-VALUE-at-a-point, which is what `::StorageClass` promises. The
/// BOUND form below is a different value and legitimately differs.
#[test]
fn literal_expression_is_static() {
    let (stdout, ll) = build_and_run(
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
        "a bare literal expression has compile-time storage; expected Static ({STATIC}), got {stdout:?}"
    );
    assert!(
        ll.contains(&format!("add i64 0, {STATIC}")),
        "the arm must be a compile-time constant"
    );
}

/// The BOUND form materialises: `let s: String = "hello"` coerces the constant
/// into an owned heap copy (`call ptr @malloc`, strategy `Malloc`), so `s`
/// reports `HeapGrowable` and the program must free it.
///
/// Together with `literal_expression_is_static` this pins the semantic the
/// accessor actually has: the answer is about the value at this point, not about
/// the syntactic origin of the value. An earlier revision forced the literal to
/// report `Static` in both forms, which made the bound form lie about the
/// allocation it owns.
#[test]
fn literal_binding_is_heap_materialised() {
    let (stdout, _) = build_and_run(
        "bound",
        r#"
node main [beginprogram][true] {
    let s: String = "hello";
    Print#(s::StorageClass);
    endprogram 0;
}
"#,
    );
    assert_eq!(
        stdout,
        format!("{HEAP_GROWABLE}"),
        "binding a literal coerces it into an owned copy; expected HeapGrowable ({HEAP_GROWABLE}), got {stdout:?}"
    );
}
