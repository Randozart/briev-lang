// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//! H3.4a parity: HIR tail-recursion / tail-loop plans must equal the AST
//! analysis used as a parity control.

use briev_compiler::analysis::tail_recursion::{
    TailRecursionClass, build_tail_loop_plan as ast_loop, build_tail_recursion_plan as ast_tail,
};
use briev_compiler::ast::TopLevel;
use briev_compiler::hir::lower_program;
use briev_compiler::hir::tail_recursion::{
    build_tail_loop_plan as hir_loop, build_tail_plans, build_tail_recursion_plan as hir_tail,
};
use std::path::{Path, PathBuf};

const PROJECT_ROOT: &str = env!("CARGO_MANIFEST_DIR");

fn parse(src: &str) -> Vec<TopLevel> {
    let tokens = briev_compiler::lexer::tokenize(src).expect("tokenize");
    let mut parser = briev_compiler::parser::Parser::new(tokens, src);
    parser.parse_program().expect("parse")
}

fn assert_parity(src: &str, label: &str) {
    let items = parse(src);
    let program = lower_program(&items);
    assert_eq!(
        ast_tail(&items).defns,
        hir_tail(&program).defns,
        "{label}: tail-recursion classes"
    );
    assert_eq!(
        ast_loop(&items).defns,
        hir_loop(&program).defns,
        "{label}: tail-loop set"
    );
}

#[test]
fn curated_tail_recursion_parity() {
    assert_parity(
        "defn f(n: Int) -> Int { when n <= 0 { term 0; }; term f(n - 1); };",
        "direct-tail",
    );
    assert_parity(
        "enum R { Ok(Int), Err(Int) };\n\
         defn f(n: Int) -> Int { when n <= 0 { term 0; }; let r: R = Ok(n); term match r { Ok(x) => f(x - 1) + 1, Err(_) => f(n - 1) }; };",
        "non-tail",
    );
    assert_parity(
        "defn a(n: Int) -> Int { term b(n); };\ndefn b(n: Int) -> Int { term a(n); };\ndefn c(n: Int) -> Int { term n; };",
        "mutual",
    );
    // A statement-level match is still a tail position in both IRs.
    assert_parity(
        "enum E { A, B };\n\
         defn f(n: Int) -> Int { when n <= 0 { term 0; }; let e: E = B(); match e { A => { term 99; }, B => { term f(n - 1); }, }; };",
        "statement-match-tail",
    );
    // A guarded match is a tail path too; the final statement is unreachable
    // only on that path, not at analysis time.
    assert_parity(
        "enum E { A, B };\n\
         defn f(n: Int) -> Int { when n <= 0 { term 0; }; when n > 0 { let e: E = B(); match e { A => { term 99; }, B => { term f(n - 1); }, }; }; term 1; };",
        "guarded-statement-match-tail",
    );
    // A tail-recursive defn with a defer is not loop-lowerable.
    assert_parity(
        "defn g(n: Int) -> Int { defer { let x: Int = 1; }; when n <= 0 { term 0; }; term g(n - 1); };",
        "cleanup",
    );
    // Calls inside a match expression in a let initializer are not in tail
    // position, even though each match arm is the final expression of the
    // match itself.
    assert_parity(
        "enum E { A, B }; defn f(n: Int) -> Int { when n <= 0 { term 0; }; let e: E = B(); let y: Int = match e { A => f(n - 1), B => f(n - 1) }; term y; };",
        "match-expression-in-let",
    );
    // A non-terminating match arm falls through to the statement after the
    // match, which remains a tail position.
    assert_parity(
        "enum E { A, B }; defn f(n: Int) -> Int { when n <= 0 { term 0; }; let e: E = B(); match e { A => { term 99; }, B => { let y: Int = 1; }, }; term f(n - 1); };",
        "match-arm-fallthrough",
    );
    // Cleanup state from one defn must not leak into the following defn.
    assert_parity(
        "defn g(n: Int) -> Int { defer { let x: Int = 1; }; when n <= 0 { term 0; }; term g(n - 1); }; defn f(n: Int) -> Int { when n <= 0 { term 0; }; term f(n - 1); };",
        "cleanup-isolation",
    );
}

#[test]
fn combined_hir_tail_plans_classification_and_eligibility() {
    let src = "defn clean(n: Int) -> Int { when n <= 0 { term 0; }; term clean(n - 1); };\n\
               defn cleanup(n: Int) -> Int { defer { let x: Int = 1; }; when n <= 0 { term 0; }; term cleanup(n - 1); };\n\
               defn nontail(n: Int) -> Int { when n <= 0 { term 0; }; term nontail(n - 1) + 1; };";
    let items = parse(src);
    let program = lower_program(&items);
    let (classes, loops) = build_tail_plans(&program);

    assert_eq!(classes.class("clean"), TailRecursionClass::TailRecursive);
    assert_eq!(classes.class("cleanup"), TailRecursionClass::TailRecursive);
    assert_eq!(
        classes.class("nontail"),
        TailRecursionClass::NonTailRecursive
    );
    assert!(loops.defns.contains("clean"));
    assert!(!loops.defns.contains("cleanup"));
    assert!(!loops.defns.contains("nontail"));
}

fn bv_files(root: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            bv_files(&path, out);
        } else if path.extension().and_then(|e| e.to_str()) == Some("bv") {
            out.push(path);
        }
    }
}

#[test]
fn corpus_tail_recursion_parity() {
    let root = Path::new(PROJECT_ROOT);
    let mut files = Vec::new();
    bv_files(&root.join("tests/tier1"), &mut files);
    bv_files(&root.join("lib/std"), &mut files);
    files.sort();

    let mut compared = 0usize;
    let mut skipped = 0usize;
    let mut mismatches: Vec<String> = Vec::new();

    for path in &files {
        let Ok(source) = std::fs::read_to_string(path) else {
            continue;
        };
        let Ok(items) = std::panic::catch_unwind(|| parse(&source)) else {
            continue;
        };
        let program = lower_program(&items);
        if briev_compiler::hir::unsupported_counts(&program).total() != 0 {
            skipped += 1;
            continue;
        }
        compared += 1;
        let rel = path.strip_prefix(root).unwrap_or(path).display();
        if ast_tail(&items).defns != hir_tail(&program).defns {
            mismatches.push(format!("{rel}: tail-recursion classes"));
        }
        if ast_loop(&items).defns != hir_loop(&program).defns {
            mismatches.push(format!("{rel}: tail-loop set"));
        }
    }

    println!(
        "HIR_TAIL_RECURSION_PARITY compared={compared} skipped_unsupported={skipped} mismatches={}",
        mismatches.len()
    );
    assert!(
        compared >= 100,
        "insufficient tail parity coverage: {compared}"
    );
    assert!(
        mismatches.is_empty(),
        "HIR tail-recursion parity mismatches:\n{}",
        mismatches.join("\n")
    );
}
