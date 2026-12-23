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

mod common;

use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::Command;

const PROJECT_ROOT: &str = env!("CARGO_MANIFEST_DIR");

#[test]
fn accelerator_explanation_preserves_the_build_verdict() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("lanes.abv");
    for (index, expected) in [("i", "eligible"), ("i / 32", "ineligible")] {
        std::fs::write(
            &source,
            format!(
                "let i: Int = 0;
                 let y: Float[128];
                 async node stripes [i < 128][i == 128] {{
                     y[{index}] = 1.0;
                     i = i + 1;
                     term;
                 }}"
            ),
        )
        .unwrap();
        let build = |flags: &[&str]| {
            Command::new(env!("CARGO_BIN_EXE_brievc"))
                .arg("build")
                .arg(&source)
                .args(["--backend", "spirv", "--out"])
                .arg(dir.path().join("out"))
                .args(flags)
                .env_remove("BRIEV_ACCEL_EXPLAIN")
                .output()
                .unwrap()
        };
        let plain = build(&[]);
        let explained = build(&["--explain=accel"]);
        let stderr = String::from_utf8_lossy(&explained.stderr);
        assert_eq!(plain.status, explained.status, "{stderr}");
        assert_eq!(plain.stdout, explained.stdout, "{stderr}");
        assert_eq!(explained.status.success(), index == "i", "{stderr}");
        assert!(!String::from_utf8_lossy(&plain.stderr).contains("accel:"));
        assert!(
            stderr.contains(&format!("node 'stripes' is {expected} for GPU lowering")),
            "{stderr}"
        );
        if index != "i" {
            assert!(
                stderr.contains("index must be linear in work-item id 'i'"),
                "{stderr}"
            );
        }
    }
}

#[test]
fn freeing_a_spawned_task_cancels_it_before_await() {
    let source = include_str!("../examples/async-tasks.bv");
    for mode in ["0", "1"] {
        let name = format!("task_cancel_{mode}");
        let (stdout, status) = build_link_run_argv_hir(&name, source, &[], mode);
        assert_eq!(status, 0, "HIR mode {mode}");
        assert_eq!(stdout, "1115", "HIR mode {mode}");
    }

    let uncancelled = source.replace("free b;", "let rb: Int = await b; Print#(rb);");
    let (stdout, status) = build_link_run_argv("task_cancel_control", &uncancelled, &[]);
    assert_eq!(status, 0);
    assert_eq!(stdout, "21212715");
}

#[test]
fn signed_node_guards_preserve_negative_values() {
    for bound in [-1, 0, 1] {
        let value = bound - 1;
        let source = format!(
            "let n: Int = {value};\n\
             node finish [n < {bound}][true] {{\n\
                 println!(n);\n\
                 endprogram 0;\n\
             }}"
        );
        let name = format!("signed_guard_{}", bound + 1);
        let (stdout, status) = build_link_run_argv(&name, &source, &[]);
        assert_eq!(status, 0, "bound {bound}");
        assert_eq!(stdout, format!("{value}\n"), "bound {bound}");
    }
}

#[test]
fn relaxed_atomic_operations_build_and_return_the_previous_value() {
    let source = r#"
node report [beginprogram][true] {
    let address: Ptr<Int> = Malloc#(8) as Ptr<Int>;
    AtomicStore#(address as Int, 1, relaxed);
    let old: Int = AtomicAdd#(address as Int, 3, relaxed);
    Fence#(relaxed);
    println!(old);
    println!(AtomicLoad#(address as Int, relaxed));
    Free#(address as Ptr);
    endprogram 0;
}
"#;
    let name = "relaxed_atomic";
    let (stdout, status) = build_link_run_argv(name, source, &[]);
    assert_eq!(status, 0);
    assert_eq!(stdout, "1\n4\n");
    let ir = std::fs::read_to_string(scratch_root().join(name).join("relaxed_atomic.ll")).unwrap();
    assert!(
        ir.lines()
            .any(|line| line.contains("atomicrmw add") && line.ends_with(" monotonic")),
        "relaxed RMW must carry LLVM monotonic ordering"
    );
}

#[test]
fn disjoint_reactor_guards_build_and_run_the_tutorial_examples() {
    let examples = [
        (
            "dock",
            include_str!("../learn-briev/00a-base-design.md"),
            "Occupied 1\nOccupied 2\nOccupied 3\nFull\n",
        ),
        (
            "cargo",
            include_str!("../learn-briev/03-reactive.md"),
            "Loaded 4\nLoaded 8\nLoaded 10\nFull\n",
        ),
    ];
    for (name, tutorial, expected) in examples {
        let source = tutorial
            .split("```briev\n")
            .skip(1)
            .filter_map(|block| block.split_once("```").map(|(code, _)| code))
            .find(|code| code.contains("node ") && code.contains("capacity"))
            .expect("tutorial must include the complete reactor example");
        let (stdout, status) = build_link_run_argv(name, source, &[]);
        assert_eq!(status, 0, "{name}");
        assert_eq!(stdout, expected, "{name}");
    }
}

/// Root of this PROCESS's scratch tree under `target/`.
///
/// 2026-12-13 (plan 2026-12-13-scratch-isolation): the build directory was
/// `target/briev_cli_args/<name>`, a constant. Two gate runs on the same
/// checkout `remove_dir_all` the same directory and the slower run loses its
/// `.bv`/`.ll`/binary mid-flight — observed as
/// `mixed_float_division_uses_the_promoted_divisor_type` failing at the run step
/// while the other gate passed. The pid makes the path a fact about this process;
/// the timestamp guards pid reuse.
fn scratch_root() -> std::path::PathBuf {
    // Delegates to the shared per-process root; the tag keeps this
    // suite's files apart from the others.
    common::scratch_root("cli_args")
}

/// Build + link the given source (written to a scratch .bv) and run it with
/// `argv`. Returns (stdout, exit_code).
fn build_link_run_argv(name: &str, src: &str, argv: &[&str]) -> (String, i32) {
    let hir = std::env::var("BRIEV_HIR_EMIT").unwrap_or_else(|_| "1".into());
    build_link_run_argv_hir(name, src, argv, &hir)
}

/// Exercise a selected emission path without changing process-global environment.
fn build_link_run_argv_hir(name: &str, src: &str, argv: &[&str], hir: &str) -> (String, i32) {
    let brievc = env!("CARGO_BIN_EXE_brievc");
    let out_dir = scratch_root().join(name);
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

// ── Float division by zero (SPEC 2.4, 2026-12-13) ─────────────────────
//
// IEEE 754 DEFINES float division by zero: `±inf` for a nonzero dividend and
// `NaN` for `0.0 / 0.0`. Until 2026-12-13 the interpreter treated it as
// RuntimeError::DivisionByZero and the backend emitted
// `fcmp oeq <denom>, 0.0` → `br` → `llvm.trap()` before every `fdiv`, which
// cost 3.2x on nbody_newton (the compare + trap block kept the loop from being
// vectorised) and stated a rule the language never had.
//
// Integer division by zero is a compile-time proof obligation (SPEC §2.4,
// 2026-12-23): a literal zero or an unproven dynamic divisor is rejected, while
// a proven divisor lowers without a runtime guard (tests/float_division_ieee.rs).
// These arms prove the float side yields IEEE values and exits 0.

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
fn float_div_by_zero_is_infinity_in_native_mode() {
    // denom=0 → 1.0 / 0.0 = +inf, printed "inf", exit 0. No trap: IEEE defines it.
    let (out, code) = build_link_run_argv("fdiv_zero", FDIV_SRC, &["--denom", "0"]);
    assert_eq!(code, 0, "float div/0 is IEEE, not an error");
    assert_eq!(out.trim(), "inf", "1.0 / 0.0 = +infinity");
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
            // 2026-12-13 (SPEC 2.4): `7 / denom` with denom: Float is FLOAT
            // division, so a zero denominator is +inf, not a trap.
            (
                "literal_left_zero",
                integer_left.as_str(),
                "0",
                Some("inf\n"),
            ),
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
        // 2026-12-13 (SPEC 2.4): Float64 division by zero is IEEE. `1/0` is +inf
        // and `1/-0` is -inf; both print and exit 0. The old assertion pinned the
        // interpreter's trap, which the language never specified.
        // 2026-12-23: arg_float preserves the negative-zero sign, so the -0 arm
        // now reaches IEEE's negative-infinity quotient instead of +inf.
        for (zero, expected) in [("0", "inf\n"), ("-0", "-inf\n")] {
            let (out, code) = build_link_run_argv_hir(&name, &source, &["--denom", zero], hir);
            assert_eq!(
                (out.as_str(), code),
                (expected, 0),
                "{name}: {zero} divisor"
            );
        }
    }
}

/// 2026-12-23: the argv parser and both String-to-float lanes must preserve
/// negative zero, including negative exponent underflow and overflow.
/// `arg_float` exercises binary32; `s as Float` and `s as Float64` exercise
/// the two stdlib lanes directly and print the raw IEEE sign-preserving bits.
#[test]
fn float_parsers_preserve_negative_zero_and_exponent_sign() {
    let source = r#"
import "std/io.bv";

defn bits32(x: Float) -> Int { term (x as Data) as Int; };
defn bits64(x: Float64) -> Int { term (x as Data) as Int; };

node main [beginprogram][true] {
    let left: String = arg(2);
    let right: String = arg(3);
    println!(bits32(arg_float("--value")));
    println!(bits32(left as Float));
    println!(bits64(right as Float64));
    endprogram 0;
};
"#;
    for (name, argv, expected) in [
        (
            "float_parse_negzero_zero",
            ["--value", "-0", "-0"],
            "2147483648\n2147483648\n-9223372036854775808\n",
        ),
        (
            "float_parse_negzero_underflow",
            ["--value", "-1e-50", "-1e-400"],
            "2147483648\n2147483648\n-9223372036854775808\n",
        ),
        (
            "float_parse_negative_infinity",
            ["--value", "-1e50", "-1e400"],
            "4286578688\n4286578688\n-4503599627370496\n",
        ),
        (
            "float_parse_positive_control",
            ["--value", "0", "0"],
            "0\n0\n0\n",
        ),
    ] {
        let (stdout, status) = build_link_run_argv(name, source, &argv);
        assert_eq!(status, 0, "{name}");
        assert_eq!(stdout, expected, "{name}");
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
        assert!(
            stdout.contains("Usage:"),
            "{label} usage on stdout: {stdout}"
        );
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
fn formatted_print_captures_arguments_before_emitting() {
    let source = include_str!("../examples/formatted-print-order.bv");
    for mode in ["0", "1"] {
        let name = format!("print_captures_{mode}");
        let (stdout, status) = build_link_run_argv_hir(&name, source, &[], mode);
        assert_eq!(
            (stdout.as_str(), status),
            ("first second outer: 8 7 7\n", 0)
        );
    }
}

#[test]
fn formatted_print_emits_no_outer_text_when_an_argument_exits() {
    let source = r#"
node run [beginprogram][true] {
    println!("outer: {} {}", { print!("before exit"); endprogram 7; 1 }, { print!("later"); 2 });
    endprogram 0;
}
"#;
    for mode in ["0", "1"] {
        let name = format!("print_arg_exit_{mode}");
        let (stdout, status) = build_link_run_argv_hir(&name, source, &[], mode);
        assert_eq!((stdout.as_str(), status), ("before exit", 7));
    }
}

#[test]
fn interpreter_evaluates_formatted_arguments_once_in_source_order() {
    use briev_compiler::ast::{Expr, Statement, TopLevel};
    use briev_compiler::interpreter::{Atom, Interpreter, Value};

    let source = r#"
let trace: Int = 0;
println!("{1} {0} {0}", { trace = trace * 10 + 1; 7 }, { trace = trace * 10 + 2; 8 });
"#;
    let tokens = briev_compiler::lexer::tokenize(source).unwrap();
    let items = briev_compiler::parser::Parser::new(tokens, source)
        .parse_program()
        .unwrap();
    let mut interpreter = Interpreter::new();
    for item in items {
        let TopLevel::Statement(statement) = item else {
            panic!("expected script statement")
        };
        interpreter.exec_stmt(&statement).unwrap();
    }
    let trace = interpreter
        .eval_expr(&Expr::Identifier("trace".into()))
        .unwrap();
    assert!(matches!(trace, Value::Atom(Atom::Int(12))), "{trace:?}");

    let source = r#"println!("{2}", { trace = 3; 7 });"#;
    let tokens = briev_compiler::lexer::tokenize(source).unwrap();
    let items = briev_compiler::parser::Parser::new(tokens, source)
        .parse_program()
        .unwrap();
    let [TopLevel::Statement(statement)] = items.as_slice() else {
        panic!("expected formatted print")
    };
    assert!(matches!(statement.as_ref(), Statement::Expression(_)));
    let error = interpreter.exec_stmt(statement).unwrap_err();
    assert!(format!("{error:?}").contains("out of range"));
    let trace = interpreter
        .eval_expr(&Expr::Identifier("trace".into()))
        .unwrap();
    assert!(matches!(trace, Value::Atom(Atom::Int(12))), "{trace:?}");
}

#[test]
fn explicit_script_boundary_keeps_the_first_body_binding_local() {
    let plain = include_str!("../examples/explicit-script-boundary.bv");
    let (stdout, status) = build_link_run_argv("explicit_script_boundary", plain, &[]);
    assert_eq!((stdout.as_str(), status), ("22\n", 0));

    let formatted = "let seed: Int = 20\ndefn offset(value: Int) -> Int\n    term value + 1\nbeginprogram\nlet result = offset(seed)\nresult = result + 1\nprintln!(\"{}\", result)\nendprogram 0\n";
    let tokens = briev_compiler::layout::layout_process(formatted).unwrap();
    let items = briev_compiler::parser::Parser::new(tokens, formatted)
        .parse_program()
        .unwrap();
    let canonical = briev_compiler::ast::format_program(&items);
    assert!(canonical.contains("\nbeginprogram;\n"));
    let tokens = briev_compiler::lexer::tokenize(&canonical).unwrap();
    let reparsed = briev_compiler::parser::Parser::new(tokens, &canonical)
        .parse_program()
        .unwrap();
    assert_eq!(briev_compiler::ast::format_program(&reparsed), canonical);
}

#[test]
fn misplaced_explicit_script_boundaries_report_their_location() {
    for (source, expected) in [
        ("beginprogram;\nbeginprogram;", "2:1: duplicate"),
        (
            "println!(1);\nbeginprogram;",
            "2:1: `beginprogram` must precede",
        ),
        (
            "node run [beginprogram][true] {}\nbeginprogram;",
            "2:1: `beginprogram` requires a flat script",
        ),
        (
            "beginprogram;\nconst value: Int = 1;",
            "Put module declarations before",
        ),
        ("defn nested() { beginprogram; }", "belongs at file scope"),
    ] {
        let tokens = briev_compiler::lexer::tokenize(source).unwrap();
        let error = briev_compiler::parser::Parser::new(tokens, source)
            .parse_program()
            .unwrap_err();
        assert!(error.to_string().contains(expected), "{error}");
    }
}

#[test]
fn native_script_prints_a_single_newline() {
    let (stdout, code) = build_link_run_argv("script_newline", "println!();", &[]);
    assert_eq!((stdout.as_str(), code), ("\n", 0));
}

#[test]
fn native_script_prints_in_order_with_helper_declarations() {
    let src = r#"
defn twice(n: Int) -> Int { term n + n; };
print!("answer");
let answer = twice(21);
println!(" = {}", answer);
println!();
"#;
    let (stdout, code) = build_link_run_argv("script_print_order", src, &[]);
    assert_eq!((stdout.as_str(), code), ("answer = 42\n\n", 0));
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
fn explicit_entry_calls_main_and_controls_process_status() {
    let src = r#"
let calls: Int = 0;
defn main() -> Int {
    calls = calls + 1;
    Print#(calls);
    term 7;
};
node startup [beginprogram][true] {
    let result = main();
    endprogram result + 2;
}
"#;
    let (stdout, code) = build_link_run_argv("explicit_main_caller", src, &[]);
    assert_eq!((stdout.as_str(), code), ("1", 9));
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
