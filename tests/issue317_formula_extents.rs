//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//

#![cfg(all(target_os = "linux", target_arch = "x86_64"))]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn brievc() -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_brievc"));
    cmd.env("BRIEV_HOME", root());
    cmd
}

fn build(source: &str, mode: &str) -> (tempfile::TempDir, std::process::Output) {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("probe.bv");
    fs::write(&input, source).unwrap();
    let result = brievc()
        .env("BRIEV_HIR_EMIT", mode)
        .arg("build")
        .arg(&input)
        .arg("--out")
        .arg(dir.path())
        .output()
        .unwrap();
    (dir, result)
}

fn run_probe(dir: &Path) -> std::process::Output {
    Command::new(dir.join("probe")).output().unwrap()
}

#[test]
fn formula_extents_match_literal_and_named_extents_in_every_declaration_form() {
    let source = r#"
const N: Int = 4;
const SCALED: Int = N * 2;
const SHIFTED: Int = 1 << 3;
let top: Int[(N + 1) * 2];
let shifted: Int[SHIFTED];
struct Holder { data: Int[SCALED + N]; }
let held: Holder;
defn length_of(a: Int[N * 2]) -> Int { term a::Length; };
defn length_field(h: Holder) -> Int { term h.data::Length; };
defn make() -> (Int[SCALED]) [true][result::Length == SCALED] {
    let buf: Int[SCALED];
    term buf;
};
defn keep_contract(x: Int) -> Int [x > 0][result == x] { term x; };
node start [beginprogram][true] {
    let local: Int[N * 2];
    let literal: Int[8];
    let initialized: Int[N * 2] = [1, 2, 3, 4, 5, 6, 7, 8];
    println!(top::Length);
    println!(local::Length);
    println!(literal::Length);
    println!(shifted::Length);
    println!(initialized::Length);
    println!(initialized[7]);
    println!(length_of(local));
    println!(held.data::Length);
    println!(length_field(held));
    println!(make()::Length);
    println!(keep_contract(3));
    endprogram 0;
}
"#;
    for mode in ["0", "1"] {
        let (dir, compiled) = build(source, mode);
        assert!(
            compiled.status.success(),
            "{mode}: {}",
            String::from_utf8_lossy(&compiled.stderr)
        );
        let result = run_probe(dir.path());
        assert!(result.status.success(), "{mode}: {result:?}");
        assert_eq!(
            result.stdout, b"10\n8\n8\n8\n8\n8\n8\n12\n12\n8\n3\n",
            "{mode}"
        );
    }
}

#[test]
fn formula_extents_resolve_imports_and_out_of_order_constants() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("extents.bv"),
        r#"
export const BASE: Int = 3;
export const DOUBLE: Int = BASE * 2;
export defn imported() -> Int {
    let a: Int[DOUBLE + 1];
    term a::Length;
}
"#,
    )
    .unwrap();
    let input = dir.path().join("probe.bv");
    fs::write(
        &input,
        r#"
import { imported, DOUBLE } from "extents.bv";
const BASE: Int = 7;
const MN: Int = M * N;
const M: Int = 2;
const N: Int = 3;
let local: Int[BASE * 2];
let chain: Int[MN + 1];
let imported_dim: Int[DOUBLE + 1];
node start [beginprogram][true] {
    println!(local::Length);
    println!(chain::Length);
    println!(imported_dim::Length);
    println!(imported());
    endprogram 0;
}
"#,
    )
    .unwrap();
    let compiled = brievc()
        .arg("build")
        .arg(&input)
        .arg("--out")
        .arg(dir.path())
        .output()
        .unwrap();
    assert!(
        compiled.status.success(),
        "{}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    let result = Command::new(dir.path().join("probe")).output().unwrap();
    assert!(result.status.success(), "{result:?}");
    assert_eq!(result.stdout, b"14\n7\n7\n7\n");
}

#[test]
fn invalid_formula_dimensions_are_rejected() {
    let cases = [
        (
            "unknown",
            "let a: Int[UNKNOWN * 2];\nnode start [beginprogram][true] { endprogram 0; }\n",
        ),
        (
            "unresolved name",
            "let a: Int[N];\nnode start [beginprogram][true] { endprogram 0; }\n",
        ),
        (
            "runtime parameter",
            "defn bad(n: Int) -> Int { let a: Int[n * 2]; term a::Length; };\nnode start [beginprogram][true] { endprogram 0; }\n",
        ),
        (
            "non-const top-level let",
            "let N: Int = 4;\nlet a: Int[N * 2];\nnode start [beginprogram][true] { endprogram 0; }\n",
        ),
        (
            "cyclic constants",
            "const A: Int = B + 1;\nconst B: Int = A + 1;\nlet a: Int[A * 2];\nnode start [beginprogram][true] { endprogram 0; }\n",
        ),
        (
            "runtime call",
            "defn dim() -> Int { term 4; };\nlet a: Int[dim() * 2];\nnode start [beginprogram][true] { endprogram 0; }\n",
        ),
        (
            "non-positive result",
            "let a: Int[2 - 2];\nnode start [beginprogram][true] { endprogram 0; }\n",
        ),
    ];
    for (label, source) in cases {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("probe.bv");
        fs::write(&input, source).unwrap();
        let result = brievc().arg("check").arg(&input).output().unwrap();
        assert!(!result.status.success(), "{label} must be rejected");
        let stderr = String::from_utf8_lossy(&result.stderr);
        assert!(
            stderr.contains("invalid array dimensions") || stderr.contains("array dimension"),
            "{label}: unexpected diagnostic: {stderr}"
        );
        assert!(
            stderr.contains("positive compile-time integer constant")
                || stderr.contains("positive compile-time"),
            "{label}: diagnostic must name the compile-time requirement: {stderr}"
        );
    }
}

#[test]
fn formula_extents_run_through_the_reference_interpreter() {
    use briev_compiler::errors::RuntimeError;
    use briev_compiler::interpreter::Interpreter;
    use briev_compiler::reactor::Reactor;

    let source = r#"
const N: Int = 4;
defn total_len(xs: Int[N * 2], ys: Int[N + 1]) -> Int {
    term xs::Length + ys::Length;
};
node entry [beginprogram][true] {
    let a: Int[N * 2] = [1, 2, 3, 4, 5, 6, 7, 8];
    let b: Int[N + 1] = [1, 2, 3, 4, 5];
    endprogram total_len(a, b);
};
"#;
    let opts = briev_compiler::pipeline::BuildOptions {
        file_path: "issue317_interpreter.bv".to_string(),
        ..Default::default()
    };
    let (resolved, _universe) =
        briev_compiler::pipeline::compile_to_typed(&opts.file_path, source, &opts)
            .expect("formula extents must typecheck");
    let mut interp = Interpreter::new();
    interp.load_program(&resolved);
    interp.seed_inits(&resolved).expect("seed inits");
    for item in &resolved {
        if let briev_compiler::ast::TopLevel::Statement(stmt) = item {
            interp.exec_stmt(stmt).expect("seed statement");
        }
    }
    let mut reactor = Reactor::new();
    reactor.build_from_program(&resolved);
    loop {
        match reactor.run(&mut interp) {
            Ok(true) => {}
            Ok(false) => panic!("interpreter reached equilibrium without endprogram"),
            Err(RuntimeError::ProgramExit(value)) => {
                assert_eq!(value.as_i64(), Some(13));
                break;
            }
            Err(error) => panic!("interpreter runtime error: {error:?}"),
        }
    }
}
