// Scratch-path isolation ratchet (plan `.opencode/plans/2026-12-13-scratch-isolation.md`).
//
// WHY: a test scratch path is a fact about ONE run, but the harness spelled 41 of
// them as constants under `target/`. Two gate runs on the same checkout then
// delete each other's files: `tier1_corpus_reports_stdout_drift` failed inside
// `gate.sh quick` with `ran == 1` of 2 and the message "thread panicked", while
// passing alone in 9 s. `tests/daily_use_smoke.rs` now derives its paths from a
// per-process root.
//
// WHAT THIS GATE DOES: holds the line. It reads every `tests/*.rs`, collects the
// `target/<literal>` scratch prefixes they spell, and fails on any addition to the
// known set. Converting the remaining files is a separate, incremental job (each
// needs its own concurrency argument); this gate only makes sure the set cannot
// grow while that happens.
//
// HONEST SCOPE: passing does NOT prove the paths are isolated — it proves the
// known-list is unchanged. The isolation itself is pinned by
// `daily_use_smoke::scratch_root_is_private_to_this_process` and by the fact that
// `daily_use_smoke` no longer appears in this manifest at all.

use std::collections::BTreeSet;
use std::path::Path;

/// Prefixes that belong to cargo/tooling rather than test scratch space.
const BUILD_DIRS: &[&str] = &[
    "target/release",
    "target/debug",
    "target/gate-results",
];

/// Paths under `target/` that are DELIBERATELY shared, with the reason. These are
/// not debt: each is a lock or a persisted finding that is useless unless every
/// process sees the same one.
const DELIBERATE_SHARED: &[&str] = &[
    // Cross-process claim: serialises the expensive gemm baseline build. A
    // per-process path would let two runs build it at once and defeat the claim.
    "target/saltpetre-gemm-baseline",
    "target/saltpetre-gemm-baseline.lock",
    // Persisted failure artifacts: the point is to leave them for a human.
    "target/simulation-failure",
    "target/memory-failure",
    "target/bv_stress_findings",
    // The toolchain's own output directory, not test scratch.
    "target/compiler-in-briv",
];

/// Scratch prefixes still spelled as constants. EMPTIED on 2026-12-13 (38 -> 0):
/// every test scratch path now comes from `common::scratch_root`, which puts the
/// process id in the path. Adding an entry is a regression; this list exists so
/// the gate can say so with the path's name.
const KNOWN_SCRATCH: &[&str] = &[];


/// The number of test files this gate expected to scan when it landed. A sweep
/// that inspects nothing must fail, not pass (Golden Rule: positive floor).
const MIN_FILES_SCANNED: usize = 170;

/// Every `target/<literal>` prefix spelled by a test source.
///
/// One linear pass over `match_indices`: an earlier version moved a shrinking
/// slice and re-`find`ed from its start, which is quadratic on a file with many
/// matches.
fn scratch_prefixes_in(src: &str) -> Vec<String> {
    // Two spellings, both seen in the tree (and the second is what let
    // `projections` slip past the first version of this gate):
    //   Path::new(PROJECT_ROOT).join("target/<x>")   — absolute, joined
    //   a bare relative `Path::new("target/…")`       — resolved against the CWD
    let joined = src
        .match_indices("join(\"target/")
        .filter_map(|(at, matched)| {
            let after = &src[at + matched.len()..];
            let end = after.find('"')?;
            Some(after[..end].split('/').next().unwrap_or("").to_string())
        });
    let relative = src
        .match_indices("Path::new(\"target/")
        .filter_map(|(at, matched)| {
            let after = &src[at + matched.len()..];
            let end = after.find('"')?;
            Some(after[..end].split('/').next().unwrap_or("").to_string())
        });
    joined
        .chain(relative)
        .filter(|head| !head.is_empty())
        .map(|head| format!("target/{head}"))
        .collect()
}

/// The one root tests are ALLOWED to spell: the per-process isolation root. It is
/// sanctioned only because its leaf carries the pid — so a file that names it must
/// also call `process::id()` (checked below). Otherwise it would be just another
/// constant, which is the whole defect this gate exists to stop.
const SANCTIONED_ROOT: &str = "target/briev-test";  // prefix: target/briev-test-<pid>-<nanos>/

/// The scratch prefixes one test file spells, minus the cargo/tooling dirs.
fn scratch_prefixes_of(path: &Path) -> BTreeSet<String> {
    let src = std::fs::read_to_string(path).expect("read test source");
    // Comment lines are documentation, not paths: this gate's own rustdoc names
    // both spellings, and a scanner that reads them flags itself.
    let src = src
        .lines()
        .filter(|line| !line.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n");
    scratch_prefixes_in(&src)
        .into_iter()
        .filter(|prefix| !BUILD_DIRS.contains(&prefix.as_str()))
        .filter(|prefix| {
            if prefix != SANCTIONED_ROOT {
                return true;
            }
            assert!(
                src.contains("process::id()"),
                "{}: spells `{SANCTIONED_ROOT}` but never puts the process id in the path — \
                 that root is only sanctioned when its leaf is per-process",
                path.display()
            );
            false
        })
        .collect()
}

/// Fail on any fixed scratch prefix that is not in the manifest, and on a stale
/// manifest entry whose file no longer spells it.
#[test]
fn no_new_fixed_scratch_paths() {
    let tests_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
    let mut scanned = 0usize;
    let mut found: BTreeSet<String> = BTreeSet::new();
    for entry in std::fs::read_dir(&tests_dir).expect("read tests/") {
        let path = entry.expect("dir entry").path();
        if path.extension().and_then(|e| e.to_str()) != Some("rs") {
            continue;
        }
        scanned += 1;
        found.extend(scratch_prefixes_of(&path));
    }
    assert!(
        scanned >= MIN_FILES_SCANNED,
        "scratch-path sweep inspected {scanned} test files, floor is {MIN_FILES_SCANNED} — \
         a gate that scans nothing must not pass"
    );

    // Split what the tree spells into the deliberate (must be shared) and the
    // debt (must be empty). Comparing the debt against KNOWN_SCRATCH is what
    // holds the line; the deliberate set is checked for presence so the scanner
    // cannot pass by seeing nothing.
    let deliberate: BTreeSet<String> = found
        .iter()
        .filter(|p| DELIBERATE_SHARED.contains(&p.as_str()))
        .cloned()
        .collect();
    let debt: BTreeSet<String> = found.difference(&deliberate).cloned().collect();
    assert!(
        deliberate.len() >= 3,
        "the sweep did not see the deliberate shared paths ({deliberate:?}) — the scanner is \
         broken: it inspected {scanned} files and reported {found:?}"
    );

    let known: BTreeSet<String> = KNOWN_SCRATCH.iter().map(|s| s.to_string()).collect();
    let added: Vec<&String> = debt.difference(&known).collect();
    assert!(
        added.is_empty(),
        "new fixed scratch path(s) under target/: {added:?}\n\
         A scratch path is a fact about one run — derive it from a per-process root \
         (see `scratch_root` in tests/daily_use_smoke.rs) instead of spelling a constant \
         another concurrent run would share."
    );

    let stale: Vec<&String> = known.difference(&debt).collect();
    assert!(
        stale.is_empty(),
        "manifest entries no longer spelled by any test: {stale:?}\n\
         Delete them from KNOWN_SCRATCH — a manifest that overstates the debt hides the next addition."
    );

}
