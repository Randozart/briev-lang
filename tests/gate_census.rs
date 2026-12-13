// Test-census gate (plan `.opencode/plans/2026-12-13-open-work-consolidation.md`).
//
// WHY: `scripts/gate_selection.py` selects 49 integration suites for the
// per-commit gate; `tests/` holds 180. The other 131 were run by nothing, and
// every "pre-existing failure nobody noticed" of 2026-12-12/13 lived in that
// gap — `interpreter_callable_txn` (2 of 22 red), `ch06_string` (`@str.46`
// undefined), `list_int_each_wasm` (width mismatch), and six suites whose scratch
// paths only collided under concurrency. A suite nobody runs is not a test.
//
// WHAT THIS GATE DOES: makes silence impossible. Every test binary on disk must
// be either selected by the quick gate (T0) or covered by tier 1 (T1, the
// complement, run by `scripts/gate_tiers.py --tier 1 --run`). Nothing may sit in
// neither. It also asserts the *runner's* idea of T1 equals the census's idea, so
// the two cannot drift apart, and it ratchets the T1 count so a suite cannot be
// quietly dropped from the selection.

use std::collections::BTreeSet;
use std::path::Path;

/// Number of suites T1 covered when this gate landed (2026-12-13). Shrinking it
/// is a deliberate act: a suite that becomes T0 makes this floor fail until it is
/// lowered with the reason recorded here.
const TIER1_FLOOR: usize = 152;

/// Parse the `QUICK_INTEGRATIONS` tuple out of the gate selection module.
///
/// Reading the source is deliberate: it is the same file the runner executes, so
/// there is no second list to drift. (Same technique as
/// `tests/scratch_path_isolation.rs`.)
fn quick_suites() -> BTreeSet<String> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts/gate_selection.py");
    let text = std::fs::read_to_string(&path).expect("read scripts/gate_selection.py");
    let start = text
        .find("QUICK_INTEGRATIONS = (")
        .expect("QUICK_INTEGRATIONS tuple in gate_selection.py");
    // The tuple's entries carry comments with parentheses, so the terminator is a
    // `)` that begins a line — not the first `)` anywhere.
    let end = text[start..]
        .find("\n)")
        .map(|off| start + off)
        .expect("closing paren of QUICK_INTEGRATIONS");
    // Comment lines inside the tuple are prose and contain quoted words ("Exit"
    // was one, and a parser that believed it would look for a suite that does not
    // exist). Only the entries themselves are names.
    text[start..end]
        .lines()
        .filter(|line| !line.trim_start().starts_with('#'))
        .collect::<Vec<_>>()
        .join("\n")
        .split('"')
        .skip(1)
        .step_by(2)
        .map(str::to_string)
        .collect()
}

/// Every integration-test binary in `tests/` (the `common` module is not one).
fn all_suites() -> BTreeSet<String> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
    std::fs::read_dir(&dir)
        .expect("read tests/")
        .filter_map(|entry| {
            let path = entry.expect("dir entry").path();
            (path.extension().and_then(|e| e.to_str()) == Some("rs"))
                .then(|| path.file_stem()?.to_str().map(str::to_string))?
        })
        .collect()
}

/// The runner's selection, straight from `scripts/gate_tiers.py --list`.
fn runner_selection() -> BTreeSet<String> {
    let out = std::process::Command::new("python3")
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts/gate_tiers.py"))
        .arg("--list")
        .output()
        .expect("run scripts/gate_tiers.py --list");
    assert!(
        out.status.success(),
        "gate_tiers.py --list failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_string)
        .collect()
}

#[test]
fn every_suite_is_run_by_some_tier() {
    let quick = quick_suites();
    let all = all_suites();
    // Floor: a census that inspects nothing must not pass.
    assert!(
        all.len() >= 180,
        "census saw {} test binaries, expected the tree's 180 — the scanner is broken",
        all.len()
    );
    assert!(
        !quick.is_empty(),
        "census parsed no suites out of QUICK_INTEGRATIONS — the parser is broken"
    );

    let runner = runner_selection();
    let tier1: BTreeSet<String> = all.difference(&quick).cloned().collect();

    // 1. No suite may sit in neither tier.
    let covered: BTreeSet<String> = quick.union(&tier1).cloned().collect();
    let unrun: Vec<&String> = all.difference(&covered).collect();
    assert!(
        unrun.is_empty(),
        "suite(s) run by no gate tier: {unrun:?}\n\
         Add the suite to QUICK_INTEGRATIONS if it is cheap, or leave it to T1 — \
         but a suite that nothing runs is not a test."
    );

    // 2. The runner and the census must agree, or the gate is lying about coverage.
    assert_eq!(
        runner,
        tier1,
        "scripts/gate_tiers.py --list disagrees with the census about T1 \
         (runner-only: {:?}, census-only: {:?})",
        runner.difference(&tier1).collect::<Vec<_>>(),
        tier1.difference(&runner).collect::<Vec<_>>()
    );

    // 3. Every T0 name must name a suite that exists. A typo here runs nothing
    //    while the gate still reports success — the failure mode this whole
    //    census exists for, applied to the gate's own selection.
    let missing: Vec<&String> = quick.difference(&all).collect();
    assert!(
        missing.is_empty(),
        "QUICK_INTEGRATIONS names suite(s) with no test binary: {missing:?}"
    );

    // 4. Ratchet: T1 may not shrink by accident.
    assert!(
        tier1.len() >= TIER1_FLOOR,
        "T1 covers {} suites, floor is {TIER1_FLOOR} — a suite was dropped from the \
         selection; lower the floor deliberately if that is intended",
        tier1.len()
    );

    eprintln!(
        "test census: {} suites total, {} in T0 (per commit), {} in T1 ({} floor)",
        all.len(),
        quick.len(),
        tier1.len(),
        TIER1_FLOOR
    );
}

/// The selection runner refuses to report success on an empty list — the class of
/// bug this whole gate exists to prevent, applied to the runner itself.
#[test]
fn tier1_runner_is_not_silently_empty() {
    let runner = runner_selection();
    assert!(
        !runner.is_empty(),
        "gate_tiers.py --list produced nothing; an empty T1 would 'pass' while covering \
         no test at all"
    );
}
