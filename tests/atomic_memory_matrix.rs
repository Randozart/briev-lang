//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//
//! #276: the complete native atomic width/ordering surface. The GPU targets
//! have their own structural tests in `backend::spirv` and `backend::ptx`.

use std::process::Command;

const MATRIX_SOURCE: &str = r#"
node report [beginprogram][true] {
    let ptr: Ptr<Int> = Malloc#(8) as Ptr<Int>;
    let p: Int = ptr as Int;

    AtomicStoreN#(p, 17, 1, release);
    println!(AtomicLoadN#(p, 1, acquire));
    AtomicStoreN#(p, 1234, 2, relaxed);
    println!(AtomicLoadN#(p, 2, relaxed));
    AtomicStoreN#(p, 123456, 4, release);
    println!(AtomicLoadN#(p, 4, acquire));
    AtomicStoreN#(p, 1234567, 8, seq);
    println!(AtomicLoadN#(p, 8, seq));

    AtomicStore#(p, 10, seq);
    println!(AtomicLoad#(p, seq));
    println!(AtomicCas#(p, 99, 11, seq));
    println!(AtomicCas#(p, 10, 11, bartered, relaxed));
    println!(AtomicLoad#(p, acquire));
    println!(AtomicAdd#(p, 4, release));
    println!(AtomicSub#(p, 3, relaxed));
    println!(AtomicOr#(p, 1, acquire));
    println!(AtomicAnd#(p, 9, acquire));
    println!(AtomicXor#(p, 3, bartered));
    println!(AtomicXchg#(p, 77, release));
    println!(AtomicLoad#(p, seq));

    Free#(ptr as Ptr);
    endprogram 0;
}
"#;

fn compile(source: &std::path::Path, out: &std::path::Path, mode: &str) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_brievc"))
        .arg("build")
        .arg(source)
        .arg("--out")
        .arg(out)
        .env("BRIEV_HIR_EMIT", mode)
        .output()
        .expect("spawn brievc")
}

#[test]
fn native_atomic_width_and_ordering_matrix_runs_and_emits_the_requested_orders() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("atomic-matrix.bv");
    std::fs::write(&source, MATRIX_SOURCE).unwrap();
    let expected = "17\n1234\n123456\n1234567\n10\n10\n10\n11\n11\n15\n12\n13\n9\n10\n77\n";

    for mode in ["0", "1"] {
        let out = dir.path().join(mode);
        let built = compile(&source, &out, mode);
        assert!(
            built.status.success(),
            "HIR={mode} build failed:\n{}",
            String::from_utf8_lossy(&built.stderr)
        );
        let ir = std::fs::read_to_string(out.join("atomic-matrix.ll")).unwrap();
        for needle in [
            "store atomic i8",
            "load atomic i8",
            "store atomic i16",
            "load atomic i16",
            "store atomic i32",
            "load atomic i32",
            "store atomic i64",
            "load atomic i64",
            "atomicrmw add",
            "atomicrmw sub",
            "atomicrmw or",
            "atomicrmw and",
            "atomicrmw xor",
            "atomicrmw xchg",
            "cmpxchg",
        ] {
            assert!(ir.contains(needle), "HIR={mode} missing `{needle}`:\n{ir}");
        }
        for (opcode, order) in [
            ("store atomic i8", "release"),
            ("load atomic i8", "acquire"),
            ("store atomic i16", "monotonic"),
            ("load atomic i16", "monotonic"),
            ("store atomic i32", "release"),
            ("load atomic i32", "acquire"),
            ("store atomic i64", "seq_cst"),
            ("load atomic i64", "seq_cst"),
        ] {
            assert!(
                ir.lines().any(|line| {
                    line.contains(opcode)
                        && line
                            .split_whitespace()
                            .any(|word| word.trim_end_matches(',') == order)
                }),
                "HIR={mode} {opcode} must carry {order}:\n{ir}"
            );
        }
        for (opcode, order) in [
            ("atomicrmw add", "release"),
            ("atomicrmw sub", "monotonic"),
            ("atomicrmw or", "acquire"),
            ("atomicrmw and", "acquire"),
            ("atomicrmw xor", "acq_rel"),
            ("atomicrmw xchg", "release"),
        ] {
            assert!(
                ir.lines().any(|line| {
                    line.contains(opcode)
                        && line
                            .split_whitespace()
                            .any(|word| word.trim_end_matches(',') == order)
                }),
                "HIR={mode} {opcode} must carry {order}:\n{ir}"
            );
        }
        assert!(
            ir.lines()
                .any(|line| line.contains("cmpxchg") && line.ends_with("acq_rel monotonic")),
            "HIR={mode} ordered CAS:\n{ir}"
        );

        let run = Command::new(out.join("atomic-matrix")).output().unwrap();
        assert!(run.status.success(), "HIR={mode} run: {run:?}");
        assert_eq!(String::from_utf8_lossy(&run.stdout), expected, "HIR={mode}");
    }
}

const SPSC_PROBE_SOURCE: &str = r#"
import { SpscRing, sring_new, sring_push, sring_pop, sring_free } from "std/atomic";
import { print_int } from "std/io";
import { is_ok, unwrap } from "std/result";

node report [beginprogram][true] {
    let r: SpscRing = sring_new(1024);
    when r.cap > 0 { PROBE };
    sring_free(r);
    endprogram 0;
};
"#;

#[test]
fn spsc_push_and_pop_keep_independent_acquire_release_ordering() {
    let dir = tempfile::tempdir().unwrap();
    let push_steps = "\
    let ok: Bool = sring_push(r, 1);
    when ok { print_int(1); };";
    let both_steps = "\
    let ok: Bool = sring_push(r, 1);
    when ok { print_int(1); };
    let item = sring_pop(r);
    when is_ok(item) { print_int(unwrap(item)); };";
    let push_source = SPSC_PROBE_SOURCE
        .replace(", sring_pop", "")
        .replace("import { is_ok, unwrap } from \"std/result\";\n", "")
        .replace("PROBE", push_steps);
    let both_source = SPSC_PROBE_SOURCE.replace("PROBE", both_steps);
    let push_path = dir.path().join("spsc-push.bv");
    let both_path = dir.path().join("spsc-both.bv");
    std::fs::write(&push_path, push_source).unwrap();
    std::fs::write(&both_path, both_source).unwrap();

    let count_order = |ir: &str, opcode: &str, order: &str| {
        ir.lines()
            .filter(|line| {
                line.contains(opcode)
                    && line
                        .split_whitespace()
                        .any(|word| word.trim_end_matches(',') == order)
            })
            .count()
    };

    for mode in ["0", "1"] {
        let push_out = dir.path().join(format!("push-{mode}"));
        let both_out = dir.path().join(format!("both-{mode}"));
        let push_build = compile(&push_path, &push_out, mode);
        assert!(
            push_build.status.success(),
            "HIR={mode} SPSC push build failed:\n{}",
            String::from_utf8_lossy(&push_build.stderr)
        );
        let both_build = compile(&both_path, &both_out, mode);
        assert!(
            both_build.status.success(),
            "HIR={mode} SPSC push/pop build failed:\n{}",
            String::from_utf8_lossy(&both_build.stderr)
        );

        let push_ir = std::fs::read_to_string(push_out.join("spsc-push.ll")).unwrap();
        let both_ir = std::fs::read_to_string(both_out.join("spsc-both.ll")).unwrap();
        let push_acquires = count_order(&push_ir, "load atomic", "acquire");
        let push_releases = count_order(&push_ir, "store atomic", "release");
        assert!(
            push_acquires >= 1,
            "HIR={mode} SPSC producer must acquire consumer progress:\n{push_ir}"
        );
        assert!(
            push_releases >= 1,
            "HIR={mode} SPSC producer must release published progress:\n{push_ir}"
        );

        let both_acquires = count_order(&both_ir, "load atomic", "acquire");
        let both_releases = count_order(&both_ir, "store atomic", "release");
        assert!(
            both_acquires > push_acquires,
            "HIR={mode} SPSC consumer must add its own acquire load:\n{both_ir}"
        );
        assert!(
            both_releases > push_releases,
            "HIR={mode} SPSC consumer must add its own release store:\n{both_ir}"
        );

        let run = Command::new(both_out.join("spsc-both")).output().unwrap();
        assert!(run.status.success(), "HIR={mode} SPSC run: {run:?}");
        assert_eq!(
            String::from_utf8_lossy(&run.stdout),
            "11",
            "HIR={mode} SPSC"
        );
    }
}

#[test]
fn atomic_width_and_element_ordering_diagnostics_are_actionable() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("bad-atomic.bv");
    let cases = [
        ("AtomicLoadN#(p, 3, seq);", "atomic byte width 1, 2, 4 or 8"),
        (
            "AtomicStoreN#(p, 1, width, seq);",
            "literal atomic byte width 1, 2, 4 or 8",
        ),
        (
            "AtomicLoadN#(p, 4, bogus);",
            "relaxed, acquire, release, bartered or seq",
        ),
        (
            "AtomicCasAt#(cells, 0, 1, 2, release, acquire);",
            "failure ordering of 'AtomicCasAt#'",
        ),
        (
            "AtomicStore#(p, 1, acquire);",
            "relaxed, release or seq for an atomic store",
        ),
        (
            "AtomicLoadN#(p, 4, release);",
            "relaxed, acquire or seq for an atomic load",
        ),
    ];
    for (call, expected) in cases {
        let source_text = format!(
            "let cells: Int[4];\n\
             node report [beginprogram][true] {{\n\
                 let addr: Ptr<Int> = Malloc#(8) as Ptr<Int>;\n\
                 let p: Int = addr as Int;\n\
                 let width: Int = 4;\n\
                 {call}\n\
                 Free#(addr as Ptr);\n\
                 endprogram 0;\n\
             }};\n"
        );
        std::fs::write(&source, source_text).unwrap();
        let checked = Command::new(env!("CARGO_BIN_EXE_brievc"))
            .arg("check")
            .arg(&source)
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&checked.stderr);
        assert!(!checked.status.success(), "{call} must be rejected");
        assert!(stderr.contains(expected), "{call}: {stderr}");
    }
}
