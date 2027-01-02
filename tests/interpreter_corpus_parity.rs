// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//! P3 (2026-11-11): interpreter-over-corpus differential.
//!
//! Each corpus program terminates with `endprogram <value>`; the native exit
//! code and the reference interpreter's `ProgramExit` value must agree. This
//! compares observable results without capturing stdout (the interpreter
//! prints through `print!`).

mod common;

use std::path::{Path, PathBuf};
use std::process::Command;

use briev_compiler::errors::RuntimeError;
use briev_compiler::interpreter::Interpreter;
use briev_compiler::reactor::Reactor;

struct Case {
    name: &'static str,
    src: &'static str,
}

const CASES: &[Case] = &[
    Case {
        name: "gcd_chain",
        src: r#"
defn gcd(a: Int, b: Int) -> Int {
    when b == 0 { term a; };
    term gcd(b, a % b);
};
node entry [beginprogram][true] {
    let v: Int = gcd(1071, 462) + gcd(84, 36);
    endprogram v % 256;
};
"#,
    },
    Case {
        name: "bubble_sort_checksum",
        src: r#"
let done: Bool = false;
defn bubble(xs: List<Int>) -> List<Int> {
    let n: Int = Count#(xs);
    foreach ii in 0..n {
        foreach jj in 0..(n - 1 - ii) {
            when xs[jj] > xs[jj + 1] {
                let t: Int = xs[jj];
                xs[jj] = xs[jj + 1];
                xs[jj + 1] = t;
            };
        };
    };
    term xs;
};
node entry [beginprogram][true] {
    let xs: List<Int> = [5, 1, 4, 2, 8];
    let s: List<Int> = bubble(xs);
    let sum: Int = 0;
    foreach v in s { sum = sum + v; };
    endprogram sum;
};
"#,
    },
    Case {
        name: "fib_iterative",
        src: r#"
defn fib(n: Int) -> Int {
    let a: Int = 0;
    let b: Int = 1;
    foreach _step in 0..n {
        let t: Int = a + b;
        a = b;
        b = t;
    };
    term a;
};
node entry [beginprogram][true] {
    endprogram fib(20) % 256;
};
"#,
    },
    Case {
        name: "binary_search",
        src: r#"
defn search(xs: List<Int>, target: Int, lo: Int, hi: Int) -> Int {
    when lo > hi { term -1; };
    let mid: Int = (lo + hi) / 2;
    when xs[mid] == target { term mid; };
    when xs[mid] < target { term search(xs, target, mid + 1, hi); };
    term search(xs, target, lo, mid - 1);
};
node entry [beginprogram][true] {
    let xs: List<Int> = [1, 3, 5, 7, 9, 11];
    endprogram (search(xs, 7, 0, Count#(xs) - 1) + 2) % 256;
};
"#,
    },
    Case {
        name: "sieve_count",
        src: r#"
defn primes(limit: Int) -> Int {
    let flags: List<Bool> = [];
    foreach i in 0..limit { flags <- true; };
    foreach p in 0..limit {
        when p >= 2 && flags[p] {
            foreach m in 0..limit {
                when m >= p * p && m % p == 0 { flags[m] = false; };
            };
        };
    };
    let count: Int = 0;
    foreach p in 0..limit { when p >= 2 && flags[p] { count = count + 1; }; };
    term count;
};
node entry [beginprogram][true] {
    endprogram primes(50);
};
"#,
    },
    Case {
        name: "matrix_checksum",
        src: r#"
defn matmul(a: List<Int>, b: List<Int>) -> List<Int> {
    let result: List<Int> = [0, 0, 0, 0];
    foreach i in 0..2 {
        foreach j in 0..2 {
            let s: Int = 0;
            foreach k in 0..2 { s = s + a[i * 2 + k] * b[k * 2 + j]; };
            result[i * 2 + j] = s;
        };
    };
    term result;
};
node entry [beginprogram][true] {
    let a: List<Int> = [1, 2, 3, 4];
    let b: List<Int> = [5, 6, 7, 8];
    let c: List<Int> = matmul(a, b);
    let sum: Int = 0;
    foreach v in c { sum = sum + v; };
    endprogram sum % 256;
};
"#,
    },
];

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn run_interpreter(path: &Path, src: &str) -> Result<i64, String> {
    let opts = briev_compiler::pipeline::BuildOptions {
        file_path: path.to_string_lossy().into_owned(),
        ..Default::default()
    };
    let (resolved, _universe) =
        briev_compiler::pipeline::compile_to_typed(&path.to_string_lossy(), src, &opts)
            .map_err(|e| format!("pipeline: {e}"))?;
    let mut interp = Interpreter::new();
    interp.load_program(&resolved);
    interp
        .seed_inits(&resolved)
        .map_err(|e| format!("seed: {e:?}"))?;
    for item in &resolved {
        if let briev_compiler::ast::TopLevel::Statement(s) = item {
            interp
                .exec_stmt(s)
                .map_err(|e| format!("seed stmt: {e:?}"))?;
        }
    }
    let mut reactor = Reactor::new();
    reactor.build_from_program(&resolved);
    loop {
        match reactor.run(&mut interp) {
            Ok(true) => {}
            Ok(false) => return Err("equilibrium without endprogram".into()),
            Err(RuntimeError::ProgramExit(v)) => {
                return v.as_i64().ok_or_else(|| "non-integer exit".to_string());
            }
            Err(e) => return Err(format!("runtime: {e:?}")),
        }
    }
}

fn run_native(dir: &Path, src_path: &Path, name: &str) -> Result<i32, String> {
    let out = dir.join(format!("out_{name}"));
    let status = Command::new(env!("CARGO_BIN_EXE_brievc"))
        .args(["build"])
        .arg(src_path)
        .args(["--llvm", "--out"])
        .arg(&out)
        .env("BRIEV_HOME", root())
        .current_dir(root())
        .output()
        .map_err(|e| format!("spawn brievc: {e}"))?;
    if !status.status.success() {
        return Err(format!(
            "build: {}",
            String::from_utf8_lossy(&status.stderr)
        ));
    }
    let bin = dir.join(name);
    let ll = out.join(format!("{name}.ll"));
    let ll_text = std::fs::read_to_string(&ll).unwrap_or_default();
    let mut link = Command::new("clang");
    link.args(["-O0", "-march=native"]);
    if ll_text.contains("define void @_start") {
        // Owned-_start programs carry their own entry; the CRT would duplicate it.
        link.arg("-nostartfiles");
    }
    let link = link
        .arg(&ll)
        .arg(root().join("lib/runtime/briev_rt.c"))
        .arg("-o")
        .arg(&bin)
        .output()
        .map_err(|e| format!("spawn clang: {e}"))?;
    if !link.status.success() {
        return Err(format!("link: {}", String::from_utf8_lossy(&link.stderr)));
    }
    let run = Command::new(&bin)
        .output()
        .map_err(|e| format!("run: {e}"))?;
    Ok(run.status.code().unwrap_or(-1))
}

#[test]
fn interpreter_and_native_agree_on_corpus_results() {
    let dir = common::scratch_root("interpreter_corpus_parity").join("interpreter_corpus");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for case in CASES {
        let src_path = dir.join(format!("{}.bv", case.name));
        std::fs::write(&src_path, case.src).unwrap();
        let native =
            run_native(&dir, &src_path, case.name).unwrap_or_else(|e| panic!("{}: {e}", case.name));
        let interp =
            run_interpreter(&src_path, case.src).unwrap_or_else(|e| panic!("{}: {e}", case.name));
        assert_eq!(
            i64::from(native),
            interp,
            "{}: native exit {native} vs interpreter {interp}",
            case.name
        );
    }
}

#[test]
fn integer_range_endpoints_and_order_agree() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("ranges.bv");
    let src = r#"
defn classify(x: Int) -> Int {
    term match x {
        2..2 => 100,
        4..=2 => 100,
        2..4 when x == 3 => 2,
        2..4 => 1,
        4..=4 => 4,
        4..=6 => 8,
        9223372036854775807..=9223372036854775807 => 16,
        _ => 0
    };
};
node entry [beginprogram][true] {
    endprogram classify(1) + classify(2) + classify(3) + classify(4)
        + classify(5) + classify(6) + classify(7) + classify(9223372036854775807);
};
"#;
    std::fs::write(&path, src).unwrap();
    assert_eq!(run_interpreter(&path, src).unwrap(), 39);
    assert_eq!(run_native(dir.path(), &path, "ranges").unwrap(), 39);
}

fn check_range_program(src: &str, expected: i32) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("dynamic.bv");
    std::fs::write(&path, src).unwrap();
    assert_eq!(run_interpreter(&path, src).unwrap(), i64::from(expected));
    assert_eq!(run_native(dir.path(), &path, "dynamic").unwrap(), expected);
}

#[test]
fn dynamic_upper_is_read() {
    check_range_program(
        r#"
defn classify(x: Int, high: Int) -> Int { term match x { 1..high => 7, _ => 0 }; };
node entry [beginprogram][true] { endprogram classify(2, 3); };
"#,
        7,
    );
}

#[test]
fn dynamic_range_expressions_and_fallthrough() {
    check_range_program(
        r#"
defn classify(x: Int, low: Int, high: Int) -> Int {
    term match x {
        -5..low => 1,
        (low + 1)..=high - 1 when x == 3 => 2,
        0 | low..high => 4,
        high..=high => 8,
        _ => 16
    };
};
node entry [beginprogram][true] {
    endprogram classify(1,2,5) + classify(2,2,5) + classify(3,2,5)
      + classify(4,2,5) + classify(5,2,5) + classify(6,2,5)
      + classify(6,5,2) + classify(2,2,2);
};
"#,
        59,
    );
}

#[test]
fn dynamic_coverage_uses_entry_facts() {
    check_range_program(
        r#"
defn classify(x: Int, low: Int, high: Int) [low <= x && x <= high][true] -> Int {
    term match x { low..high => 1, high..=high => 2 };
};
node entry [beginprogram][true] { endprogram classify(3,2,5) + classify(5,2,5); };
"#,
        3,
    );
}

#[test]
fn dynamic_range_refusals() {
    for (arms, expected) in [
        (
            "low..high => 1, high..=high when true => 2",
            "non-exhaustive",
        ),
        ("low..high => 1", "non-exhaustive"),
        (
            "_ => match 42 { x => match x { low..=high => 1 } }",
            "non-exhaustive",
        ),
        ("low..=high when true => 1", "non-exhaustive"),
        ("low..false => 1, _ => 0", "mismatch"),
        (
            "_ => match (x, x) { (low..high, _) => 1, _ => 0 }",
            "nested range",
        ),
        (
            "_ => match true { false..=true => 1, _ => 0 }",
            "ordered numeric",
        ),
        ("low..=high - 1 => 1", "non-exhaustive"),
        ("missing..high => 1, _ => 0", "missing"),
    ] {
        let src = format!(
            "defn classify(x: Int, low: Int, high: Int) [low <= x && x <= high][true] -> Int {{ term match x {{ {arms} }}; }};"
        );
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("refusal.bv");
        std::fs::write(&path, &src).unwrap();
        let error = run_interpreter(&path, &src).unwrap_err();
        assert!(error.to_lowercase().contains(expected), "{arms}: {error}");
    }
}

#[test]
fn dynamic_range_effect_order() {
    check_range_program(
        r#"
node entry [beginprogram][true] {
    let trace: Int = 0;
    let result: Int = match { trace = trace * 10 + 1; 1 } {
        { trace = trace * 10 + 2; 2 }..{ trace = trace * 10 + 3; 3 } => 0,
        1 | { trace = trace * 10 + 4; 4 }..{ trace = trace * 10 + 5; 5 } => 1,
        { trace = trace * 10 + 6; 6 }..{ trace = trace * 10 + 7; 7 } => 0,
        _ => 0
    };
    endprogram (trace * 10 + result) % 256;
};
"#,
        207,
    );
}

#[test]
fn dynamic_range_exits() {
    check_range_program(
        r#"
node entry [beginprogram][true] {
    endprogram match 2 {
        5..{ endprogram 37; 9 } => 10,
        _ => 0
    };
};
"#,
        37,
    );
}

#[test]
fn dynamic_range_after_guard() {
    check_range_program(
        r#"
node entry [beginprogram][true] {
    let high: Int = 5;
    endprogram match 3 {
        0..high when { high = 2; false } => 10,
        0..high => 20,
        _ => 30
    };
};
"#,
        30,
    );
}

#[test]
fn dynamic_float_range() {
    check_range_program(
        r#"
defn classify(x: Float, low: Float, high: Float) -> Int {
    term match x { low..high => 1, high..=high => 2, _ => 0 };
};
node entry [beginprogram][true] {
    endprogram classify(1.25,1.0,1.5) + classify(1.5,1.0,1.5);
};
"#,
        3,
    );
}

#[test]
fn dynamic_range_lower_exit_and_skipped_upper() {
    check_range_program(
        r#"
node entry [beginprogram][true] {
    endprogram match 2 {
        1 | { endprogram 41; 1 }..{ endprogram 42; 4 } => 10,
        _ => 0
    };
};
"#,
        41,
    );
}

#[test]
fn dynamic_range_call_bounds() {
    check_range_program(
        r#"
defn shift(n: Int) -> Int { n + 1 }
defn classify(x: Int, lo: Int, hi: Int) -> Int {
    match x { shift(lo)..shift(hi) => 1, _ => 0 }
}
node entry [beginprogram][true] {
    endprogram classify(2,1,3) + classify(4,1,3);
};
"#,
        1,
    );
}

#[test]
fn growable_slice_and_extraction_preserve_payload_and_count() {
    check_range_program(
        r#"
import "std/collections.bv";
defn sample() -> Int {
    let xs: List<Int> = [2,3];
    xs <- 5;
    let ys: List<Int> = xs[1:];
    ~<- xs;
    term ys.Count#() * 10 + ys[1] + xs.Count#();
};
endprogram sample();
"#,
        27,
    );
}

#[test]
fn packed_slice_survives_resize_and_helper_release() {
    check_range_program(
        r#"
import "std/collections.bv";
defn observe(xs: List<Bool>) -> Int {
    when xs[0] && xs[1] == false && xs[2] { term xs.Count#(); };
    term 0;
};
defn sample() -> Int {
    let flags: List<Bool> = [false,true,true,false];
    let part: List<Bool> = flags[1:4:2];
    part <- true;
    term observe(part);
};
endprogram sample();
"#,
        3,
    );
}

#[test]
fn utf8_content_observations_match_the_verifier() {
    check_range_program(
        r#"
defn measure_text() -> Int {
    let a: String = "é";
    let b: String = a + "!";
    let c: String = b[:2];
    let z: String = "A\0Z";
    when c != "é" { term 1; };
    when z == "A\0B" { term 2; };
    when z::Length != 3 { term 3; };
    when Load#(StringData#(z) as Int + 1, 1) != 0 { term 4; };
    when Load#(StringData#(b) as Int + 1, 1) != 169 { term 5; };
    when b[2:] != "!" { term 6; };
    term b::Length * 10 + CharCount#(b);
};
endprogram measure_text();
"#,
        32,
    );
}

#[test]
fn recursive_counterexamples_execute_before_the_recursive_step() {
    check_range_program(
        include_str!("fixtures/verification_recursive_returns.bv"),
        32,
    );
}

#[test]
fn recursive_base_and_step_execute_at_signed_limits() {
    let src = concat!(
        include_str!("fixtures/verification_induction_positive.bv"),
        r#"
defn observe() -> Int {
    when countdown(0) != 0 || countdown(4) != 0 { term 1; };
    when traverse("") != 0 || traverse("é!") != 3 { term 2; };
    when upper(9223372036854775806) != 1 { term 3; };
    when lower(-9223372036854775807) != 0 { term 4; };
    when two(1) != 1 || two(-1) != 0 { term 5; };
    term 32;
};
endprogram observe();
"#
    );
    check_range_program(src, 32);
}

#[test]
fn recursive_stdlib_counters_and_buffer_identity() {
    check_range_program(
        include_str!("fixtures/verification_recursive_stdlib.bv"),
        32,
    );
}
