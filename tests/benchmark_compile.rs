//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//
//! Every benchmark must COMPILE, on every commit.
//!
//! The timing suite (`benchmarks/build_and_bench.sh`) compiles and runs each
//! benchmark, but it takes the better part of an hour and is run by hand — so a
//! benchmark whose module the compiler now REJECTS can sit unnoticed for days.
//! It did: three benchmarks (`ring_buffer`, `global_lifetime`, `hash_ops`) were
//! rejected by the emitted-module check while every per-commit gate stayed green,
//! because nothing in the gates compiled a benchmark.
//!
//! This sweep is compile-only: no linking, no timing, no machine sensitivity. It
//! answers one question — does `brievc build --llvm` accept the program? — and it
//! answers it for every `benchmarks/*.bv`, with a floor so an empty directory
//! cannot pass and a named list so a failure says WHICH benchmark and why.
//!
//! Deliberately not a timing gate: timings belong to the harness, which controls
//! the link line, `-O3 -flto`, and the C baseline. This is the cheap half that
//! belongs beside the rest of the per-commit checks.

use std::path::{Path, PathBuf};
use std::process::Command;

/// A sweep over fewer programs than this is not a sweep.
const MIN_BENCHMARKS: usize = 50;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// Every benchmark source, sorted so a failure list is stable.
fn benchmark_sources() -> Vec<PathBuf> {
    let dir = root().join("benchmarks");
    let Ok(entries) = std::fs::read_dir(&dir) else {
        panic!("no benchmarks directory at {}", dir.display());
    };
    let mut out: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().and_then(|e| e.to_str()) == Some("bv"))
        .collect();
    out.sort();
    out
}

#[test]
fn every_benchmark_compiles() {
    let out_dir = root().join("target/benchmark_compile");
    std::fs::create_dir_all(&out_dir).expect("create target/benchmark_compile");
    let sources = benchmark_sources();
    assert!(
        sources.len() >= MIN_BENCHMARKS,
        "the sweep found {} benchmarks, floor {MIN_BENCHMARKS} — a sweep that compiles \
         nothing must not pass",
        sources.len()
    );

    let mut failures: Vec<String> = Vec::new();
    for source in &sources {
        let name = source
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default();
        let out = Command::new(env!("CARGO_BIN_EXE_brievc"))
            .arg("build")
            .arg(source)
            .arg("--llvm")
            .arg("--out")
            .arg(out_dir.join(&name))
            .arg("--stdlib-path")
            .arg(root().join("lib/std"))
            .output()
            .expect("spawn brievc");
        if out.status.success() {
            continue;
        }
        let stderr = String::from_utf8_lossy(&out.stderr);
        // Keep the FIRST diagnostic line: the full text for 60 benchmarks would
        // bury the list, and the first line names the defect.
        let why = stderr
            .lines()
            .find(|line| line.contains("error") || line.contains("why:"))
            .unwrap_or("(no diagnostic)")
            .trim()
            .to_string();
        failures.push(format!("{name}: {why}"));
    }

    assert!(
        failures.is_empty(),
        "{} of {} benchmarks no longer compile:\n{}",
        failures.len(),
        sources.len(),
        failures.join("\n")
    );
}
