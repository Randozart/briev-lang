// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
// 2026-12-26 (blood-adoption P6): std/simclock.bv — deterministic
// virtual-time periodic releases (SPEC §13.3). The @Hz runtime has no live
// scheduler to swap a clock into (see the plan's P6 reject-if), so virtual
// time lands as a model helper over std/periodic.bv and is pinned here:
// every release boundary, the coalescing rule, restart, and a seeded
// property walk run byte-identically across repeated runs.
//
// Unseeded test blocks pass; the seeded `schedule_invariants` block runs
// seed 0 (its default `--seed`). A determinism check re-runs the fixture
// and compares stdout byte-for-byte.

use std::path::PathBuf;
use std::process::Command;

fn fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("simclock_model.bv")
}

fn run(source: &std::path::Path, extra: &[&str]) -> (bool, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_brievc"))
        .arg("test")
        .arg(source)
        .arg("--tests-only")
        .args(extra)
        .output()
        .expect("spawn brievc test");
    let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&out.stderr));
    (out.status.success(), text)
}

/// 2026-12-26 (blood-adoption P6): every simclock pin passes, including the
/// seeded property block; and the output is byte-identical across runs
/// (determinism by construction — no wall clock is read).
#[test]
fn simclock_pins_and_determinism() {
    let (ok, first) = run(&fixture(), &["--seed", "11"]);
    assert!(ok, "the simclock fixture must pass:\n{first}");
    for name in [
        "release_never_early",
        "coalesced_poll_reports_skipped",
        "restart_is_a_fresh_origin",
        "advance_never_runs_backwards",
        "schedule_invariants",
    ] {
        assert!(
            first.contains(&format!("TEST {name}#1 PASS")),
            "missing PASS for {name}:\n{first}"
        );
    }
    assert!(
        first.contains("5/5 tests passed"),
        "all five pins:\n{first}"
    );
    for run_index in 0..3 {
        let (ok2, again) = run(&fixture(), &["--seed", "11"]);
        assert!(ok2, "re-run {run_index} must pass:\n{again}");
        assert_eq!(
            first, again,
            "re-run {run_index} output must be byte-identical (no wall clock)"
        );
    }
}

/// Recursively copy `src` to `dst` (test-local tree for the mutation control).
fn copy_tree(src: &std::path::Path, dst: &std::path::Path) {
    std::fs::create_dir_all(dst).expect("create copy dir");
    for entry in std::fs::read_dir(src).expect("read dir") {
        let entry = entry.expect("dir entry");
        let target = dst.join(entry.file_name());
        if entry.file_type().expect("file type").is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), &target).expect("copy file");
        }
    }
}

/// 2026-12-26 (blood-adoption P6): a non-coalescing monitor must FAIL the
/// pins; a green suite on a broken clock would be a false gate. The control
/// mutates a temp copy of `lib/std` (the fixture imports `std/simclock.bv`)
/// and points the compiler's stdlib root (`BRIEV_STDLIB_PATH`) at it.
#[test]
fn broken_monitor_fails_the_pins() {
    let dir = tempfile::tempdir().unwrap();
    let repo_lib = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("lib");
    let temp_lib = dir.path().join("lib");
    copy_tree(&repo_lib, &temp_lib);
    let simclock = temp_lib.join("std").join("simclock.bv");
    let source = std::fs::read_to_string(&simclock).expect("read simclock.bv");
    // Break coalescing: forget to count the skipped releases.
    let mutated = source.replace(
        "skipped: clock.skipped + (due - clock.cursor - 1),",
        "skipped: clock.skipped,",
    );
    assert_ne!(mutated, source, "the mutation must change simclock.bv");
    std::fs::write(&simclock, mutated).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_brievc"))
        .arg("test")
        .arg(fixture())
        .args(["--tests-only", "--seed", "11"])
        .env("BRIEV_STDLIB_PATH", &temp_lib)
        .output()
        .expect("spawn brievc test");
    let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&out.stderr));
    assert!(
        !out.status.success(),
        "the mutated monitor must fail:\n{text}"
    );
    assert!(
        text.contains("TEST coalesced_poll_reports_skipped#1 FAIL")
            || text.contains("TEST schedule_invariants#1 FAIL"),
        "a broken coalescing rule must fail a pin:\n{text}"
    );
}
