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
