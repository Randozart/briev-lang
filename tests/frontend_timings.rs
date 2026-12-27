//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//

use std::path::PathBuf;
use std::process::{Command, Output};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn check(env_timing: bool) -> Output {
    let repo_root = root();
    let stdlib = repo_root.join("lib");
    assert!(
        stdlib.is_absolute(),
        "stdlib path is not absolute: {}",
        stdlib.display()
    );
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_brievc"));
    cmd.current_dir(&repo_root)
        .env("BRIEV_HOME", &repo_root)
        .env_remove("BRIEV_PHASE_TIMINGS")
        .arg("check")
        .arg("tests/tier1/arena_smoke.bv")
        .arg("--stdlib-path")
        .arg(&stdlib);
    if env_timing {
        cmd.env("BRIEV_PHASE_TIMINGS", "1");
    }
    cmd.output().unwrap()
}

#[test]
fn phase_timings_are_opt_in_and_report_numeric_stage_durations() {
    let plain = check(false);
    let timed = check(true);
    assert!(
        plain.status.success(),
        "{}",
        String::from_utf8_lossy(&plain.stderr)
    );
    assert!(
        timed.status.success(),
        "{}",
        String::from_utf8_lossy(&timed.stderr)
    );
    assert_eq!(plain.stdout, timed.stdout);

    let plain_stderr = String::from_utf8_lossy(&plain.stderr);
    assert!(
        !plain_stderr.contains("frontend_timings"),
        "{}",
        plain_stderr
    );

    let timed_stderr = String::from_utf8_lossy(&timed.stderr);
    let lines: Vec<_> = timed_stderr
        .lines()
        .filter(|line| line.starts_with("frontend_timings "))
        .collect();
    assert_eq!(lines.len(), 1, "{}", timed_stderr.as_ref());
    let line = lines[0];
    let mut fields = line.split_whitespace();
    assert_eq!(fields.next(), Some("frontend_timings"));

    let labels = [
        "setup",
        "parse",
        "resolve_imports",
        "resolved_plugins",
        "typing",
    ];
    let mut total = 0u128;
    for label in labels {
        let field = fields
            .next()
            .unwrap_or_else(|| panic!("missing {}: {}", label, line));
        let prefix = format!("{}=", label);
        let value = field
            .strip_prefix(&prefix)
            .unwrap_or_else(|| panic!("unexpected field for {}: {}", label, field));
        let digits = value
            .strip_suffix("us")
            .unwrap_or_else(|| panic!("missing microseconds unit for {}: {}", label, field));
        assert!(!digits.is_empty(), "empty duration for {}: {}", label, line);
        assert!(
            digits.bytes().all(|b| b.is_ascii_digit()),
            "non-numeric duration for {}: {}",
            label,
            field
        );
        total += digits.parse::<u128>().unwrap();
    }
    assert!(fields.next().is_none(), "{}", line);
    assert!(
        total > 0,
        "all reported stage durations were zero: {}",
        line
    );
}

#[test]
fn build_timings_are_gated_and_keep_llvm_output_identical() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("minimal.bv");
    std::fs::write(
        &input,
        "node entry [beginprogram][true] { let x: Int = 0; endprogram (x as Float) as Int; }",
    )
    .unwrap();
    let off = dir.path().join("off");
    let on = dir.path().join("on");
    std::fs::create_dir(&off).unwrap();
    std::fs::create_dir(&on).unwrap();
    let mut off_cmd = Command::new(env!("CARGO_BIN_EXE_brievc"));
    off_cmd
        .current_dir(root())
        .env("BRIEV_HOME", root())
        .env_remove("BRIEV_PHASE_TIMINGS")
        .env_remove("BRIEV_CAST_CENSUS")
        .arg("build")
        .arg(&input)
        .arg("--llvm")
        .arg("--verify-bodies")
        .arg("--stdlib-path")
        .arg(root().join("lib"))
        .arg("--out")
        .arg(&off);
    let mut on_cmd = Command::new(env!("CARGO_BIN_EXE_brievc"));
    on_cmd
        .current_dir(root())
        .env("BRIEV_HOME", root())
        .env("BRIEV_PHASE_TIMINGS", "1")
        .env("BRIEV_CAST_CENSUS", "1")
        .arg("build")
        .arg(&input)
        .arg("--llvm")
        .arg("--verify-bodies")
        .arg("--stdlib-path")
        .arg(root().join("lib"))
        .arg("--out")
        .arg(&on);
    let off_output = off_cmd.output().unwrap();
    let on_output = on_cmd.output().unwrap();
    assert!(
        off_output.status.success(),
        "{}",
        String::from_utf8_lossy(&off_output.stderr)
    );
    assert!(
        on_output.status.success(),
        "{}",
        String::from_utf8_lossy(&on_output.stderr)
    );
    assert_eq!(
        std::fs::read(off.join("minimal.ll")).unwrap(),
        std::fs::read(on.join("minimal.ll")).unwrap()
    );
    let off_stderr = String::from_utf8_lossy(&off_output.stderr);
    let on_stderr = String::from_utf8_lossy(&on_output.stderr);
    check_hir_reports(&off_stderr, &on_stderr);
    check_codegen_report(&off_stderr, &on_stderr);
    for (prefix, field) in [("width_work ", "parsed"), ("owner_work ", "unions")] {
        assert!(!off_stderr.contains(prefix));
        let report = on_stderr
            .lines()
            .find(|line| line.starts_with(prefix))
            .unwrap_or_else(|| panic!("missing {prefix}in {on_stderr}"));
        let count = report
            .split_whitespace()
            .find_map(|part| part.strip_prefix(&format!("{field}=")))
            .expect("measured field")
            .parse::<u64>()
            .unwrap();
        assert!(count > 0, "{report}");
    }
    check_owner_report(&off_stderr, &on_stderr);
    for label in [
        "frontend",
        "verification",
        "allocation",
        "glue/layout",
        "checked_hir",
        "codegen",
        "write/verify",
    ] {
        let prefix = format!("{label}: ");
        assert!(
            !off_stderr.lines().any(|line| line.starts_with(&prefix)),
            "unexpected {label}: {off_stderr}"
        );
        let lines: Vec<_> = on_stderr
            .lines()
            .filter(|line| line.starts_with(&prefix))
            .collect();
        assert_eq!(lines.len(), 1, "expected one {label}: {on_stderr}");
        let us = lines[0]
            .strip_prefix(&prefix)
            .unwrap()
            .strip_suffix(" us")
            .unwrap();
        assert!(
            !us.is_empty() && us.bytes().all(|byte| byte.is_ascii_digit()),
            "{}",
            lines[0]
        );
    }
}

fn intervals(off: &str, on: &str, prefix: &str, names: &[&str]) -> Vec<u128> {
    assert!(!off.contains(prefix));
    let reports: Vec<_> = on
        .lines()
        .filter_map(|line| line.strip_prefix(prefix))
        .collect();
    assert_eq!(reports.len(), 1, "expected one {prefix}report: {on}");
    let fields: Vec<_> = reports[0].split_whitespace().collect();
    assert_eq!(fields.len(), names.len());
    fields
        .iter()
        .zip(names)
        .map(|(field, name)| {
            let (key, duration) = field.split_once('=').unwrap();
            assert_eq!(key, *name);
            duration.strip_suffix("us").unwrap().parse().unwrap()
        })
        .collect()
}

fn check_owner_report(off: &str, on: &str) {
    let prefix = "owner_timings ";
    assert!(!off.contains(prefix));
    let reports: Vec<_> = on
        .lines()
        .filter_map(|line| line.strip_prefix(prefix))
        .collect();
    assert_eq!(reports.len(), 1, "expected one HIR ownership report: {on}");
    let (roots, rest) = reports[0].split_once(' ').unwrap();
    let count: usize = roots.strip_prefix("roots=").unwrap().parse().unwrap();
    assert!(count > 0);
    let stages = intervals(
        off,
        &format!("{prefix}{rest}"),
        prefix,
        &["clone", "build", "solve", "plan", "reduce"],
    );
    assert!(stages.iter().sum::<u128>() > 0);
}

fn check_codegen_report(off: &str, on: &str) {
    let codegen = intervals(
        off,
        on,
        "codegen_timings ",
        &["setup", "analysis", "validation", "backend"],
    );
    let analysis = intervals(
        off,
        on,
        "analysis_timings ",
        &[
            "transitions",
            "dependencies",
            "loops",
            "swan_songs",
            "density",
            "modulo",
            "inlining",
            "batches",
            "lifetime",
            "collections",
            "workers",
            "accelerator",
            "liveness",
            "boundary",
            "reclamation",
            "overwrite",
            "escapes",
            "releases",
            "facts",
            "allocation-lifetime",
            "range-guards",
            "loop-descriptors",
            "destinations",
            "parallel",
            "tail",
            "finalize",
        ],
    );
    let measured = analysis.iter().sum::<u128>();
    assert!(
        measured > 0 && measured <= codegen[1],
        "shared analysis {measured} us outside {codegen:?}"
    );
    let total = codegen.iter().sum::<u128>();
    let outer: u128 = on
        .lines()
        .find_map(|line| line.strip_prefix("codegen: "))
        .unwrap()
        .strip_suffix(" us")
        .unwrap()
        .parse()
        .unwrap();
    assert!(
        total > 0 && total <= outer,
        "substeps {total} us, codegen {outer} us"
    );
}

fn check_hir_reports(off: &str, on: &str) {
    assert!(!off.contains("hir_timings ") && !off.contains("checked_casts "));
    for phase in ["proof", "final"] {
        let prefix = format!("hir_timings {phase}_lower=");
        let line = on
            .lines()
            .find(|line| line.starts_with(&prefix))
            .expect("missing HIR timings");
        let fields: Vec<_> = line.split_whitespace().skip(1).collect();
        assert_eq!(fields.len(), 4);
        for (field, stage) in fields
            .iter()
            .zip(["lower", "annotate", "verify", "verify_typed"])
        {
            let prefix = format!("{phase}_{stage}=");
            field
                .strip_prefix(&prefix)
                .unwrap()
                .strip_suffix("us")
                .unwrap()
                .parse::<u128>()
                .unwrap();
        }
    }
    let reports: Vec<_> = on
        .lines()
        .filter(|l| l.starts_with("checked_casts "))
        .collect();
    assert_eq!(reports.len(), 1);
    let counts: std::collections::HashMap<_, _> = reports[0]
        .split_whitespace()
        .skip(1)
        .map(|field| {
            let (key, value) = field.split_once('=').unwrap();
            (key, value.parse::<usize>().unwrap())
        })
        .collect();
    assert!(counts["routed"] >= 2, "{reports:?}");
    assert_eq!(
        counts["total"],
        counts["unresolved"] + counts["missing"] + counts["empty"] + counts["routed"]
    );
}

fn advisory_lines(output: &Output) -> Vec<String> {
    String::from_utf8_lossy(&output.stderr)
        .lines()
        .filter(|line| line.contains("(advisory)"))
        .map(str::to_owned)
        .collect()
}

fn check_with_hir_emit(input: &std::path::Path, hir_emit: &str) -> Output {
    let repo_root = root();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_brievc"));
    cmd.current_dir(&repo_root)
        .env("BRIEV_HOME", &repo_root)
        .env("BRIEV_HIR_EMIT", hir_emit)
        .env_remove("BRIEV_PHASE_TIMINGS")
        .env_remove("BRIEV_CAST_CENSUS")
        .arg("check")
        .arg(input)
        .arg("--stdlib-path")
        .arg(repo_root.join("lib"));
    cmd.output().unwrap()
}

fn build_with_hir_emit(input: &std::path::Path, out: &std::path::Path, hir_emit: &str) -> Output {
    let repo_root = root();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_brievc"));
    cmd.current_dir(&repo_root)
        .env("BRIEV_HOME", &repo_root)
        .env("BRIEV_HIR_EMIT", hir_emit)
        .env_remove("BRIEV_PHASE_TIMINGS")
        .env_remove("BRIEV_CAST_CENSUS")
        .arg("build")
        .arg(input)
        .arg("--llvm")
        .arg("--verify-bodies")
        .arg("--stdlib-path")
        .arg(repo_root.join("lib"))
        .arg("--out")
        .arg(out);
    cmd.output().unwrap()
}

#[test]
fn advisories_match_with_hir_emit_on_and_off_for_check_and_build() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("advisory.bv");
    std::fs::write(
        &input,
        "node BadEntry [beginprogram][true] { let x: Int = 0; endprogram (x as Float) as Int; }",
    )
    .unwrap();

    let check_off = check_with_hir_emit(&input, "0");
    let check_on = check_with_hir_emit(&input, "1");
    assert!(
        check_off.status.success(),
        "{}",
        String::from_utf8_lossy(&check_off.stderr)
    );
    assert!(
        check_on.status.success(),
        "{}",
        String::from_utf8_lossy(&check_on.stderr)
    );
    let check_off_advisories = advisory_lines(&check_off);
    assert!(
        !check_off_advisories.is_empty(),
        "fixture produced no check advisories: {}",
        String::from_utf8_lossy(&check_off.stderr)
    );
    assert_eq!(check_off_advisories, advisory_lines(&check_on));

    let off_dir = dir.path().join("build_off");
    let on_dir = dir.path().join("build_on");
    std::fs::create_dir(&off_dir).unwrap();
    std::fs::create_dir(&on_dir).unwrap();
    let build_off = build_with_hir_emit(&input, &off_dir, "0");
    let build_on = build_with_hir_emit(&input, &on_dir, "1");
    assert!(
        build_off.status.success(),
        "{}",
        String::from_utf8_lossy(&build_off.stderr)
    );
    assert!(
        build_on.status.success(),
        "{}",
        String::from_utf8_lossy(&build_on.stderr)
    );
    let build_off_advisories = advisory_lines(&build_off);
    assert!(
        !build_off_advisories.is_empty(),
        "fixture produced no build advisories: {}",
        String::from_utf8_lossy(&build_off.stderr)
    );
    assert_eq!(build_off_advisories, advisory_lines(&build_on));
}

fn fragment_work(statement: &str, mode: &str) -> (u64, u64) {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("fragments.bv");
    let source = format!(
        "defn step(x: Int) -> Int {{ term x + 1; }}
         node start [beginprogram][true] {{
             let x: Int = get_env_int!(\"BOUND\");
             let xs: List<Int> = [];
             {}
             Print#(x); Print#(xs.Count#()); endprogram 0;
         }}",
        statement.repeat(16)
    );
    std::fs::write(&input, source).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_brievc"))
        .current_dir(root())
        .env("BRIEV_HOME", root())
        .env("BRIEV_PHASE_TIMINGS", "1")
        .env("BRIEV_HIR_EMIT", mode)
        .arg("build")
        .arg(input)
        .args(["--llvm", "--out"])
        .arg(dir.path())
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    let report = stderr
        .lines()
        .find(|line| line.starts_with("width_work "))
        .unwrap();
    let field = |key: &str| {
        report
            .split_whitespace()
            .find_map(|p| p.strip_prefix(key))
            .unwrap()
            .parse::<u64>()
            .unwrap()
    };
    let ir = std::fs::read_to_string(dir.path().join("fragments.ll")).unwrap();
    assert_eq!(field("output="), ir.len() as u64);
    assert!(ir.matches("call i64 @step(").count() >= 16, "missing calls");
    assert!(field("definitions=") > 0 && field("parsed=") > 0);
    (field("parsed="), field("output="))
}

// 2026-12-27: each scratch emission used to rewind the module scanner.
// Allow one extra pass for temporary IR. A replay per statement exceeds it.
#[test]
fn inserting_call_results_does_not_replay_the_module() {
    for mode in ["0", "1"] {
        let (parsed, bytes) = fragment_work("xs <- step(x);\n", mode);
        assert!(
            parsed <= 2 * bytes,
            "mode={mode} parsed={parsed} bytes={bytes}"
        );
    }
}

#[test]
fn probing_match_arms_does_not_replay_the_module() {
    for mode in ["0", "1"] {
        let (parsed, bytes) = fragment_work("x = match x { 0 => step(x), _ => step(x) };\n", mode);
        assert!(
            parsed <= 2 * bytes,
            "mode={mode} parsed={parsed} bytes={bytes}"
        );
    }
}

#[test]
fn fresh_view_helpers_do_not_rescan_prior_functions() {
    let dir = tempfile::tempdir().unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_brievc"))
        .current_dir(root())
        .env("BRIEV_HOME", root())
        .env("BRIEV_PHASE_TIMINGS", "1")
        .args([
            "build",
            "tests/fixtures/list_multi_each_wasm.rbv",
            "--split",
            "--out",
        ])
        .arg(dir.path())
        .output()
        .unwrap();
    let diagnostics = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{diagnostics}");
    let ir = std::fs::read_to_string(dir.path().join("list_multi_each_wasm.ll")).unwrap();
    assert!(ir.matches("define i32 @__view_items_").count() >= 2);
    let parsed = diagnostics
        .lines()
        .filter(|l| l.starts_with("width_work "))
        .flat_map(str::split_whitespace)
        .find_map(|s| s.strip_prefix("parsed="))
        .unwrap()
        .parse::<usize>()
        .unwrap();
    assert!(
        parsed > 0 && parsed <= 2 * ir.len(),
        "parsed={parsed} bytes={}",
        ir.len()
    );
}
