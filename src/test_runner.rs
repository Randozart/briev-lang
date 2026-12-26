// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception

// `brievc test` — the Briev-level test runner (tier2 phase 3,
// docs/plans/2026-10-14-daily-driver-tier2.md).
//
// Each runnable `*.bv` file is built with `brievc build`, which resolves
// its native link inputs, and the resulting executable is run.
// PASS = exit 0, plus a byte-equal stdout match when a sibling `<name>.golden`
// file exists (the daily_use_smoke golden convention, generalized).
//
// v2 (2026-11-09, verification program P2): comment directives add
// compile-fail tests and per-test options without new language surface:
//
//   // RUN: --backend llvm --optimize-budget 0   extra build arguments
//   // EXPECT-ERROR: <substring>                 build MUST fail; every
//                                               listed substring must appear
//   // EXPECT-STDOUT: <text>                     inline stdout pin (one line
//                                               per directive, newline-joined)
//   // EXPECT-EXIT: <n>                         expected exit code (default 0)
//   // TIMEOUT: <seconds>                     native build and run deadline
//   // ENV: KEY=VALUE                          child environment override
//
// A compile-fail test never links/runs and cannot also pin stdout.
// ENV values are literal text after the first '=' (including spaces). The
// last assignment to a key wins. Only the native program and builds with an
// explicit RUN directive receive these overrides. Other keys stay inherited.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

pub struct TestOutcome {
    pub name: String,
    pub passed: bool,
    pub detail: String,
    /// SPEC §8.11 test-block counts for this file (0 when it has no blocks).
    pub tests_run: usize,
    pub tests_failed: usize,
}

impl TestOutcome {
    fn new(name: String, passed: bool, detail: String) -> Self {
        TestOutcome {
            name,
            passed,
            detail,
            tests_run: 0,
            tests_failed: 0,
        }
    }
}

struct BuildOutcome {
    success: bool,
    output: String,
}

fn spawn_build(
    exe: &Path,
    bv: &Path,
    scratch: &Path,
    dirs: &Directives,
    deadline: Option<Deadline>,
) -> Result<BuildOutcome, String> {
    let mut cmd = Command::new(exe);
    cmd.arg("build").arg(bv).arg("--out").arg(scratch);
    if !dirs.expect_errors.is_empty() {
        // Only compiler diagnostics may satisfy EXPECT-ERROR.
        cmd.arg("--llvm");
    }
    // A runnable fixture needs an executable even if its RUN line requests
    // LLVM output. The native build also leaves the .ll file in scratch.
    if let Some(args) = &dirs.run_args {
        cmd.args(args.iter().filter(|arg| *arg != "--llvm"))
            .envs(&dirs.env);
    }
    if dirs.trace_reactor {
        cmd.arg("--trace-reactor");
    }
    if let Some(ms) = dirs.reactor_stall_ms {
        cmd.arg(format!("--reactor-stall-ms={ms}"));
    }
    if dirs.reactor_stall_abort {
        cmd.arg("--reactor-stall-abort");
    }
    let cache = if dirs.expect_errors.is_empty() {
        crate::test_cache::Cache::new(&cmd, scratch, bv)
    } else {
        None
    };
    if let Some(cache) = &cache {
        if cache.hit() {
            return Ok(BuildOutcome {
                success: true,
                output: String::new(),
            });
        }
        cmd.env(crate::test_cache::REQUEST, scratch);
    }
    if scratch.try_exists().map_err(|e| e.to_string())? {
        std::fs::remove_dir_all(scratch).map_err(|e| format!("scratch dir: {e}"))?;
    }
    std::fs::create_dir_all(scratch).map_err(|e| format!("scratch dir: {e}"))?;
    let out = fixture_output(&mut cmd, scratch, "build", deadline)?;
    if out.status.success()
        && let Some(cache) = cache
    {
        cache.publish();
    }
    let mut output = String::from_utf8_lossy(&out.stdout).into_owned();
    output.push_str(&String::from_utf8_lossy(&out.stderr));
    Ok(BuildOutcome {
        success: out.status.success(),
        output,
    })
}

#[derive(Default)]
struct Directives {
    run_args: Option<Vec<String>>,
    expect_errors: Vec<String>,
    expect_stdout: Option<String>,
    expect_exit: i32,
    env: BTreeMap<String, String>,
    timeout: Option<Duration>,
    /// #278 CLI-only diagnostics applied to every fixture in this run.
    trace_reactor: bool,
    reactor_stall_ms: Option<u64>,
    reactor_stall_abort: bool,
}

fn parse_directives(src: &str) -> Result<Directives, String> {
    let mut d = Directives::default();
    let mut stdout = String::new();
    for (index, line) in src.lines().enumerate() {
        apply_directive(line, &mut d, &mut stdout)
            .map_err(|error| format!("line {}: {error}", index + 1))?;
    }
    if !stdout.is_empty() {
        d.expect_stdout = Some(stdout);
    }
    Ok(d)
}

fn apply_directive(
    line: &str,
    d: &mut Directives,
    stdout: &mut String,
) -> Result<(), &'static str> {
    // Handle ENV before trimming so the value may end in whitespace.
    if let Some(assignment) = line
        .trim_start()
        .strip_prefix("//")
        .and_then(|comment| comment.trim_start().strip_prefix("ENV:"))
    {
        return apply_env(assignment.trim_start(), &mut d.env);
    }
    let Some(rest) = line.trim().strip_prefix("//") else {
        return Ok(());
    };
    let rest = rest.trim();
    if let Some(seconds) = rest.strip_prefix("TIMEOUT:") {
        if d.timeout.is_some() {
            return Err("specify TIMEOUT only once");
        }
        let seconds = seconds
            .trim()
            .parse::<u64>()
            .ok()
            .filter(|&value| value > 0 && value <= u32::MAX.into())
            .ok_or("TIMEOUT requires a positive whole number of seconds (at most 4294967295)")?;
        d.timeout = Some(Duration::from_secs(seconds));
        return Ok(());
    }
    if let Some(args) = rest.strip_prefix("RUN:") {
        d.run_args
            .get_or_insert_with(Vec::new)
            .extend(args.split_whitespace().map(str::to_string));
        return Ok(());
    }
    if let Some(needle) = rest.strip_prefix("EXPECT-ERROR:") {
        d.expect_errors.push(needle.trim().to_string());
        return Ok(());
    }
    if let Some(text) = rest.strip_prefix("EXPECT-STDOUT:") {
        stdout.push_str(text.trim_start());
        stdout.push('\n');
        return Ok(());
    }
    if let Some(code) = rest.strip_prefix("EXPECT-EXIT:") {
        if let Ok(code) = code.trim().parse() {
            d.expect_exit = code;
        }
    }
    Ok(())
}

fn apply_env(assignment: &str, env: &mut BTreeMap<String, String>) -> Result<(), &'static str> {
    let (key, value) = assignment.split_once('=').ok_or("ENV requires KEY=VALUE")?;
    if key.is_empty() || key.chars().any(char::is_whitespace) || assignment.contains('\0') {
        return Err("ENV requires a nonempty key without whitespace and no NUL bytes");
    }
    env.insert(key.to_owned(), value.to_owned());
    Ok(())
}

#[derive(Clone, Copy)]
struct Deadline {
    started: Instant,
    limit: Duration,
}

fn fixture_output(
    command: &mut Command,
    scratch: &Path,
    phase: &str,
    deadline: Option<Deadline>,
) -> Result<Output, String> {
    let output = match deadline {
        Some(deadline) => timed_output(command, scratch, phase, deadline),
        None => command.output().map_err(|error| error.to_string()),
    };
    output.map_err(|error| format!("{phase}: {error}"))
}

fn timed_output(
    command: &mut Command,
    scratch: &Path,
    phase: &str,
    deadline: Deadline,
) -> Result<Output, String> {
    let stdout = scratch.join(format!(".{phase}.stdout"));
    let stderr = scratch.join(format!(".{phase}.stderr"));
    let setup_error = |error: std::io::Error| error.to_string();
    command
        .stdin(Stdio::null())
        .stdout(File::create(&stdout).map_err(setup_error)?)
        .stderr(File::create(&stderr).map_err(setup_error)?);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    if deadline.started.elapsed() >= deadline.limit {
        return Err(timeout_detail(deadline, &stdout, &stderr));
    }
    let mut child = command.spawn().map_err(setup_error)?;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {}
            Err(error) => {
                terminate_fixture(&mut child);
                return Err(error.to_string());
            }
        }
        let remaining = deadline.limit.saturating_sub(deadline.started.elapsed());
        if remaining.is_zero() {
            terminate_fixture(&mut child);
            return Err(timeout_detail(deadline, &stdout, &stderr));
        }
        std::thread::sleep(remaining.min(Duration::from_millis(10)));
    };
    Ok(Output {
        status,
        stdout: std::fs::read(stdout).map_err(setup_error)?,
        stderr: std::fs::read(stderr).map_err(setup_error)?,
    })
}

fn terminate_fixture(child: &mut std::process::Child) {
    #[cfg(unix)]
    {
        // process_group(0) makes the child PID the group ID. Signal its
        // linker or other descendants before reaping the child.
        let group = -(child.id() as libc::pid_t);
        // SAFETY: kill takes integer arguments. The group is ours and the
        // child has not been reaped.
        unsafe { libc::kill(group, libc::SIGKILL) };
    }
    let _ = child.kill();
    let _ = child.wait();
}

fn timeout_detail(deadline: Deadline, stdout: &Path, stderr: &Path) -> String {
    format!(
        "timed out after {:.2}s (TIMEOUT: {}s)\nstdout tail:\n{}\nstderr tail:\n{}",
        deadline.started.elapsed().as_secs_f64(),
        deadline.limit.as_secs(),
        output_tail(stdout),
        output_tail(stderr),
    )
}

fn output_tail(path: &Path) -> String {
    const MAX_TAIL: u64 = 4096;
    let read = || -> std::io::Result<String> {
        let mut file = File::open(path)?;
        let len = file.metadata()?.len();
        file.seek(SeekFrom::Start(len.saturating_sub(MAX_TAIL)))?;
        let mut tail = Vec::new();
        file.take(MAX_TAIL).read_to_end(&mut tail)?;
        Ok(String::from_utf8_lossy(&tail).into_owned())
    };
    read().unwrap_or_else(|error| format!("output unavailable: {error}"))
}

fn run_executable(
    scratch: &Path,
    name: &str,
    dirs: &Directives,
    deadline: Option<Deadline>,
) -> Result<(String, i32), String> {
    let mut command = Command::new(scratch.join(name));
    command.envs(&dirs.env);
    let run = fixture_output(&mut command, scratch, "run", deadline)?;
    let trace_requested = dirs.trace_reactor
        || dirs.reactor_stall_ms.is_some()
        || dirs.run_args.as_ref().is_some_and(|args| {
            args.iter().any(|arg| {
                arg == "--trace-reactor"
                    || arg == "--reactor-stall-abort"
                    || arg.starts_with("--reactor-stall-ms")
            })
        });
    if trace_requested {
        // The fixture's trace/stall diagnostics are requested by the caller;
        // stderr is not part of a stdout golden, so forward it verbatim.
        eprint!("{}", String::from_utf8_lossy(&run.stderr));
    }
    Ok((
        String::from_utf8_lossy(&run.stdout).into_owned(),
        run.status.code().unwrap_or(-1),
    ))
}

/// 2026-12-26 (blood-adoption P4): `--regress FILE` — every `b1v_…` token in
/// the file (one per line; blank and `#` lines skipped) must still reproduce
/// its recorded seeded failure against this source file. Any non-reproducing
/// entry fails the run with that entry's reason (the test changed or the
/// failure is non-deterministic).
fn run_regress_file(bv: &Path, src: &str, file: &Path) -> TestOutcome {
    let name = bv
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| bv.to_string_lossy().into_owned());
    let text = match std::fs::read_to_string(file) {
        Ok(t) => t,
        Err(e) => return TestOutcome::new(name, false, format!("read --regress file: {e}")),
    };
    let tokens: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .collect();
    if tokens.is_empty() {
        return TestOutcome::new(
            name,
            false,
            "the --regress file holds no b1v_… tokens — add the kept tokens, one per line".into(),
        );
    }
    let mut failures = Vec::new();
    for (i, token) in tokens.iter().enumerate() {
        match briev_compiler::test_engine::replay_token(&bv.to_string_lossy(), src, token) {
            Ok(()) => println!("REGRESS token ok (line {})", i + 1),
            Err(err) => failures.push(format!("line {}: {err}", i + 1)),
        }
    }
    if failures.is_empty() {
        return TestOutcome {
            tests_run: tokens.len(),
            tests_failed: 0,
            name,
            passed: true,
            detail: String::new(),
        };
    }
    let failed = failures.len();
    TestOutcome {
        tests_run: tokens.len(),
        tests_failed: failed,
        name,
        passed: false,
        detail: failures.join("\n"),
    }
}

fn run_one(exe: &Path, bv: &Path, root: &Path, args: &TestArgs) -> TestOutcome {
    let name = bv
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| bv.to_string_lossy().into_owned());
    let scratch = root.join(&name);
    let source_and_directives = std::fs::read_to_string(bv)
        .map_err(|e| format!("read: {e}"))
        .and_then(|src| parse_directives(&src).map(|dirs| (src, dirs)));
    let (src, mut dirs) = match source_and_directives {
        Ok(fixture) => fixture,
        Err(e) => return TestOutcome::new(name, false, e),
    };
    dirs.trace_reactor = args.trace_reactor;
    dirs.reactor_stall_ms = args.reactor_stall_ms;
    dirs.reactor_stall_abort = args.reactor_stall_abort;

    // ── SPEC §8.11 test blocks (reference interpreter) ────────────────
    if let Some(regress) = &args.regress {
        return run_regress_file(&bv, &src, regress);
    }
    if briev_compiler::test_engine::source_has_tests(&src) {
        // 2026-12-26 (blood-adoption P4): `--seed` and `--replay` thread
        // through TestOptions; a replay runs only the recorded block.
        let opts = briev_compiler::test_engine::TestOptions {
            seed: args.seed,
            replay: args.replay.clone(),
        };
        let run = match briev_compiler::test_engine::run_tests_with(
            &bv.to_string_lossy(),
            &src,
            args.domain.as_deref(),
            &opts,
        ) {
            Ok(Some(run)) => run,
            Ok(None) => {
                if args.tests_only {
                    return TestOutcome::new(name, true, "no test blocks".to_string());
                }
                return run_program_file(exe, bv, name, &dirs, &scratch);
            }
            Err(e) => return TestOutcome::new(name, false, format!("test compile failed:\n{e}")),
        };
        if run.reports.is_empty() {
            return TestOutcome::new(
                name,
                false,
                format!(
                    "no test blocks in domain '{}'; available domains: {}",
                    args.domain.as_deref().unwrap_or(""),
                    run.domains.join(", ")
                ),
            );
        }
        if args.list_tests {
            for report in &run.reports {
                println!("{}", report.label);
            }
            return TestOutcome::new(name, true, String::new());
        }
        let tests_run = run.reports.len();
        let tests_failed = run.reports.iter().filter(|r| !r.passed).count();
        let mut failures = Vec::new();
        for report in &run.reports {
            if report.passed {
                println!("TEST {} PASS", report.label);
            } else {
                println!("TEST {} FAIL — {}", report.label, report.detail);
                if let Some(token) = &report.replay_token {
                    // 2026-12-26 (blood-adoption P4): the token to keep as a
                    // regression entry (`--regress FILE`) is printed once.
                    println!("  keep as regression: {token}");
                }
                failures.push(format!("{}: {}", report.label, report.detail));
            }
        }
        if !failures.is_empty() {
            return TestOutcome {
                tests_run,
                tests_failed,
                name,
                passed: false,
                detail: failures.join("\n"),
            };
        }
        if args.tests_only {
            return TestOutcome {
                tests_run,
                tests_failed,
                name,
                passed: true,
                detail: String::new(),
            };
        }
        let mut outcome = run_program_file(exe, bv, name, &dirs, &scratch);
        outcome.tests_run = tests_run;
        outcome.tests_failed = tests_failed;
        return outcome;
    } else if args.tests_only {
        return TestOutcome::new(name, true, "no test blocks".to_string());
    }

    run_program_file(exe, bv, name, &dirs, &scratch)
}

/// Build + link + run the file as a program (the pre-test-block path).
fn run_program_file(
    exe: &Path,
    bv: &Path,
    name: String,
    dirs: &Directives,
    scratch: &Path,
) -> TestOutcome {
    // Serialize lookup, replacement and execution, including same-stem fixtures.
    let lock = File::options()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(scratch.with_file_name(format!(".{name}.lock")))
        .and_then(|file| {
            file.lock()?;
            Ok(file)
        });
    let _guard = match lock {
        Ok(file) => file,
        Err(e) => return TestOutcome::new(name, false, format!("fixture lock: {e}")),
    };
    let deadline = dirs.timeout.map(|limit| Deadline {
        started: Instant::now(),
        limit,
    });
    let build = match spawn_build(exe, bv, scratch, dirs, deadline) {
        Ok(b) => b,
        Err(e) => return TestOutcome::new(name, false, e),
    };
    if !dirs.expect_errors.is_empty() {
        return check_compile_fail(name, dirs, &build);
    }
    if !build.success {
        return TestOutcome::new(name, false, format!("build failed:\n{}", build.output));
    }
    run_program(name, bv, dirs, scratch, deadline)
}

/// A compile-fail case: the build must fail and every expected substring must
/// appear in the combined compiler output.
fn check_compile_fail(name: String, dirs: &Directives, build: &BuildOutcome) -> TestOutcome {
    if build.success {
        return TestOutcome::new(
            name,
            false,
            "expected a compile failure, but the build succeeded".to_string(),
        );
    }
    let missing: Vec<&String> = dirs
        .expect_errors
        .iter()
        .filter(|needle| !build.output.contains(needle.as_str()))
        .collect();
    if !missing.is_empty() {
        return TestOutcome::new(
            name,
            false,
            format!(
                "missing expected diagnostic(s) {missing:?}; compiler output:\n{}",
                build.output.trim()
            ),
        );
    }
    TestOutcome::new(name, true, String::new())
}

/// A run-pass case: run the executable and check exit code and stdout (inline
/// directive or sibling `.golden`).
fn run_program(
    name: String,
    bv: &Path,
    dirs: &Directives,
    scratch: &Path,
    deadline: Option<Deadline>,
) -> TestOutcome {
    let (stdout, code) = match run_executable(scratch, &name, dirs, deadline) {
        Ok(r) => r,
        Err(e) => return TestOutcome::new(name, false, e),
    };
    if code != dirs.expect_exit {
        return TestOutcome::new(
            name,
            false,
            format!("exit code {code} (expected {})", dirs.expect_exit),
        );
    }
    let golden_path = bv.with_extension("golden");
    let expected = match &dirs.expect_stdout {
        Some(inline) => {
            if golden_path.exists() {
                return TestOutcome::new(
                    name,
                    false,
                    "both EXPECT-STDOUT and a .golden file are present; pick one".to_string(),
                );
            }
            inline.clone()
        }
        None if golden_path.exists() => match std::fs::read_to_string(&golden_path) {
            Ok(text) => text,
            Err(e) => return TestOutcome::new(name, false, format!("golden read: {e}")),
        },
        None => return TestOutcome::new(name, true, String::new()),
    };
    if stdout != expected {
        return TestOutcome::new(
            name,
            false,
            format!("stdout mismatch:\n  expected: {expected:?}\n  got:      {stdout:?}"),
        );
    }
    TestOutcome::new(name, true, String::new())
}

struct TestArgs {
    target: PathBuf,
    out_dir: PathBuf,
    /// 2026-11-10 (SPEC §8.11): run only `test` blocks (skip the file-as-
    /// program check).
    tests_only: bool,
    /// Print `domain#n` labels and run nothing else.
    list_tests: bool,
    /// Exact domain filter.
    domain: Option<String>,
    /// 2026-12-26 (blood-adoption P4): base seed for seeded `(seed: Int)`
    /// test blocks (default 0).
    seed: u64,
    /// 2026-12-26 (blood-adoption P4): replay one recorded seeded failure
    /// from its `b1v_…` token instead of running the blocks.
    replay: Option<String>,
    /// 2026-12-26 (blood-adoption P4): a file of `b1v_…` tokens (one per
    /// line, `#` comments allowed) — every entry must reproduce.
    regress: Option<PathBuf>,
    /// #278: compile-time native reactor diagnostics for this test run.
    trace_reactor: bool,
    reactor_stall_ms: Option<u64>,
    reactor_stall_abort: bool,
}

fn parse_test_args(args: &[String]) -> Result<TestArgs, String> {
    let mut target: Option<PathBuf> = None;
    let mut out_dir = PathBuf::from("target/briev_test");
    let mut tests_only = false;
    let mut list_tests = false;
    let mut domain = None;
    let mut seed = 0u64;
    let mut replay = None;
    let mut regress = None;
    let mut trace_reactor = false;
    let mut reactor_stall_ms = None;
    let mut reactor_stall_abort = false;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--out" => {
                out_dir = PathBuf::from(it.next().ok_or("--out needs a directory argument")?);
            }
            "--tests-only" => tests_only = true,
            "--list-tests" => list_tests = true,
            "--trace-reactor" => trace_reactor = true,
            "--reactor-stall-abort" => reactor_stall_abort = true,
            "--reactor-stall-ms" => {
                let raw = it
                    .next()
                    .ok_or("--reactor-stall-ms needs a positive millisecond value")?;
                reactor_stall_ms = Some(parse_stall_ms(raw)?);
            }
            a if a.starts_with("--reactor-stall-ms=") => {
                reactor_stall_ms = Some(parse_stall_ms(&a["--reactor-stall-ms=".len()..])?);
            }
            "--domain" => {
                domain = Some(it.next().ok_or("--domain needs a name")?.clone());
            }
            "--seed" => {
                let raw = it.next().ok_or("--seed needs a non-negative integer")?;
                seed = raw.parse().map_err(|_| {
                    format!("invalid --seed value '{raw}': pass an integer 0..2^64")
                })?;
            }
            "--replay" => {
                replay = Some(it.next().ok_or("--replay needs a b1v_… token")?.clone());
            }
            "--regress" => {
                regress = Some(PathBuf::from(
                    it.next().ok_or("--regress needs a file of b1v_… tokens")?,
                ));
            }
            other if target.is_none() => target = Some(PathBuf::from(other)),
            other => return Err(format!("unexpected argument '{other}'")),
        }
    }
    let target = target
        .ok_or("specify a test file or a directory of *.bv tests — e.g. `brievc test tests/`")?;
    if reactor_stall_abort && reactor_stall_ms.is_none() {
        return Err("--reactor-stall-abort requires --reactor-stall-ms=N".into());
    }
    Ok(TestArgs {
        target,
        out_dir,
        tests_only,
        list_tests,
        domain,
        seed,
        replay,
        regress,
        trace_reactor,
        reactor_stall_ms,
        reactor_stall_abort,
    })
}

fn parse_stall_ms(raw: &str) -> Result<u64, String> {
    let ms: u64 = raw
        .parse()
        .map_err(|_| format!("invalid --reactor-stall-ms value: '{raw}'"))?;
    if ms == 0 {
        return Err("--reactor-stall-ms must be a positive whole number of milliseconds".into());
    }
    Ok(ms)
}

fn collect_test_files(target: &Path) -> Result<Vec<PathBuf>, String> {
    if target.is_file() {
        return Ok(vec![target.to_path_buf()]);
    }
    if !target.is_dir() {
        return Err(format!("{} does not exist", target.display()));
    }
    let mut entries: Vec<PathBuf> = std::fs::read_dir(target)
        .map_err(|e| format!("read dir {}: {e}", target.display()))?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| {
            p.extension().map(|x| x == "bv").unwrap_or(false)
                && !p
                    .file_name()
                    .map(|n| n.to_string_lossy().starts_with('.'))
                    .unwrap_or(false)
        })
        .collect();
    entries.sort();
    Ok(entries)
}

/// `brievc test <file.bv | dir> [--out <dir>]`. Returns the process exit
/// code (0 = all passed).
pub fn run_test_mode(args: &[String]) -> Result<(), String> {
    // 2026-11-20 (issue #149): `brievc test` compiles each fixture, so it is
    // an acceptance entry too — it must see the same contract policy as
    // `check` and the conformance sweep, or a handful of fixtures become a
    // deny-free oasis that hides a real failure until CI.
    briev_compiler::pipeline::install_contract_gate_from_config();
    let parsed = parse_test_args(args)?;
    let target = parsed.target.clone();
    let out_dir = parsed.out_dir.clone();
    let exe = std::env::current_exe().map_err(|e| format!("current_exe: {e}"))?;
    let files = collect_test_files(&target)?;
    if files.is_empty() {
        return Err(format!("no *.bv tests under {}", target.display()));
    }

    std::fs::create_dir_all(&out_dir).map_err(|e| format!("out dir: {e}"))?;
    let mut failed = 0usize;
    let mut tests_run = 0usize;
    let mut tests_failed = 0usize;
    for bv in &files {
        let outcome = run_one(&exe, bv, &out_dir, &parsed);
        tests_run += outcome.tests_run;
        tests_failed += outcome.tests_failed;
        if outcome.passed {
            println!("PASS {}", outcome.name);
        } else {
            failed += 1;
            println!("FAIL {} — {}", outcome.name, outcome.detail);
        }
    }
    if tests_run > 0 {
        println!(
            "{}/{} tests passed; {}/{} files passed",
            tests_run - tests_failed,
            tests_run,
            files.len() - failed,
            files.len()
        );
    } else {
        println!("{}/{} passed", files.len() - failed, files.len());
    }
    if failed > 0 {
        Err(format!("{failed} file(s) failed ({tests_failed} test(s))"))
    } else {
        Ok(())
    }
}

#[cfg(all(test, unix))]
mod timeout_tests {
    use super::*;

    #[test]
    fn expired_fixture_reports_the_phase_and_both_output_tails() {
        let scratch = tempfile::tempdir().unwrap();
        let mut command = Command::new("sh");
        command.args(["-c", "printf started; printf progress >&2; sleep 15 & wait"]);
        let deadline = Deadline {
            started: Instant::now(),
            limit: Duration::from_secs(1),
        };
        let error =
            fixture_output(&mut command, scratch.path(), "build", Some(deadline)).unwrap_err();
        assert!(error.starts_with("build: timed out"), "{error}");
        assert!(error.contains("stdout tail:\nstarted"), "{error}");
        assert!(error.contains("stderr tail:\nprogress"), "{error}");
        assert!(deadline.started.elapsed() < Duration::from_secs(5));
    }
}
