// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//! H3.5 parity: HIR coll grow-guard / pre-grow proofs must equal the AST ones.

use briev_compiler::analysis::coll_length::{
    analyze as ast_analyze, analyze_pregrow as ast_pregrow,
};
use briev_compiler::ast::TopLevel;
use briev_compiler::hir::coll_length::{
    analyze as hir_analyze, analyze_pregrow as hir_pregrow,
    analyze_state_receivers as hir_state_receivers,
};
use briev_compiler::hir::lower_program;
use std::path::{Path, PathBuf};

const PROJECT_ROOT: &str = env!("CARGO_MANIFEST_DIR");

fn parse(src: &str) -> Vec<TopLevel> {
    let tokens = briev_compiler::lexer::tokenize(src).expect("tokenize");
    let mut parser = briev_compiler::parser::Parser::new(tokens, src);
    parser.parse_program().expect("parse")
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

fn compare(src: &str) -> Vec<String> {
    let items = parse(src);
    let program = lower_program(&items);
    let mut bad = Vec::new();
    let a = ast_analyze(&items);
    let h = hir_analyze(&program);
    if a != h {
        bad.push(format!("safe pairs ast={a:?} hir={h:?}"));
    }
    let ap = ast_pregrow(&items);
    let hp = hir_pregrow(&program);
    if ap != hp {
        bad.push(format!("pregrow ast={ap:?} hir={hp:?}"));
    }
    bad
}

#[test]
fn curated_coll_length_parity() {
    let src = "coll obj Q { data: Ptr<Int>; };\n\
               let q: Q = [0];\n\
               let count: Int = 0;\n\
               node work [count < N][count == N] {\n\
                 ~<- q;\n\
                 q <- count;\n\
                 count = count + 1;\n\
                 term;\n\
               };";
    let bad = compare(src);
    assert!(
        bad.is_empty(),
        "HIR coll-length parity:\n{}",
        bad.join("\n")
    );
}

#[test]
fn corpus_coll_length_parity() {
    let root = Path::new(PROJECT_ROOT);
    let mut files = Vec::new();
    bv_files(&root.join("benchmarks"), &mut files);
    bv_files(&root.join("tests/tier1"), &mut files);
    bv_files(&root.join("lib/std"), &mut files);
    files.sort();
    let mut compared = 0usize;
    let mut skipped = 0usize;
    let mut mismatches = Vec::new();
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
        let rel = path
            .strip_prefix(root)
            .unwrap_or(path)
            .display()
            .to_string();
        for b in compare(&source) {
            mismatches.push(format!("{rel}: {b}"));
        }
    }
    println!(
        "HIR_COLL_LENGTH_PARITY compared={compared} skipped_unsupported={skipped} mismatches={}",
        mismatches.len()
    );
    assert!(
        mismatches.is_empty(),
        "HIR coll-length mismatches:\n{}",
        mismatches.join("\n")
    );
}

// 2026-12-14: exercise length and returned values beyond the initial
// capacity. Keep until both emission routes share native execution tests.
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn guarded_loop_evaluates_prefix_once_and_keeps_extracted_locals() {
    use std::process::Command;
    let root = Path::new(PROJECT_ROOT);
    let work = tempfile::tempdir().unwrap();
    let fixture = work.path().join("guard.bv");
    let queue = r#"
import { List } from "std/collections.bv";

let N: Int = get_env_int!("BOUND");
let seed: Int = get_env_int!("SEED");
let count: Int = 0;
let checksum: Int = 0;
let queue: List<Int> = [];

node work [count < N][count == N] {
    queue <- seed + count;
    let item: Int; item ~<- queue;
    checksum = checksum + item;
    count = count + 1;

    when count == N {
        println!(checksum);
    };

    term;
};
 "#;
    let effects = r#"
let N: Int = get_env_int!("BOUND");
let count: Int = 0;
node work [count < N][count == N] {
    println!(count);
    count = count + 1;
    when count == N { println!(count); };
    term;
};
"#;
    for hir in ["0", "1"] {
        for (source, bound, expected) in [
            (effects, "3", "0\n1\n2\n3\n"),
            (queue, "1", "7\n"),
            (queue, "11", "132\n"),
        ] {
            std::fs::write(&fixture, source).unwrap();
            let output = Command::new(env!("CARGO_BIN_EXE_brievc"))
                .current_dir(root)
                .env("BRIEV_HOME", root)
                .env("BRIEV_HIR_EMIT", hir)
                .arg("build")
                .arg(&fixture)
                .args(["--stdlib-path", "lib", "--config-dir", "config", "--out"])
                .arg(work.path())
                .output()
                .unwrap();
            assert!(output.status.success(), "{output:?}");
            let result = Command::new("timeout")
                .arg("10")
                .arg(work.path().join("guard"))
                .env("BOUND", bound)
                .env("SEED", "7")
                .output()
                .unwrap();
            assert!(result.status.success(), "{result:?}");
            assert_eq!(
                result.stdout,
                expected.as_bytes(),
                "HIR={hir} bound={bound}"
            );
        }
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn native_destructive_extraction_updates_length_before_return() {
    use std::process::Command;
    let root = Path::new(PROJECT_ROOT);
    let work = tempfile::tempdir().unwrap();
    let fixture = work.path().join("drain.bv");
    let source = r#"
import { List } from "std/collections.bv";
let q: List<Int> = [42];
let got: Int = 0;
let count: Int = 0;
node work [count < 33][count == 33] {
    got ~<- q;
    when count == 0 { println!(got); println!(q.Count#()); };
    q <- count;
    count = count + 1;
    when count == 33 { println!(got); println!(q.Count#()); };
    term;
};
"#;
    for hir in ["0", "1"] {
        for empty in [false, true] {
            let input = if empty {
                source.replace("[42]", "[]")
            } else {
                source.to_owned()
            };
            std::fs::write(&fixture, input).unwrap();
            let output = Command::new(env!("CARGO_BIN_EXE_brievc"))
                .current_dir(root)
                .env("BRIEV_HOME", root)
                .env("BRIEV_HIR_EMIT", hir)
                .arg("build")
                .arg(&fixture)
                .args(["--stdlib-path", "lib", "--config-dir", "config", "--out"])
                .arg(work.path())
                .output()
                .unwrap();
            assert!(output.status.success(), "{output:?}");
            let result = Command::new("timeout")
                .arg("10")
                .arg(work.path().join("drain"))
                .output()
                .unwrap();
            if empty {
                use std::os::unix::process::ExitStatusExt;
                assert_eq!(result.status.signal(), Some(4), "{result:?}");
            } else {
                assert!(result.status.success(), "{result:?}");
                assert_eq!(result.stdout, b"42\n0\n31\n1\n");
            }
        }
    }
}

#[test]
fn only_proven_extractions_can_balance_a_push() {
    for (binding, arrow, extra, expected) in [
        ("", "~<-", "", true),
        ("", "<-", "", false),
        ("op ExtractFrom: peek(#Rh);", "~<-", "", false),
        ("", "~<-", "r <- 2;", false),
    ] {
        let sibling = if extra.is_empty() {
            ""
        } else {
            "let r: Q = [1];"
        };
        let src = format!(
            "coll obj Q {{ data: Ptr<Int>; {binding} }};
             let q: Q = [0];
             {sibling}
             node work [true][true] {{
                 {arrow} q;
                 q <- 1;
                 {extra}
                 term;
             }};"
        );
        let items = parse(&src);
        let ast = ast_analyze(&items);
        let hir = hir_analyze(&lower_program(&items));
        assert_eq!(ast, hir, "{src}");
        assert_eq!(
            ast.contains(&("work".into(), "Q".into())),
            expected,
            "{src}"
        );
    }
}

#[test]
fn same_type_state_receivers_keep_conservative_proofs() {
    for (binding, writer_target, good_ops, other_ops, expected) in [
        (
            "",
            None,
            "~<- good; good <- 1;",
            "~<- other; other <- 1;",
            true,
        ),
        (
            "",
            Some("other"),
            "~<- good; good <- 1;",
            "~<- other; other <- 1;",
            false,
        ),
        (
            "",
            Some("good"),
            "~<- good; good <- 1;",
            "~<- other; other <- 1;",
            false,
        ),
        (
            "op ExtractFrom: peek(#Rh);",
            None,
            "~<- good; good <- 1;",
            "~<- other; other <- 1;",
            false,
        ),
        ("", None, "~<- good; good <- 1;", "other <- 1;", false),
        (
            "",
            None,
            "~<- good; good <- 1;",
            "other <- 1; ~<- other;",
            true,
        ),
        (
            "",
            None,
            "~<- good; good <- 1;",
            "~<- other; ~<- other; other <- 1;",
            true,
        ),
    ] {
        let writer = match writer_target {
            Some(target) => {
                format!("node writer [true][true] {{ {target} <- 1; term; }};")
            }
            None => String::new(),
        };
        let src = format!(
            "coll obj Q {{ data: Ptr<Int>; {binding} }};
             let good: Q = [0];
             let other: Q = [0];
             node work [true][true] {{
                 {good_ops}
                 {other_ops}
                 term;
             }};
             {writer}"
        );
        let items = parse(&src);
        let ast = ast_analyze(&items);
        assert_eq!(ast, hir_analyze(&lower_program(&items)), "{src}");
        assert_eq!(
            ast.contains(&("work".into(), "Q".into())),
            expected,
            "{src}"
        );
    }
}

#[test]
fn alias_cannot_bypass_same_type_sibling_veto() {
    let src = r#"
coll obj Q { data: Ptr<Int>; };
let good: Q = [0];
let other: Q = [0];
node work [beginprogram][true] {
    ~<- good; good <- 1;
    let alias: Q = other;
    alias <- 1;
    term;
};
"#;
    let items = parse(src);
    let ast = ast_analyze(&items);
    assert_eq!(ast, hir_analyze(&lower_program(&items)), "{src}");
    assert!(!ast.contains(&("work".into(), "Q".into())), "{src}");
}

#[test]
fn shadowing_cannot_erase_same_type_sibling_veto() {
    let src = r#"
coll obj Q { data: Ptr<Int>; };
let good: Q = [0];
let other: Q = [0];
node work [beginprogram][true] {
    ~<- good; good <- 1;
    other <- 1;
    let other: Q = [0];
    ~<- other; other <- 1;
    term;
};
"#;
    let items = parse(src);
    let ast = ast_analyze(&items);
    assert_eq!(ast, hir_analyze(&lower_program(&items)), "{src}");
    assert!(!ast.contains(&("work".into(), "Q".into())), "{src}");
}

#[test]
fn pregrow_requires_an_unambiguous_local_name() {
    for (name, expected) in [("other", None), ("fresh", Some(21))] {
        let pushes = format!("{name} <- 1;\n").repeat(20);
        let src = format!(
            r#"
coll obj Q {{ data: Ptr<Int>; }};
coll obj R {{ data: Ptr<Int>; }};
let other: Q = [0];
node work [beginprogram][true] {{
    let {name}: R = [0];
    {pushes}
    term;
}};
"#
        );
        let items = parse(&src);
        let ast = ast_pregrow(&items);
        let hir = hir_pregrow(&lower_program(&items));
        assert_eq!(ast, hir, "{src}");
        assert_eq!(
            ast.get(&("work".into(), name.into())).copied(),
            expected,
            "{src}"
        );
    }
}

#[test]
fn declared_grow_op_disqualifies_local_pregrow() {
    let pushes = "fresh <- 1;\n".repeat(20);
    let src = format!(
        r#"
coll obj R {{ data: Ptr<Int>; op Grow: peek(#Rh); }};
node work [beginprogram][true] {{
    let fresh: R = [0];
    {pushes}
    term;
}};
"#
    );
    let items = parse(&src);
    let ast = ast_pregrow(&items);
    let hir = hir_pregrow(&lower_program(&items));
    assert_eq!(ast, hir, "{src}");
    assert_eq!(
        ast.get(&("work".into(), "fresh".into())).copied(),
        None,
        "{src}"
    );
}

#[test]
fn same_type_veto_is_scoped_to_collection_type() {
    let src = r#"
coll obj Q { data: Ptr<Int>; };
coll obj R { data: Ptr<Int>; };
let good: Q = [0];
let bad: R = [0];
node work [beginprogram][true] {
    ~<- good; good <- 1;
    bad <- 1;
    term;
};
"#;
    let items = parse(src);
    let ast = ast_analyze(&items);
    assert_eq!(ast, hir_analyze(&lower_program(&items)), "{src}");
    assert!(ast.contains(&("work".into(), "Q".into())), "{src}");
    assert!(!ast.contains(&("work".into(), "R".into())), "{src}");
}

#[test]
fn receiver_diagnostic_precedes_conservative_type_veto() {
    let src = r#"
coll obj Q { data: Ptr<Int>; };
let good: Q = [0];
let other: Q = [0];
node work [beginprogram][true] {
    ~<- good; good <- 1;
    let alias: Q = other;
    alias <- 1;
    term;
};
"#;
    let items = parse(src);
    let program = lower_program(&items);
    assert!(
        !hir_analyze(&program).contains(&("work".into(), "Q".into())),
        "{src}"
    );
    let receivers = hir_state_receivers(&program);
    assert!(receivers.contains(&("work".into(), "good".into())), "{src}");
    assert!(
        !receivers.contains(&("work".into(), "other".into())),
        "{src}"
    );
    assert!(
        !receivers.contains(&("work".into(), "alias".into())),
        "{src}"
    );
}

#[test]
fn receiver_diagnostic_preserves_shadowing_suppression() {
    let src = r#"
coll obj Q { data: Ptr<Int>; };
let good: Q = [0];
let other: Q = [0];
node work [beginprogram][true] {
    ~<- good; good <- 1;
    other <- 1;
    let other: Q = [0];
    ~<- other; other <- 1;
    term;
};
"#;
    let items = parse(src);
    let program = lower_program(&items);
    assert!(
        !hir_analyze(&program).contains(&("work".into(), "Q".into())),
        "{src}"
    );
    let receivers = hir_state_receivers(&program);
    assert!(receivers.contains(&("work".into(), "good".into())), "{src}");
    assert!(
        !receivers.contains(&("work".into(), "other".into())),
        "{src}"
    );
}

#[test]
fn state_receiver_candidate_survives_shared_same_type_sibling() {
    let src = r#"
coll obj Q { data: Ptr<Int>; };
let good: Q = [0];
let bad: Q = [0];
node work [beginprogram][true] {
    ~<- good; good <- 1;
    ~<- bad; bad <- 1;
    term;
};
node writer_a [beginprogram][true] {
    bad <- 1;
    term;
};
node writer_b [beginprogram][true] {
    bad <- 1;
    term;
};
"#;
    let items = parse(src);
    let program = lower_program(&items);
    let ast = ast_analyze(&items);
    let hir = hir_analyze(&program);
    assert_eq!(ast, hir, "{src}");
    assert!(!hir.contains(&("work".into(), "Q".into())), "{src}");
    let receivers = hir_state_receivers(&program);
    assert!(receivers.contains(&("work".into(), "good".into())), "{src}");
    assert!(!receivers.contains(&("work".into(), "bad".into())), "{src}");
}
