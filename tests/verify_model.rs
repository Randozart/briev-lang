// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
// 2026-12-26 (blood-adoption P5): std/verify.bv — bounded model checking for
// finite Int-encoded state machines. The fixture's test blocks assert the
// verdict lattice (Proved / Bounded / Violated(witness) / Unknown) over two
// models; this harness pins them end-to-end and proves a mutated invariant
// is actually caught (a test that passes on a broken model is no gate).
//
// Runner hook: the library is driven from ordinary test blocks
// (`brievc test FILE --tests-only --domain NAME`); no new CLI mode — the P5
// plan's `--verify` hook is the existing `--domain` filter over test blocks.

use std::path::PathBuf;
use std::process::Command;

fn fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("verify_model.bv")
}

fn run(source: &std::path::Path) -> (bool, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_brievc"))
        .arg("test")
        .arg(source)
        .arg("--tests-only")
        .output()
        .expect("spawn brievc test");
    let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&out.stderr));
    (out.status.success(), text)
}

/// 2026-12-26 (blood-adoption P5): every verdict case passes on the real
/// models — Proved with the exact states/edges/depth, Bounded when the cap
/// stops the walk (never Proved), Violated with the shortest BFS witness,
/// Unknown for an unusable model, and a broken init state yields the empty
/// witness.
#[test]
fn verify_model_lattice_passes() {
    let (ok, text) = run(&fixture());
    assert!(ok, "the verify fixture must pass:\n{text}");
    for name in [
        "ring_violation",
        "ring_path_is_breadth_first",
        "switch_witness_is_shortest",
        "safe_model_is_proved",
        "capped_walk_is_bounded_never_proved",
        "broken_init_is_violated_with_empty_path",
        "unusable_models_are_unknown",
    ] {
        assert!(
            text.contains(&format!("TEST {name}#1 PASS")),
            "missing PASS for {name}:\n{text}"
        );
    }
    assert!(text.contains("7/7 tests passed"), "all seven pins:\n{text}");
}

/// 2026-12-26 (blood-adoption P5): the positive floor for the gate itself —
/// mutating the invariant so state 3 no longer fails must make the
/// ring_violation pin FAIL (a green suite on a broken model would be the
/// "gate inspecting nothing" failure mode).
#[test]
fn breaking_the_model_fails_the_pin() {
    let source = std::fs::read_to_string(fixture()).expect("read fixture");
    let mutated = source.replace(
        "    when s == 3 {\n        term 7;\n    };",
        "    when s == 3 {\n        term 0;\n    };",
    );
    assert_ne!(mutated, source, "the mutation must change the fixture");
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("verify_model_mutated.bv");
    std::fs::write(&path, mutated).unwrap();
    let (ok, text) = run(&path);
    assert!(!ok, "the mutated model must fail:\n{text}");
    assert!(
        text.contains("TEST ring_violation#1 FAIL"),
        "the violated-model pin must fail first:\n{text}"
    );
}
