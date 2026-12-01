// ===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
// ===----------------------------------------------------------------------===//

use std::path::Path;
use std::process::{Command, Output};

fn brievc(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_brievc"))
        .args(args)
        .current_dir(dir)
        .env("BRIEV_HOME", env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("run brievc")
}

fn successful(result: Output) -> String {
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    String::from_utf8(result.stdout).expect("UTF-8 report")
}

fn proof(source: &str) -> String {
    let dir = tempfile::tempdir().expect("temporary project");
    std::fs::write(dir.path().join("reactor.bv"), source).expect("write source");
    successful(brievc(dir.path(), &["reactor-proof", "reactor.bv"]))
}

const HANDOFF: &str = "
let phase: Int = 0;
node advance [phase == 0][phase == 1] { phase = 1; term; };
node finish [phase == 1][phase == 2] { phase = 2; term; };
";

#[test]
fn distinguishes_completed_and_broken_handoffs() {
    let good = proof(HANDOFF);
    assert!(good.contains("quiescent exit at step 2: phase=2"), "{good}");
    assert!(!good.contains("unreachable node"), "{good}");
    assert!(!good.contains("co-enabled"), "{good}");

    let broken = proof(&HANDOFF.replace("[phase == 1][phase == 2]", "[phase == 3][phase == 2]"));
    assert!(
        broken.contains("quiescent exit at step 1: phase=1"),
        "{broken}"
    );
    assert!(broken.contains("unreachable node: finish"), "{broken}");
}

#[test]
fn distinguishes_a_loop_from_a_partial_search() {
    let cycle = proof(&HANDOFF.replace("[phase == 2] { phase = 2", "[phase == 0] { phase = 0"));
    assert!(cycle.contains("repeatable cycle at step 2:"), "{cycle}");
    assert!(cycle.contains("advance -> finish"), "{cycle}");

    let growth = proof(
        "
let count: Int = 0;
node advance [count >= 0][count > 0] { count = count + 1; term; };
",
    );
    assert!(growth.contains("unknown: state limit (4096)"), "{growth}");
    assert!(!growth.contains("unreachable node"), "{growth}");
}

#[test]
fn gives_a_state_for_co_enabled_conflicts() {
    let overlap = proof(&HANDOFF.replace("[phase == 1][phase == 2]", "[phase == 0][phase == 2]"));
    assert!(
        overlap.contains("co-enabled at step 0: advance, finish"),
        "{overlap}"
    );
    assert!(
        overlap.contains("shared write candidate: phase"),
        "{overlap}"
    );
    assert!(overlap.contains("read/write candidate: phase"), "{overlap}");
    assert!(overlap.contains("unknown: scheduling"), "{overlap}");
}

#[test]
fn reports_unsupported_effects_without_proving_absence() {
    let report = proof(&HANDOFF.replace("phase = 1; term;", "phase = 1; Print#(\"hi\"); term;"));
    assert!(report.starts_with("unknown:"), "{report}");
    assert!(!report.contains("unreachable node"), "{report}");
}

#[test]
fn external_events_leave_reachability_open() {
    let report = proof(&format!("trg requested @ 0x1000;\n{HANDOFF}"));
    assert!(report.starts_with("unknown: external triggers"), "{report}");
    assert!(!report.contains("quiescent exit"), "{report}");
}

#[test]
fn hosted_program_exits_at_quiescence_without_an_explicit_terminator() {
    let dir = tempfile::tempdir().expect("temporary project");
    std::fs::write(dir.path().join("reactor.bv"), HANDOFF).expect("write source");
    successful(brievc(dir.path(), &["build", "reactor.bv", "--out", "out"]));
    let result = Command::new("timeout")
        .args(["5", "./out/reactor"])
        .current_dir(dir.path())
        .output()
        .expect("run native reactor with a timeout");
    assert_eq!(result.status.code(), Some(0), "{result:?}");
}
