//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//
//! Corpus-wide ownership gap census (invariant 5 of
//! `.opencode/plans/2026-12-11-ownership-switch-to-derived-facts.md`).
//!
//! `hir::owned_storage` derives ownership from the DECLARATION and, at every
//! site that also derives a release KIND, refuses to guess: a value it believes
//! owned but cannot name a releaser for gets no release and a `GapNoKind`
//! event. Since `String` (primordial table) and every heap `coll` (declared
//! shape) always have a kind, a gap is a disagreement between two derivations —
//! a compiler bug, not a case.
//!
//! This sweep asserts ZERO gaps across the whole corpus. It runs in
//! `gate.sh full` only (it is deliberately absent from `QUICK_INTEGRATIONS`): the
//! per-commit subset lives in `escape_free_ownership`.
//!
//! Two floors keep it honest:
//! - a file floor, so a sweep that finds nothing fails instead of passing;
//! - a RELEASE floor, so "zero gaps" cannot be true merely because the census
//!   observed nothing at all. The first version of the per-commit gate passed
//!   exactly that way: with the derivation forced to fail it reported
//!   `releases inserted: 0, ownership gaps: 0`, because nothing reached a
//!   reporting site.

use std::path::{Path, PathBuf};
use std::process::Command;

const GAP_MARKER: &str = "ownership gaps (owned but no named releaser)";
const RELEASE_MARKER: &str = "releases inserted:";
const MIN_FILES: usize = 150;
const MIN_RELEASES: usize = 20;

/// Programs to sweep: the tier1 corpus and the load fixtures.
fn corpus() -> Vec<PathBuf> {
    let mut out = programs_in("tests/tier1");
    out.extend(programs_in("tests/fixtures/load"));
    out.sort();
    out
}

/// The `.bv` programs directly inside one directory.
fn programs_in(dir: &str) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(Path::new(dir)) else {
        return Vec::new();
    };
    entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().and_then(|e| e.to_str()) == Some("bv"))
        .collect()
}

/// The integer that follows `marker` on its line, if the section ran.
fn count_after(text: &str, marker: &str) -> Option<usize> {
    text.lines()
        .find(|line| line.contains(marker))
        .and_then(|line| line.rsplit(':').next())
        .and_then(|n| n.trim().parse().ok())
}

#[test]
fn no_ownership_gap_across_the_corpus() {
    let files = corpus();
    assert!(
        files.len() >= MIN_FILES,
        "the sweep must cover the corpus, found {} programs",
        files.len()
    );

    let mut gaps: Vec<String> = Vec::new();
    let mut releases = 0usize;
    let mut swept = 0usize;
    let mut failures: Vec<String> = Vec::new();

    for path in &files {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        let out = Command::new(env!("CARGO_BIN_EXE_brievc"))
            .args([
                "memcheck",
                &path.to_string_lossy(),
                "--stdlib-path",
                "lib/std",
            ])
            .output()
            .expect("spawn brievc memcheck");
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        if !out.status.success() {
            failures.push(format!("{name}: memcheck exited non-zero"));
            continue;
        }
        // Both sections must have run: a missing marker means the program did
        // not reach the owned tier, so its silence proves nothing.
        let Some(gap_count) = count_after(&text, GAP_MARKER) else {
            failures.push(format!("{name}: the gap census did not run"));
            continue;
        };
        let Some(release_count) = count_after(&text, RELEASE_MARKER) else {
            failures.push(format!("{name}: the release census did not run"));
            continue;
        };
        swept += 1;
        releases += release_count;
        if gap_count > 0 {
            gaps.push(format!("{name}: {gap_count}"));
        }
    }

    assert!(
        failures.is_empty(),
        "the sweep must observe every program before it can vouch for any: {failures:#?}"
    );
    assert_eq!(swept, files.len(), "every program must be observed");
    assert!(
        releases >= MIN_RELEASES,
        "the sweep observed only {releases} releases across {swept} programs; \
         a zero-gap verdict is meaningless if the census saw no release work"
    );
    assert!(
        gaps.is_empty(),
        "owned values with no named releaser (a derivation disagreement, not a \
         conservative leak): {gaps:#?}"
    );
}
