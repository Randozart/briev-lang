// `brievc test` runner smoke — tier2 phase 3
// (docs/plans/2026-10-14-daily-driver-tier2.md).
//
// Builds a throwaway suite (passing + golden-pinned + failing) and drives
// the subcommand end-to-end. Pins the runner contract: PASS = the entry
// node fired + exit 0 (+ byte-equal stdout when a .golden exists); a
// violated postcondition exits nonzero → FAIL; any failure → runner exit 1.

mod common;

use std::fs;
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
    let suite = common::scratch_root("tier2_link_suite");
    fs::create_dir_all(&suite).unwrap();
    fs::write(
        suite.join("answer.c"),
        "long briev_fixture_answer(void) { return 42; }",
    )
    .unwrap();
    assert!(
        Command::new("clang")
            .current_dir(&suite)
            .args(["-c", "answer.c", "-o", "answer.o"])
            .status()
            .unwrap()
            .success()
    );
    assert!(
        Command::new("ar")
            .current_dir(&suite)
            .args(["rcs", "libbrievfixture.a", "answer.o"])
            .status()
            .unwrap()
            .success()
    );

    fs::write(
        suite.join("linked.bv"),
        format!(
            r#"// RUN: --backend llvm
// ENV: LIBRARY_PATH={}
// EXPECT-STDOUT: 42
frgn briev_fixture_answer() -> Int from #Link<brievfixture>;
let done: Bool = false;
node main [!done][done] {{
    println!(briev_fixture_answer());
    done = true;
    term;
}};
"#,
            suite.display()
        ),
    )
    .unwrap();
    let run = || {
        Command::new(env!("CARGO_BIN_EXE_brievc"))
            .env_remove("LIBRARY_PATH")
            .arg("test")
            .arg(suite.join("linked.bv"))
            .arg("--out")
            .arg(suite.join("out"))
            .output()
            .unwrap()
    };
    let out = run();
    assert!(out.status.success(), "{out:?}");
    let program = suite.join("out/linked/linked");
    let built = fs::metadata(&program).unwrap().modified().unwrap();
    let out = run();
    assert!(out.status.success(), "{out:?}");
    if cfg!(target_os = "linux") && Command::new("ld").arg("--version").output()
        .is_ok_and(|ld| ld.stdout.starts_with(b"GNU ld "))
    {
        assert_eq!(built, fs::metadata(&program).unwrap().modified().unwrap());
    }

    // Replace the archive without touching the fixture or its expectations.
    fs::write(suite.join("answer.c"), "long briev_fixture_answer(void) { return 43; }").unwrap();
    for (tool, args) in [
        ("clang", &["-c", "answer.c", "-o", "answer.o"][..]),
        ("ar", &["rcs", "libbrievfixture.a", "answer.o"][..]),
    ] {
        assert!(Command::new(tool).current_dir(&suite).args(args).status().unwrap().success());
    }
    let out = run();
    assert!(!out.status.success(), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stdout).contains("43"), "{out:?}");
    fs::remove_file(suite.join("libbrievfixture.a")).unwrap();
    let out = run();
    assert!(!out.status.success(), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stdout).contains("build failed"), "{out:?}");
}

#[test]
fn test_runner_fixture_environment_is_local() {
    let suite = common::scratch_root("tier2_env_suite");
    fs::create_dir_all(&suite).unwrap();
    let body = r#"
node main [beginprogram][true] {
    let value: String = get_env!("BRIEV_TEST_VALUE");
    println!("[" + value + "]");
    term;
};
"#;
    fs::write(
        suite.join("a_override.bv"),
        format!(
            "// ENV: BRIEV_TEST_VALUE=old\n\
             // ENV: BRIEV_TEST_VALUE= a=b two words \n\
             // EXPECT-STDOUT: [ a=b two words ]\n{body}"
        ),
    )
    .unwrap();
    fs::write(
        suite.join("b_inherited.bv"),
        format!("// EXPECT-STDOUT: [inherited]\n{body}"),
    )
    .unwrap();
    fs::write(
        suite.join("c_empty.bv"),
        format!("// ENV: BRIEV_TEST_VALUE=\n// EXPECT-STDOUT: []\n{body}"),
    )
    .unwrap();
    fs::write(suite.join("d_invalid.bv"), "\n// ENV: BAD KEY=value\n").unwrap();

    let out = Command::new(env!("CARGO_BIN_EXE_brievc"))
        .env("BRIEV_TEST_VALUE", "inherited")
        .arg("test")
        .arg(&suite)
        .arg("--out")
        .arg(suite.join("out"))
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("PASS a_override"), "{stdout}");
    assert!(stdout.contains("PASS b_inherited"), "{stdout}");
    assert!(stdout.contains("PASS c_empty"), "{stdout}");
    assert!(
        stdout.contains("FAIL d_invalid — line 2: ENV requires"),
        "{stdout}"
    );
    assert!(stdout.contains("3/4 passed"), "{stdout}");
    assert!(!out.status.success());
}

#[test]
fn fixture_timeout_directive_controls_native_runs() {
    let suite = common::scratch_root("tier2_timeout_directives");
    fs::create_dir_all(&suite).unwrap();
    let fixture = suite.join("duplicate.bv");
    fs::write(
        &fixture,
        "// TIMEOUT: 30\n// EXPECT-STDOUT: 42\nprintln!(42);\nendprogram 0;\n",
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_brievc"))
        .arg("test")
        .arg(&fixture)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");

    fs::write(&fixture, "// TIMEOUT: 10\n// TIMEOUT: 2\nendprogram 0;\n").unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_brievc"))
        .arg("test")
        .arg(fixture)
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stdout).contains("line 2: specify TIMEOUT only once"));
}

#[test]
fn native_cache_reuses_code_not_results() {
    let tmp = tempfile::tempdir().unwrap();
    let suite = tmp.path();
    let fixture = suite.join("probe.bv");
    let golden = fixture.with_extension("golden");
    let helper = suite.join("helper.bv");
    let program = suite.join("out/probe/probe");
    fs::write(&helper, "defn answer() [true][term >= 0] -> Int { term 42; };").unwrap();
    let source = r#"import { answer } from "./helper.bv";
node main [beginprogram][true] {
    println!(get_env!("FIXTURE_VALUE"));
    println!(answer());
    term;
};
"#;
    fs::write(&fixture, source).unwrap();
    let run = |value: &str, success: bool| {
        let output = Command::new(env!("CARGO_BIN_EXE_brievc"))
            .arg("test").arg(&fixture).arg("--out").arg(suite.join("out"))
            .env("FIXTURE_VALUE", value).output().unwrap();
        assert_eq!(output.status.success(), success, "{output:?}");
    };
    fs::write(&golden, "cold\n42\n").unwrap();
    run("cold", true);
    let built = fs::metadata(&program).unwrap().modified().unwrap();
    run("warm", false);
    fs::write(&golden, "warm\n42\n").unwrap();
    run("warm", true);
    assert_eq!(built, fs::metadata(&program).unwrap().modified().unwrap());
    fs::write(&helper, "defn answer() [true][term >= 0] -> Int { term 43; };").unwrap();
    fs::write(&golden, "warm\n43\n").unwrap();
    run("warm", true);
    fs::write(&program, b"corrupt").unwrap();
    run("warm", true);
    fs::write(&fixture, source.replace("println!(answer());", "println!(answer() + 1);")).unwrap();
    fs::write(&golden, "warm\n44\n").unwrap();
    run("warm", true);
}
