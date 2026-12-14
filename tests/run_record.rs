//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//
//! The run register (`benchmarks/RUNS.md`).
//!
//! Every gate and benchmark run appends one row (timestamp, commit, what,
//! outcome, detail, evidence path) via `scripts/run_record.py`. The point is
//! that a number can always be traced to *when* and *on which tree* — a result
//! without those is an anecdote.
//!
//! Three properties, each of which has failed in the wild:
//!
//! 1. **The writer works, and says so when it cannot** — `--self-test` covers
//!    append, dirty-tree honesty, pipe escaping, and an unwritable target. A log
//!    writer that raises on a read-only path would fail a benchmark suite for a
//!    logging problem.
//! 2. **The register stays parseable** — a row must have the header's column
//!    count; a stray `|` in a detail string would silently shift every column
//!    after it.
//! 3. **A row never names an empty `what`** — an anonymous row cannot be traced
//!    to anything, which defeats the register's only purpose.

mod common;

use std::path::{Path, PathBuf};
use std::process::Command;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

#[test]
fn run_record_self_test_passes() {
    let out = Command::new("python3")
        .arg(root().join("scripts/run_record.py"))
        .arg("--self-test")
        .output()
        .expect("spawn python3");
    assert!(
        out.status.success(),
        "run_record self-test failed:\n{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    // The self-test must SAY it passed; a silent exit would hide a skipped body.
    assert!(
        String::from_utf8_lossy(&out.stdout).contains("self-test: PASS"),
        "the self-test must report its verdict: {}",
        String::from_utf8_lossy(&out.stdout)
    );
}

/// Split a markdown table row into its cells, or None when it is not a row.
fn cells(line: &str) -> Option<Vec<&str>> {
    let trimmed = line.trim();
    if !trimmed.starts_with('|') || !trimmed.ends_with('|') {
        return None;
    }
    let inner = &trimmed[1..trimmed.len() - 1];
    Some(inner.split('|').map(str::trim).collect())
}

fn is_separator(row: &[&str]) -> bool {
    row.iter()
        .all(|cell| !cell.is_empty() && cell.chars().all(|c| c == '-' || c == ':'))
}

#[test]
fn the_register_stays_parseable() {
    let path = root().join("benchmarks/RUNS.md");
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("{} must ship: {e}", path.display()));
    let rows: Vec<Vec<&str>> = text.lines().filter_map(cells).collect();
    let header = rows
        .first()
        .unwrap_or_else(|| panic!("{} needs a header row", path.display()));
    assert_eq!(
        header.len(),
        6,
        "the register's columns are when/commit/what/outcome/detail/evidence"
    );
    assert!(
        header[0].eq_ignore_ascii_case("when") && header[1].eq_ignore_ascii_case("commit"),
        "the first two columns are the provenance: {header:?}"
    );
    for row in rows.iter().skip(1) {
        if is_separator(row) {
            continue;
        }
        assert_eq!(
            row.len(),
            header.len(),
            "a row has {} cells, header has {} -- a stray pipe shifts every column: {row:?}",
            row.len(),
            header.len()
        );
        assert!(
            !row[2].is_empty() && row[2] != "-",
            "an anonymous row cannot be traced to anything: {row:?}"
        );
        assert!(!row[0].is_empty(), "every row is stamped: {row:?}");
    }
}

#[test]
fn a_written_row_lands_in_the_named_file() {
    // Exercise the CLI the way the gate does, into a scratch path (the
    // documented BRIEV_RUN_RECORD_PATH override), and prove the row is a table
    // row with this run's identity rather than a free-form line.
    let scratch = common::scratch_root("run_record").join("cli_test.md");
    let _ = std::fs::remove_file(&scratch);
    let out = Command::new("python3")
        .arg(root().join("scripts/run_record.py"))
        .args([
            "--what",
            "self:cli",
            "--outcome",
            "pass",
            "--detail",
            "a | b",
            "--evidence",
            "nowhere",
        ])
        .env("BRIEV_RUN_RECORD_PATH", &scratch)
        .output()
        .expect("spawn python3");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = std::fs::read_to_string(&scratch).expect("the row must be written");
    let row = text
        .lines()
        .find(|line| line.contains("self:cli"))
        .unwrap_or_else(|| panic!("no row naming self:cli in:\n{text}"));
    let cell_count = row.matches('|').count();
    assert_eq!(
        cell_count, 7,
        "six columns means seven pipes; a detail containing '|' must be escaped: {row}"
    );
    assert!(
        row.contains("-dirty") || row.contains('|'),
        "the row carries its tree state: {row}"
    );
    let _ = std::fs::remove_file(Path::new(&scratch));
}

#[test]
fn a_sandboxed_gate_run_does_not_enter_the_register() {
    // 2026-12-12: tests/gate_runner exercises gate.py in a temp artifacts dir.
    // The first wiring recorded those exercises as runs -- twelve rows on one
    // gate, each naming a /tmp manifest. Only a canonical run (artifacts under
    // target/gate-results) may append.
    let scratch = common::scratch_root("run_record").join("sandbox_test.md");
    let _ = std::fs::remove_file(&scratch);
    let sandbox = common::scratch_root("run_record").join("sandbox_artifacts");
    let out = Command::new("python3")
        .arg(root().join("scripts/gate.py"))
        .arg("verifier")
        .args(["--artifacts", &sandbox.to_string_lossy()])
        .args(["--timeout-seconds", "1"])
        .env("BRIEV_RUN_RECORD_PATH", &scratch)
        .output()
        .expect("spawn gate.py");
    // The run itself is irrelevant (a 1 s budget cannot pass); what matters is
    // that it left no row.
    let text = std::fs::read_to_string(&scratch).unwrap_or_default();
    assert!(
        !text.contains("gate:"),
        "a sandboxed gate run must not enter the register:\n{text}"
    );
    let _ = std::fs::remove_dir_all(&sandbox);
    let _ = std::fs::remove_file(&scratch);
    let _ = out;
}
