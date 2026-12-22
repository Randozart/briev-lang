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
//! answers one question — does `brievc build --llvm` accept the program?
//!
//! **The list comes from the harness, not from a glob.** `benchmarks/*.bv` drags
//! in derivation sources (`*.derive`) and custom-build companions that are not
//! standalone programs, so a glob reports failures that are artefacts of the
//! sweep. `BENCHMARKS=(…)` in `benchmarks/build_and_bench.sh` is the authority on
//! what a benchmark is; this file parses it. Names in that list with no `.bv`
//! source (`bridge_glue`, `bridge_multi`) are custom builds and are counted, not
//! compiled. A floor on BOTH counts keeps a parser regression from passing.
//!
//! Deliberately not a timing gate: timings belong to the harness, which controls
//! the link line, `-O3 -flto`, and the C baseline. This is the cheap half that
//! belongs beside the rest of the per-commit checks.

#[path = "common/bounded.rs"]
mod bounded;
mod common;

use std::path::{Path, PathBuf};
use std::process::Command;

/// A sweep over fewer programs than this is not a sweep.
const MIN_LISTED: usize = 40;
/// Of those, the harness's custom-build entries have no `.bv` to compile.
const MIN_COMPILED: usize = 38;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// The harness's own benchmark list: quoted names inside `BENCHMARKS=( … )`,
/// with `#` comments (including commented-out entries) ignored.
fn harness_list() -> Vec<String> {
    let script = root().join("benchmarks/build_and_bench.sh");
    let text = std::fs::read_to_string(&script)
        .unwrap_or_else(|e| panic!("{} must be readable: {e}", script.display()));
    let start = text
        .find("BENCHMARKS=(")
        .unwrap_or_else(|| panic!("{} has no BENCHMARKS=( list", script.display()))
        + "BENCHMARKS=(".len();
    let body = &text[start..];
    let end = body
        .find("\n)")
        .expect("the BENCHMARKS list must be closed");
    let mut names = Vec::new();
    for line in body[..end].lines() {
        let code = line.split('#').next().unwrap_or("");
        for quoted in code.split('"').skip(1).step_by(2) {
            if !quoted.is_empty() {
                names.push(quoted.to_string());
            }
        }
    }
    names
}

#[test]
fn every_benchmark_compiles() {
    let out_dir = common::scratch_root("benchmark_compile");
    std::fs::create_dir_all(&out_dir).expect("create target/benchmark_compile");
    let listed = harness_list();
    assert!(
        listed.len() >= MIN_LISTED,
        "the harness lists {} benchmarks, floor {MIN_LISTED} — a parser that finds \
         nothing must not pass",
        listed.len()
    );

    let mut custom: Vec<String> = Vec::new();
    let mut sources: Vec<String> = Vec::new();
    for name in &listed {
        if root()
            .join("benchmarks")
            .join(format!("{name}.bv"))
            .exists()
        {
            sources.push(name.clone());
        } else {
            custom.push(name.clone());
        }
    }
    let compiled = sources.len();
    let jobs = bounded::configured_jobs("BRIEV_BENCH_JOBS", 4);
    let results = bounded::ordered_map(&sources, jobs, |name| -> Option<String> {
        let source = root().join("benchmarks").join(format!("{name}.bv"));
        let out = match Command::new(env!("CARGO_BIN_EXE_brievc"))
            .arg("build")
            .arg(&source)
            .arg("--llvm")
            .arg("--out")
            .arg(out_dir.join(name))
            .arg("--stdlib-path")
            .arg(root().join("lib/std"))
            .output()
        {
            Ok(out) => out,
            Err(e) => return Some(format!("spawn brievc: {e}")),
        };
        if out.status.success() {
            return None;
        }
        let stderr = String::from_utf8_lossy(&out.stderr);
        // The first ERROR (not a warning's "why:" line) names the defect.
        let why = stderr
            .lines()
            .find(|line| line.trim_start().starts_with("error"))
            .or_else(|| stderr.lines().find(|line| line.contains("why:")))
            .unwrap_or("(no diagnostic)")
            .trim()
            .to_string();
        Some(why)
    });

    let mut failures: Vec<String> = Vec::new();
    for (name, result) in sources.iter().zip(results) {
        match result {
            Ok(None) => {}
            Ok(Some(why)) => failures.push(format!("{name}: {why}")),
            Err(()) => failures.push(format!("{name}: worker panicked")),
        }
    }

    assert!(
        compiled >= MIN_COMPILED,
        "compiled {compiled} benchmarks, floor {MIN_COMPILED} (custom builds: {custom:?})"
    );
    assert!(
        failures.is_empty(),
        "{} of {} benchmarks no longer compile:\n{}",
        failures.len(),
        compiled,
        failures.join("\n")
    );
}

/// Seven benchmarks fix their workload in the source and never read `BOUND`, so
/// `BENCH_BOUND` cannot scale them and a step count is meaningless for them. They
/// are legitimate benchmarks; what the harness owes them is a wall-clock cap, which
/// `BENCH_TIME_CAP` supplies for every timer invocation.
const FIXED_WORK: [&str; 7] = [
    "async_counters_idio",
    "bit_clear",
    "iir_filter",
    "precompute_sum",
    "recommender",
    "ring_buffer",
    "ws_frame",
];

#[test]
fn every_benchmark_is_either_step_bounded_or_declared_fixed_work() {
    // 2026-12-12, from the measured cost budget
    // (benchmarks/results/2026-12-12-runtime-cost-budget.md): a benchmark that
    // reads BOUND is scalable by the harness; one that does not must be declared
    // here, so a NEW benchmark that forgets BOUND cannot slip in silently and
    // produce an unbounded run. This is the gate for the defect that let
    // nbody_newton_accel run for hours.
    let listed = harness_list();
    assert!(!listed.is_empty(), "the harness list must parse");
    let mut unexplained: Vec<String> = Vec::new();
    let mut bounded = 0usize;
    for name in &listed {
        let source = root().join("benchmarks").join(format!("{name}.bv"));
        if !source.exists() {
            continue; // custom build
        }
        let text = std::fs::read_to_string(&source).unwrap_or_default();
        if text.contains("BOUND") {
            bounded += 1;
        } else if !FIXED_WORK.contains(&name.as_str()) {
            unexplained.push(name.clone());
        }
    }
    assert!(
        bounded >= 30,
        "only {bounded} benchmarks read BOUND — the check would be vacuous"
    );
    assert!(
        unexplained.is_empty(),
        "these benchmarks neither read BOUND nor are declared fixed-work, so nothing \
         bounds their runtime: {unexplained:?}\n\
         Give the benchmark a BOUND-driven loop, or add it to FIXED_WORK with its \
         measured runtime."
    );
}

#[test]
fn the_harness_caps_every_timed_run() {
    // A step bound can be wrong (nbody_newton_accel's was). Require the wall
    // clock cap on every timer reference except the compiler's output path.
    // Unknown reference forms fail closed so a new runner needs explicit review.
    let script = std::fs::read_to_string(root().join("benchmarks/build_and_bench.sh"))
        .expect("the harness must be readable");
    let build = regex::Regex::new(r#"^gcc\s+\S+\s+-o\s+"\$TIMER_BIN"\s+"[^"]+"$"#).unwrap();
    let timed = regex::Regex::new(
        r#"^elapsed=\$\(env .+ BOUND="\$bound" timeout -k [1-9][0-9]* "\$BENCH_TIME_CAP" "\$TIMER_BIN" "\$bin" 2>"[^"]+"\) \|\| \{$"#,
    )
    .unwrap();
    let mut builds = 0;
    let mut calls = 0;
    for line in script.lines().map(str::trim) {
        if line.starts_with('#') || !line.contains("TIMER_BIN") {
            continue;
        }
        if line == r#"TIMER_BIN="$work/timer""# {
            continue;
        }
        if build.is_match(line) {
            builds += 1;
            continue;
        }
        assert!(
            timed.is_match(line) && line.matches("TIMER_BIN").count() == 1,
            "timer reference must run under a positive wall-clock cap: {line}"
        );
        calls += 1;
    }
    assert!(
        builds > 0 && calls > 0,
        "timer build and invocation must both be observed"
    );
}
