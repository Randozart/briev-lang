//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//
use std::process::Command;

const SOURCE: &str = r#"
node report [beginprogram][true] {
    let address: Ptr<Int> = Malloc#(8) as Ptr<Int>;
    let p: Int = address as Int;
    AtomicStore#(p, 11, seq);
    println!(AtomicCas#(p, 11, 42, release));
    println!(AtomicCas#(p, 11, 99, bartered));
    println!(AtomicCas#(p, 42, 17, bartered, relaxed));
    println!(AtomicCas#(p, 42, 99, seq, seq));
    println!(AtomicLoad#(p, seq));
    Free#(address as Ptr);
    endprogram 0;
}
"#;

#[test]
fn native_cas_derives_legal_failure_orderings_and_returns_the_old_value() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("cas.bv");
    std::fs::write(&source, SOURCE).unwrap();
    for mode in ["0", "1"] {
        let out = dir.path().join(mode);
        let build = Command::new(env!("CARGO_BIN_EXE_brievc"))
            .env("BRIEV_HIR_EMIT", mode)
            .arg("build")
            .arg(&source)
            .arg("--out")
            .arg(&out)
            .output()
            .unwrap();
        assert!(
            build.status.success(),
            "{}",
            String::from_utf8_lossy(&build.stderr)
        );
        let ir = std::fs::read_to_string(out.join("cas.ll")).unwrap();
        for orders in [
            "release monotonic",
            "acq_rel acquire",
            "acq_rel monotonic",
            "seq_cst seq_cst",
        ] {
            assert!(
                ir.lines()
                    .any(|line| line.contains("cmpxchg") && line.ends_with(orders)),
                "missing cmpxchg {orders} in emitter {mode}"
            );
        }
        let run = Command::new(out.join("cas")).output().unwrap();
        assert!(run.status.success(), "{run:?}");
        assert_eq!(run.stdout, b"11\n42\n42\n17\n17\n");
    }
}

#[test]
fn cas_refuses_illegal_explicit_failure_orders() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("cas.bv");
    for failure in ["release", "bartered", "acquire", "seq"] {
        let program = SOURCE.replace(
            "AtomicCas#(p, 11, 42, release)",
            &format!("AtomicCas#(p, 11, 42, release, {failure})"),
        );
        std::fs::write(&source, program).unwrap();
        let checked = Command::new(env!("CARGO_BIN_EXE_brievc"))
            .arg("check")
            .arg(&source)
            .output()
            .unwrap();
        let diagnostic = String::from_utf8_lossy(&checked.stderr);
        assert!(!checked.status.success(), "{failure}");
        assert!(
            diagnostic.contains("failure ordering of 'AtomicCas#'"),
            "{diagnostic}"
        );
        assert!(diagnostic.contains("expected relaxed"), "{diagnostic}");
    }
}

#[test]
fn seq_remains_reserved_in_ordinary_call_arguments() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("reserved.bv");
    std::fs::write(&source, "let value: Int = Abs#(seq);").unwrap();
    let checked = Command::new(env!("CARGO_BIN_EXE_brievc"))
        .arg("check")
        .arg(&source)
        .output()
        .unwrap();
    let diagnostic = String::from_utf8_lossy(&checked.stderr);
    assert!(!checked.status.success());
    assert!(
        diagnostic.contains("unexpected token 'seq'"),
        "{diagnostic}"
    );
}
