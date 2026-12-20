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
    std::fs::write(&input, "node entry [beginprogram][true] { endprogram 0; }").unwrap();
    let off = dir.path().join("off");
    let on = dir.path().join("on");
    std::fs::create_dir(&off).unwrap();
    std::fs::create_dir(&on).unwrap();
    let mut off_cmd = Command::new(env!("CARGO_BIN_EXE_brievc"));
    off_cmd
        .current_dir(root())
        .env("BRIEV_HOME", root())
        .env_remove("BRIEV_PHASE_TIMINGS")
        .arg("build")
        .arg(&input)
        .arg("--llvm")
        .arg("--stdlib-path")
        .arg(root().join("lib"))
        .arg("--out")
        .arg(&off);
    let mut on_cmd = Command::new(env!("CARGO_BIN_EXE_brievc"));
    on_cmd
        .current_dir(root())
        .env("BRIEV_HOME", root())
        .env("BRIEV_PHASE_TIMINGS", "1")
        .arg("build")
        .arg(&input)
        .arg("--llvm")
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
