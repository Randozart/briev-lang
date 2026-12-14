// `brievc test` runner smoke — tier2 phase 3
// (docs/plans/2026-10-14-daily-driver-tier2.md).
//
// Builds a throwaway suite (passing + golden-pinned + failing) and drives
// the subcommand end-to-end. Pins the runner contract: PASS = the entry
// node fired + exit 0 (+ byte-equal stdout when a .golden exists); a
// violated postcondition exits nonzero → FAIL; any failure → runner exit 1.

mod common;

use std::fs;
use std::path::PathBuf;
use std::process::Command;

#[test]
fn test_runner_pass_fail_golden() {
    let brievc = env!("CARGO_BIN_EXE_brievc");
    let suite = common::scratch_root("tier2_test_runner").join("tier2_test_suite");
    let _ = fs::remove_dir_all(&suite);
    fs::create_dir_all(&suite).unwrap();

    // PASS: fires, exits 0, stdout matches the golden.
    fs::write(
        suite.join("ok_two.bv"),
        r#"
let done: Bool = false;
node main [done == false][done == true] {
    println!(1 + 1);
    done = true;
    term;
};
"#,
    )
    .unwrap();
    fs::write(suite.join("ok_two.golden"), "2\n").unwrap();

    // FAIL: the entry fires but violates its postcondition → nonzero exit.
    fs::write(
        suite.join("bad_postcondition.bv"),
        r#"
let done: Bool = false;
node main [done == false][done == true] {
    term;
};
"#,
    )
    .unwrap();

    let out = Command::new(brievc)
        .args(["test", &suite.to_string_lossy()])
        .output()
        .expect("spawn brievc test");
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(stdout.contains("PASS ok_two"), "{stdout}");
    assert!(
        stdout.contains("FAIL bad_postcondition"),
        "the failing test must FAIL: {stdout}"
    );
    assert!(stdout.contains("1/2 passed"), "{stdout}");
    assert!(!out.status.success(), "any failure → non-zero runner exit");

    // A golden mismatch is also a FAIL (fix the program to print 3, keep
    // the golden at 2).
    fs::write(
        suite.join("ok_two.bv"),
        r#"
let done: Bool = false;
node main [done == false][done == true] {
    println!(2 + 1);
    done = true;
    term;
};
"#,
    )
    .unwrap();
    let out = Command::new(brievc)
        .args(["test", &suite.to_string_lossy()])
        .output()
        .expect("spawn brievc test");
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(
        stdout.contains("FAIL ok_two") && stdout.contains("stdout mismatch"),
        "golden mismatch must FAIL: {stdout}"
    );
    assert!(stdout.contains("expected: \"2\\n\""), "{stdout}");
    assert!(stdout.contains("got:      \"3\\n\""), "{stdout}");
    assert!(stdout.contains("0/2 passed"), "{stdout}");
    assert!(
        !out.status.success(),
        "golden mismatch → non-zero runner exit"
    );
}

#[test]
fn test_runner_links_declared_library() {
    // Use a private archive so the fixture cannot pass by finding the symbol
    // in the system runtime or in the compiler's default libraries.
    let suite = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("tier2_link_suite");
    fs::create_dir_all(&suite).unwrap();
    fs::write(
        suite.join("answer.c"),
        "long briev_fixture_answer(void) { return 42; }",
    )
    .unwrap();
    assert!(Command::new("clang")
        .current_dir(&suite)
        .args(["-c", "answer.c", "-o", "answer.o"])
        .status()
        .unwrap()
        .success());
    assert!(Command::new("ar")
        .current_dir(&suite)
        .args(["rcs", "libbrievfixture.a", "answer.o"])
        .status()
        .unwrap()
        .success());

    fs::write(
        suite.join("linked.bv"),
        r#"// EXPECT-STDOUT: 42
frgn briev_fixture_answer() -> Int from #Link<brievfixture>;
let done: Bool = false;
node main [!done][done] {
    println!(briev_fixture_answer());
    done = true;
    term;
};
"#,
    )
    .unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_brievc"))
        .env("LIBRARY_PATH", &suite)
        .arg("test")
        .arg(suite.join("linked.bv"))
        .arg("--out")
        .arg(suite.join("out"))
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}
