// CLI argv E2E + interpreter parity — Increment 2 of
// docs/plans/2026-10-12-daily-driver-quick-wins.md.
//
// Compiled surface: build+link+run with known argv, golden stdout. The
// entry-plugin surface (`entry!`/`args!`) and the `Argc#`/`Args#` intrinsics
// (lib/std/cli.bv walkers) must agree on the same process argv.
//
// Interpreter surface: `Argc#()` is the materialized `std::env::args()`
// length (interpreter/intrinsics.rs) — the exit value must equal the test
// process's own argc (Rule 5: the interpreter is the reference the backend
// reproduces; here both engines read the same OS argv).

use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::Command;

const PROJECT_ROOT: &str = env!("CARGO_MANIFEST_DIR");

/// Build + link the given source (written to a scratch .bv) and run it with
/// `argv`. Returns (stdout, exit_code).
fn build_link_run_argv(name: &str, src: &str, argv: &[&str]) -> (String, i32) {
    let hir = std::env::var("BRIEV_HIR_EMIT").unwrap_or_else(|_| "1".into());
    build_link_run_argv_hir(name, src, argv, &hir)
}

/// Exercise a selected emission path without changing process-global environment.
fn build_link_run_argv_hir(name: &str, src: &str, argv: &[&str], hir: &str) -> (String, i32) {
    let brievc = env!("CARGO_BIN_EXE_brievc");
    let out_dir = Path::new(PROJECT_ROOT)
        .join("target/briev_cli_args")
        .join(name);
    let _ = std::fs::remove_dir_all(&out_dir);
    std::fs::create_dir_all(&out_dir).unwrap();
    let bv = out_dir.join(format!("{name}.bv"));
    std::fs::write(&bv, src).unwrap();

    let build = Command::new(brievc)
        .env("BRIEV_HIR_EMIT", hir)
        .args([
            "build",
            &bv.to_string_lossy(),
            "--llvm",
            "--out",
            &out_dir.to_string_lossy(),
            "--stdlib-path",
            &format!("{PROJECT_ROOT}/lib"),
        ])
        .output()
        .unwrap_or_else(|e| panic!("{name}: failed to spawn brievc build: {e}"));
    assert!(
        build.status.success(),
        "{name}: build failed:\n{}",
        String::from_utf8_lossy(&build.stderr)
    );

    let ll = out_dir.join(format!("{name}.ll"));
    let exe = out_dir.join(name);
    // 2026-11-14: a program using Argc#/Args# carries its own `_start` (the
    // owned machine entry); the CRT would duplicate it. Same guard as
    // deterministic_transitions/interpreter_corpus_parity.
    let owned_start = std::fs::read_to_string(&ll)
        .map(|text| text.contains("define void @_start"))
        .unwrap_or(false);
    let mut linker = Command::new("clang");
    if owned_start {
        linker.arg("-nostartfiles");
    }
    let link = linker
        .args([
            "-O3",
            "-flto",
            "-march=native",
            "-ffast-math",
            "-fdata-sections",
            "-ffunction-sections",
            "-Wl,--gc-sections",
            &ll.to_string_lossy(),
            &format!("{PROJECT_ROOT}/lib/runtime/briev_rt.c"),
            "-o",
            &exe.to_string_lossy(),
        ])
        .output()
        .unwrap_or_else(|e| panic!("{name}: failed to spawn clang: {e}"));
    assert!(
        link.status.success(),
        "{name}: link failed:\n{}",
        String::from_utf8_lossy(&link.stderr)
    );

    let run = Command::new(&exe)
        .args(argv)
        .output()
        .unwrap_or_else(|e| panic!("{name}: failed to run: {e}"));
    // 2026-11-14: @llvm.trap() emits ud2 → SIGILL (signal 4), not an exit code.
    // status.code() is None when killed by a signal; report the signal number
    // as a negative exit code so callers can match on -4 (SIGILL).
    let code = run
        .status
        .code()
        .unwrap_or_else(|| -run.status.signal().unwrap_or(-1));
    (String::from_utf8_lossy(&run.stdout).to_string(), code)
}

const GREET: &str = r#"
let n: Int = 0;
import "std/cli.bv";

node main [entry!("greet")][n == 1] {
    when args!("--verbose") {
        println!("verbose");
    };
    println!(args!("--name", String));
    n = 1;
    term;
};
"#;

const COUNTER: &str = r#"
import "std/cli.bv";
let n: Int = 0;
node main [n == 0][n == 1] {
    n = 1;
    endprogram arg_count();
};
"#;

/// entry_cmd picks the first non-flag argv token — the documented semantics
/// of the revived cli.bv (`entry_cmd_walk`): `greet --verbose --name world`
/// → "greet"; the flag-unaware walk means a VALUE that precedes the command
/// wins, which is why `build --verbose --name world` → "build".
#[test]
fn entry_cmd_greet_verbose_name() {
    let (out, code) =
        build_link_run_argv("greet", GREET, &["greet", "--verbose", "--name", "world"]);
    assert_eq!(code, 0, "greet probe exit code");
    assert_eq!(out, "verbose\nworld\n", "golden stdout");
}

#[test]
fn entry_cmd_greet_quiet() {
    let (out, code) = build_link_run_argv("greet_quiet", GREET, &["greet", "--name", "world"]);
    assert_eq!(code, 0, "greet probe (no --verbose) exit code");
    assert_eq!(out, "world\n", "verbose branch silent, name value printed");
}

#[test]
fn entry_cmd_wrong_command_skips_node() {
    let (out, code) = build_link_run_argv("wrong_cmd", GREET, &["run", "--name", "world"]);
    assert_eq!(code, 0, "non-matching entry_cmd must exit cleanly");
    assert_eq!(out, "", "greet body never fires");
}

/// Argc# via the compiled reactor: exit code = process argc (the swan song
/// crosses the exit boundary, so the value is observable). Note the runtime
/// truncates to the OS exit-code width (0-255) — argc is always small.
#[test]
fn argc_intrinsic_exit_code_matches_process_argc() {
    let argv = ["x", "y", "z"];
    for hir in ["0", "1"] {
        let (_, code) = build_link_run_argv_hir(&format!("argc_exit_{hir}"), COUNTER, &argv, hir);
        assert_eq!(code, (argv.len() + 1) as i32, "exit code = process argc");
    }
}

#[test]
fn arg_count_is_unconditional_and_provides_a_nonnegative_result_fact() {
    use briev_compiler::ast::TopLevel;
    use briev_compiler::interpreter::{Value, VirtualHeap, eval_expr};
    use briev_compiler::lexer::tokenize;
    use briev_compiler::parser::Parser;
    use std::collections::HashMap;

    let source = std::fs::read_to_string(Path::new(PROJECT_ROOT).join("lib/std/cli.bv")).unwrap();
    let items = Parser::new(tokenize(&source).unwrap(), &source)
        .parse_program()
        .unwrap();
    let count = items
        .iter()
        .find_map(|item| match item {
            TopLevel::Definition(definition) if definition.name == "arg_count" => Some(definition),
            _ => None,
        })
        .expect("public argument-count function");
    let mut heap = VirtualHeap::new();
    let mut bindings = HashMap::new();
    let functions = HashMap::new();
    let pre = eval_expr(
        &count.contract.pre_condition,
        &mut heap,
        &mut bindings,
        &functions,
    )
    .expect("argc is callable before its result exists");
    assert_eq!(pre.as_bool(), Some(true));
    for result in [-1, 0, 1, 42] {
        bindings.insert("term".into(), Value::int(result));
        let post = eval_expr(
            &count.contract.post_condition,
            &mut heap,
            &mut bindings,
            &functions,
        )
        .expect("evaluate result guarantee");
        assert_eq!(post.as_bool(), Some(result >= 0));
    }
}

// ── Interpreter parity (Rule 5) ─────────────────────────────────────────

/// Argc# in the interpreter materializes `std::env::args()` — the test
/// process's own argv. The exit value must equal that count (the same OS
/// argv the compiled surface reads via `@__briev_argc`).
#[test]
fn interpreter_argc_matches_process_argc() {
    use briev_compiler::errors::RuntimeError;
    use briev_compiler::interpreter::{Interpreter, Value};
    use briev_compiler::lexer::tokenize;
    use briev_compiler::parser::Parser;
    use briev_compiler::reactor::Reactor;

    let src = r#"
let n: Int = 0;
node run [n == 0][n == 1] {
    n = 1;
    endprogram Argc#();
};
"#;
    let tokens = tokenize(src).expect("lex");
    let mut p = Parser::new(tokens, src);
    let items = p.parse_program().expect("parse");
    let mut interp = Interpreter::new();
    interp.load_program(&items);
    interp.seed_inits(&items).expect("seed inits");
    for item in &items {
        if let briev_compiler::ast::TopLevel::Statement(s) = item {
            interp.exec_stmt(s).expect("seed stmt");
        }
    }
    let mut reactor = Reactor::new();
    reactor.build_from_program(&items);
    let exit = loop {
        match reactor.run(&mut interp) {
            Ok(true) => {}
            Ok(false) => panic!("reactor reached equilibrium without endprogram"),
            Err(RuntimeError::ProgramExit(v)) => break v,
            Err(e) => panic!("runtime: {e:?}"),
        }
    };
    let got = match exit {
        Value::Atom(briev_compiler::interpreter::Atom::Int(v)) => Some(v),
        _ => None,
    };
    assert_eq!(
        got,
        Some(std::env::args().count() as i64),
        "interpreter Argc#() must equal the process argc"
    );
}

// ── Float division-by-zero (stability) ────────────────────────────────
//
// 2026-11-14: the interpreter raises RuntimeError::DivisionByZero for
// Float / 0.0. Native LLVM codegen must match — the backend emits
// `fcmp oeq <denom>, 0.0` → `br i1` → `call void @llvm.trap()` before
// every user-level `fdiv`. This test proves the native binary traps
// (exit 132 = SIGILL from ud2) on zero denominator and returns the
// correct result (exit 0) on a non-zero one.

const FDIV_SRC: &str = r#"
let n: Int = 0;
node main [n == 0][n == 1] {
    n = 1;
    let denom: Float = arg_float("--denom");
    let result: Float = 1.0 / denom;
    println!(result);
    endprogram 0;
};
"#;

#[test]
fn float_div_by_zero_traps_in_native_mode() {
    // denom=0 → fcmp oeq %denom, 0.0 → true → llvm.trap() → ud2 → SIGILL (exit 132)
    let (_, code) = build_link_run_argv("fdiv_zero", FDIV_SRC, &["--denom", "0"]);
    assert_eq!(code, -4, "float div/0 must trap (ud2 → SIGILL, signal 4)");
}

#[test]
fn float_div_nonzero_returns_correct_value() {
    // denom=2 → fcmp oeq %denom, 0.0 → false → fdiv → 0.5, exit 0
    let (out, code) = build_link_run_argv("fdiv_two", FDIV_SRC, &["--denom", "2"]);
    assert_eq!(code, 0, "non-zero float div must exit 0");
    assert_eq!(out.trim(), "0.5", "1.0 / 2.0 = 0.5");
}

#[test]
fn float_div_four_returns_correct_value() {
    // denom=4 → 1.0 / 4.0 = 0.25
    let (out, code) = build_link_run_argv("fdiv_four", FDIV_SRC, &["--denom", "4"]);
    assert_eq!(code, 0, "non-zero float div must exit 0");
    assert_eq!(out.trim(), "0.25", "1.0 / 4.0 = 0.25");
}

#[test]
fn mixed_float_division_uses_the_promoted_divisor_type() {
    let integer_left = FDIV_SRC.replace("1.0 / denom", "7 / denom");
    let integer_right = FDIV_SRC.replace("1.0 / denom", "denom / 2");
    for hir in ["0", "1"] {
        for (shape, source, value, expected) in [
            ("literal_left", integer_left.as_str(), "2", Some("3.5\n")),
            ("literal_left_zero", integer_left.as_str(), "0", None),
            ("literal_right", integer_right.as_str(), "2", Some("1\n")),
            (
                "literal_right_zero",
                integer_right.as_str(),
                "0",
                Some("0\n"),
            ),
        ] {
            let name = format!("mixed_{shape}_{hir}");
            let (out, code) = build_link_run_argv_hir(&name, source, &["--denom", value], hir);
            if let Some(expected) = expected {
                assert_eq!((out.as_str(), code), (expected, 0), "{name}");
            } else {
                assert_eq!(code, -4, "{name}: zero divisor must trap");
            }
        }
    }
}

#[test]
fn float64_division_and_printing_preserve_the_runtime_abi() {
    let source = FDIV_SRC
        .replace(
            "let denom: Float = arg_float(\"--denom\");",
            "let denom: Float64 = arg_float(\"--denom\") as Float64;",
        )
        .replace(
            "let result: Float = 1.0 / denom;",
            "let result: Float64 = (1.0 as Float64) / denom;",
        );
    for hir in ["0", "1"] {
        let name = format!("wide_division_{hir}");
        let (out, code) = build_link_run_argv_hir(&name, &source, &["--denom", "2"], hir);
        assert_eq!((out.as_str(), code), ("0.5\n", 0));
        for zero in ["0", "-0"] {
            let (_, code) = build_link_run_argv_hir(&name, &source, &["--denom", zero], hir);
            assert_eq!(code, -4, "{name}: {zero} divisor must trap");
        }
    }
}

/// Dogfooding gap G1 (2026-11-18): a help flag after the subcommand.
///
/// `brievc check --help` used to treat `--help` as the input FILE and fail with
/// "cannot read '--help'", so every flag list was undiscoverable without reading
/// src/main.rs. An explicit help request is a success: usage on **stdout**, exit
/// 0, nothing on stderr.
#[test]
fn a_help_flag_after_the_subcommand_prints_usage_to_stdout() {
    let brievc = env!("CARGO_BIN_EXE_brievc");
    for (label, argv) in [
        ("check --help", vec!["check", "--help"]),
        ("build -h", vec!["build", "-h"]),
    ] {
        let out = Command::new(brievc)
            .args(&argv)
            .output()
            .unwrap_or_else(|e| panic!("spawn brievc {label}: {e}"));
        assert!(out.status.success(), "{label} must exit 0: {out:?}");
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(stdout.contains("Usage:"), "{label} usage on stdout: {stdout}");
        assert!(
            stdout.contains("build <file.bv>"),
            "{label} must list the subcommands: {stdout}"
        );
        assert!(
            out.stderr.is_empty(),
            "{label} must not write to stderr: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

/// A help flag AFTER `--` belongs to the program being run, not to us.
#[test]
fn a_help_flag_after_the_double_dash_is_not_our_usage() {
    let brievc = env!("CARGO_BIN_EXE_brievc");
    let out = Command::new(brievc)
        .args(["run", "--", "--help"])
        .output()
        .expect("spawn brievc run");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        !stdout.contains("Usage:"),
        "`--help` past `--` must not print our usage block: {stdout}"
    );
}

#[test]
fn native_script_runs_foreach_and_guards_in_order() {
    let src = r#"
let total: Int = 0;
seq foreach n in 0..4 { total = total + n; };
let observed = total;
when observed != 6 { endprogram 1; };
when observed == 6 { endprogram Print#(observed); };
endprogram 2;
"#;
    let (stdout, code) = build_link_run_argv("script_order", src, &[]);
    assert_eq!((stdout.as_str(), code), ("6", 0));
}

#[test]
fn synthesized_main_calls_the_stateful_briev_function() {
    let src = r#"
let calls: Int = 0;
defn main() {
    calls = calls + 1;
    when calls != 1 { endprogram 1; };
    endprogram Print#(calls);
};
"#;
    let (stdout, code) = build_link_run_argv("script_authored_main", src, &[]);
    assert_eq!((stdout.as_str(), code), ("1", 0));
}

#[test]
fn native_control_flow_requires_script_mode_at_file_scope() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("control_in_reactor.bv");
    std::fs::write(
        &input,
        "when true { endprogram 1; }; node work [true][true] { endprogram 0; };",
    )
    .unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_brievc"))
        .arg("check")
        .arg(input)
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("require a flat Briev script"));
}
