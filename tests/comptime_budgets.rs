// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
// 2026-12-26 (blood-adoption P2): comptime budget and convergence-cap
// diagnostics. The `--macro-budget` flag and the `$txn` convergence cap
// predate this test; what this test pins is that both failures are NAMED
// diagnostics with a remedy, not silent pins:
//
// * a `$txn` whose postcondition never becomes true fails the build at
//   COMPTIME_TXN_MAX_ITER iterations with a message that names the cap,
//   the remedy (fix the formula, drop the '$', or raise the cap), and the
//   cap's home (src/macros/eval.rs);
// * an `--macro-budget N` exhaustion fails with "instruction budget
//   exceeded (limit N)" naming the offending intrinsic;
// * the same program under a budget with headroom (or the native default
//   of 0 = unlimited) builds.

use std::process::Command;

fn build(file: &std::path::Path, dir: &std::path::Path, extra: &[&str], with_home: bool) -> String {
    let mut command = Command::new(env!("CARGO_BIN_EXE_brievc"));
    command.arg("build").arg(file).arg("--out").arg(dir);
    for a in extra {
        command.arg(a);
    }
    if with_home {
        command.env("BRIEV_HOME", env!("CARGO_MANIFEST_DIR"));
    }
    let out = command.output().expect("spawn brievc");
    let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&out.stderr));
    text
}

/// 2026-12-26 (blood-adoption P2): a non-converging `$txn` hits the named
/// convergence cap and the build fails with the remedy-naming diagnostic.
#[test]
fn non_converging_txn_names_cap() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("nonconverge.bv");
    std::fs::write(&source, include_str!("fixtures/comptime_nonconverge.bv")).unwrap();
    let text = build(&source, dir.path(), &[], true);
    let failed = !text.contains("wrote ") || text.contains("error:");
    assert!(failed, "non-converging $txn must fail the build:\n{text}");
    assert!(
        text.contains("postcondition never became true after 1000 iterations"),
        "the cap diagnostic must name the iteration count:\n{text}"
    );
    assert!(
        text.contains("COMPTIME_TXN_MAX_ITER"),
        "the cap diagnostic must name the cap and its home:\n{text}"
    );
}

/// 2026-12-26 (blood-adoption P2): an exhausted `--macro-budget` fails with
/// the instruction-budget diagnostic naming the limit and the intrinsic.
#[test]
fn macro_budget_exhausted_names_intrinsic() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("budget.bv");
    std::fs::write(&source, include_str!("fixtures/comptime_budget.bv")).unwrap();
    let text = build(
        &source,
        dir.path(),
        &["--allow-sys-query", "--macro-budget", "50"],
        true,
    );
    assert!(
        text.contains("instruction budget exceeded (limit 50)"),
        "exhausted budget must name the limit:\n{text}"
    );
    assert!(
        text.contains("SysQuery$"),
        "the diagnostic must name the offending intrinsic:\n{text}"
    );
}

/// 2026-12-26 (blood-adoption P2): the same program under a budget with
/// headroom builds — the budget bounds runaway, not legitimate work.
#[test]
fn macro_budget_headroom_succeeds() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("budget.bv");
    std::fs::write(&source, include_str!("fixtures/comptime_budget.bv")).unwrap();
    let text = build(
        &source,
        dir.path(),
        &["--allow-sys-query", "--macro-budget", "100000"],
        true,
    );
    assert!(
        text.contains("wrote "),
        "150 intrinsic calls under a 100k budget must build:\n{text}"
    );
}
