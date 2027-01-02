// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//! 2026-11-12 (standalone roadmap C1): `--verify-report` writes a
//! machine-readable verdict, including when the gate fails.

use std::path::Path;
use std::process::Command;

fn run(src: &str) -> (i32, String) {
    run_with_modules(src, &[])
}

fn run_with_modules(src: &str, modules: &[(&str, &str)]) -> (i32, String) {
    let dir = tempfile::tempdir().unwrap();
    for (name, src) in modules {
        std::fs::write(dir.path().join(name), src).unwrap();
    }
    let file = dir.path().join("probe.bv");
    std::fs::write(&file, src).unwrap();
    let report = dir.path().join("report.json");
    let status = Command::new(env!("CARGO_BIN_EXE_brievc"))
        .args(["build"])
        .arg(&file)
        .args(["--llvm", "--out"])
        .arg(dir.path().join("out"))
        .args(["--verify-bodies", "--verify-report"])
        .arg(&report)
        .env("BRIEV_HOME", env!("CARGO_MANIFEST_DIR"))
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("spawn brievc");
    assert!(
        report.exists(),
        "report must be written: {}",
        Path::new(&report).display()
    );
    let json = std::fs::read_to_string(&report).unwrap();
    (status.status.code().unwrap_or(-1), json)
}

#[test]
fn report_is_written_for_a_violation_and_a_pass() {
    let (code, json) = run("defn f(a: Int) [a >= 0][term == 0] -> Int { term 5; };");
    assert_ne!(code, 0, "the gate rejects the lying body");
    let value: serde_json::Value = serde_json::from_str(&json).expect("valid JSON");
    let violated = value["violated"].as_array().expect("violated array");
    assert_eq!(violated[0]["name"], "f");

    let (code, json) = run("defn f(a: Int) [a >= 0][term == a + 1] -> Int { term a + 1; };");
    assert_eq!(code, 0, "the honest body passes");
    let value: serde_json::Value = serde_json::from_str(&json).expect("valid JSON");
    assert!(
        value["proven"]
            .as_array()
            .is_some_and(|entries| entries.iter().any(|entry| entry["name"] == "f")),
        "{value}"
    );
    assert_eq!(value["violated"].as_array().map(Vec::len), Some(0));
}

#[test]
fn saved_values_and_current_guard_facts_cannot_authorize_false_proofs() {
    for source in [
        "defn f(x: Int64) [true][term == 0] -> Int64 { let y: Int64 = x; x = 0; term y; };",
        "defn f(x: Int64, y: Int64) [x == 1][term == y] -> Int64 { x = 2; when x == 2 { term x; }; term y; };",
        "defn helper(x: Int64) -> Int64 { let y: Int64 = x; x = 0; term y; }; defn f(x: Int64) [true][term == 0] -> Int64 { term helper(x); };",
    ] {
        let (code, report) = run(source);
        let value: serde_json::Value = serde_json::from_str(&report).unwrap();
        assert_eq!(
            code, 0,
            "input-dependent counterexamples remain advisory: {report}"
        );
        assert!(
            value["proven"]
                .as_array()
                .unwrap()
                .iter()
                .all(|entry| entry["name"] != "f"),
            "{report}"
        );
        assert!(
            value["unproven"]
                .as_array()
                .unwrap()
                .iter()
                .any(|entry| entry["name"] == "f"),
            "{report}"
        );
    }
}

#[test]
fn endpoint_guards_are_safe_and_reversed_false_contracts_are_rejected() {
    let (code, report) = run(
        "defn f(x: Int) [true][term == 0] -> Int { when x > 9223372036854775807 { term 5; }; term 0; };",
    );
    let value: serde_json::Value = serde_json::from_str(&report).unwrap();
    assert_eq!(code, 0, "{report}");
    assert!(
        value["proven"]
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| entry["name"] == "f"),
        "{report}"
    );
    let (code, report) = run("defn f(x: Int) [0 < x][term < 0] -> Int { term x; };");
    let value: serde_json::Value = serde_json::from_str(&report).unwrap();
    assert_eq!(code, 1, "{report}");
    assert!(
        value["violated"]
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| entry["name"] == "f"),
        "{report}"
    );
}

#[test]
fn contract_call_facts_stay_on_their_path_and_capture_the_current_argument() {
    let callee = "defn health_positive(a: Int) [a > 0][term == a && term > 0] -> Int { term a; };";
    for (body, expected) in [
        ("when false { health_positive(x); }; term 0;", 0),
        ("x = 1; term health_positive(x);", 1),
        (
            "when x > 0 && health_positive(x) > 0 { term 0; }; term 0;",
            0,
        ),
        (
            "when x == 0 || health_positive(x) > 0 { term 0; }; term 0;",
            0,
        ),
    ] {
        for (post, should_prove) in [(999, false), (expected, true)] {
            let source = format!(
                "{callee} defn health_caller(x: Int) [x == 0][term == {post}] -> Int {{ {body} }};"
            );
            let (code, report) = run(&source);
            let value: serde_json::Value = serde_json::from_str(&report).unwrap();
            let proven = value["proven"]
                .as_array()
                .unwrap()
                .iter()
                .any(|entry| entry["name"] == "health_caller");
            assert_eq!(proven, should_prove, "{source}\n{report}");
            assert_eq!(code, if should_prove { 0 } else { 1 }, "{source}\n{report}");
            if !should_prove {
                assert!(
                    value["violated"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|entry| entry["name"] == "health_caller"),
                    "{report}"
                );
            }
        }
    }
}

#[test]
fn a_parameter_shadows_a_same_named_global_in_the_verifier_gate() {
    let source = r#"
let position: Int = 0;
defn echo_value(position: Int) [position >= 0][term == position] -> Int {
    term position;
};
defn reads_global(value: Int) [true][term == position] -> Int {
    term position;
};
"#;
    let (code, report) = run(source);
    assert_eq!(code, 0, "skipped global reads are advisory: {report}");
    let value: serde_json::Value = serde_json::from_str(&report).unwrap();
    let proven = value["proven"].as_array().unwrap();
    assert!(
        proven.iter().any(|entry| entry["name"] == "echo_value"),
        "parameter-bound defn must be proven: {report}"
    );
    let skipped = value["skipped"].as_array().unwrap();
    assert!(
        skipped.iter().any(|entry| {
            entry["name"] == "reads_global"
                && entry["reason"]
                    .as_str()
                    .is_some_and(|reason| reason.contains("global position"))
        }),
        "genuine global read must still be skipped: {report}"
    );
    assert!(
        proven.iter().all(|entry| entry["name"] != "reads_global"),
        "genuine global read must not be proven: {report}"
    );
}

/// 2026-12-20 (issue #319): the shipped string classifier loops are convergent
/// txns whose full exit contract is `i == s::Length`. The verifier must infer
/// the inductive counter invariant instead of checking one pass against the
/// exit condition, and the library contracts must remain unchanged.
#[test]
fn string_classifier_loops_keep_their_exit_contracts_and_prove() {
    let string_bv =
        std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("lib/std/string.bv"))
            .expect("read std/string.bv");
    for name in ["txn is_alpha_loop", "txn is_numeric_loop"] {
        let start = string_bv.find(name).expect("classifier loop present");
        let header = &string_bv[start..(start + 220).min(string_bv.len())];
        assert!(
            header.contains("[i < s::Length][i == s::Length]"),
            "{name} must retain its full exit contract: {header}"
        );
    }
    if !briev_verify::smt::is_z3_available() {
        return;
    }
    let source = r#"import "std/string.bv";
let done: Int = 0;
node probe [done == 0][done == 1] {
    println!(is_alpha_str("a1"));
    println!(is_numeric_str("1a"));
    println!(is_alpha_str("ab"));
    println!(is_numeric_str("12"));
    done = 1;
    term;
};
"#;
    let (code, report) = run(source);
    assert_eq!(code, 0, "{report}");
    let value: serde_json::Value = serde_json::from_str(&report).unwrap();
    let proven = value["proven"].as_array().unwrap();
    for obligation in [
        "is_alpha_loop_init",
        "is_alpha_loop_preserve",
        "is_numeric_loop_init",
        "is_numeric_loop_preserve",
    ] {
        assert!(
            proven.iter().any(|entry| entry["name"] == obligation),
            "missing {obligation}: {report}"
        );
    }
    for bucket in ["unproven", "violated"] {
        assert!(
            value[bucket].as_array().unwrap().iter().all(|entry| {
                !entry["name"].as_str().is_some_and(|name| {
                    name.starts_with("is_alpha_loop") || name.starts_with("is_numeric_loop")
                })
            }),
            "{bucket} still treats the convergent exit condition as a one-pass post: {report}"
        );
    }
}

#[test]
fn caller_verdict_tracks_the_current_callee_contract() {
    for (callee, caller, should_prove) in [(1, 1, true), (2, 1, false), (2, 2, true)] {
        let source = format!(
            "defn callee(x: Int) [x > 0][term == {callee}] -> Int {{ term {callee}; }}; defn caller(x: Int) [x > 0][term == {caller}] -> Int {{ term callee(x); }};"
        );
        let (code, report) = run(&source);
        let value: serde_json::Value = serde_json::from_str(&report).expect("valid JSON");
        let proven = value["proven"]
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| entry["name"] == "caller");
        assert_eq!(proven, should_prove, "{source}\n{report}");
        assert_eq!(code == 0, should_prove, "{source}\n{report}");
        if should_prove {
            assert!(
                value["proven"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|entry| entry["name"] == "callee"),
                "{source}\n{report}"
            );
        } else {
            assert!(
                value["violated"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|entry| entry["name"] == "caller"),
                "{source}\n{report}"
            );
        }
    }
}

#[test]
fn boolean_parameters_and_results_share_the_declared_sort() {
    for (source, bucket) in [
        (
            "defn same(x: Bool) [true][term == x] -> Bool { term x; };",
            "proven",
        ),
        (
            "defn same(x: Bool) [x == true][term == true] -> Bool { term x; };",
            "proven",
        ),
        (
            "type Flag: Bool { }; defn same(x: Flag) [true][term == x] -> Flag { term x; };",
            "proven",
        ),
        (
            "defn same(x: Bool, n: Int) [x == true][term == n] -> Int { term n; };",
            "proven",
        ),
        (
            "defn same(x: Bool) [true][term == true] -> Bool { term false; };",
            "violated",
        ),
        (
            "defn same(x: Bool) [true][term == true] -> Bool { term x; };",
            "unproven",
        ),
    ] {
        let (code, report) = run(source);
        let value: serde_json::Value = serde_json::from_str(&report).unwrap();
        let outcomes: Vec<_> = ["proven", "violated", "unproven", "skipped"]
            .into_iter()
            .filter(|key| {
                value[key]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|entry| entry["name"] == "same")
            })
            .collect();
        assert_eq!(outcomes, [bucket], "{source}");
        assert_eq!(code != 0, bucket == "violated", "{source}");
    }
}

fn declaration<'a>(report: &'a serde_json::Value, name: &str) -> &'a serde_json::Value {
    report["declarations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["name"] == name)
        .unwrap_or_else(|| panic!("missing declaration {name}"))
}

#[test]
fn modular_evidence_and_checked_projection_controls() {
    let (code, json) = run(include_str!("fixtures/verification_evidence.bv"));
    let report: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_ne!(code, 0);
    let entry = |name: &str| declaration(&report, name);
    for name in [
        "get",
        "forward",
        "nothing",
        "three",
        "positive",
        "negative",
        "takes_false",
        "ignores",
    ] {
        assert_eq!(entry(name)["proof"], "independent", "{name}");
    }
    for name in [
        "source",
        "reassigned",
        "alias",
        "mutates",
        "other",
        "uses_bad",
        "uses_effect",
    ] {
        assert_eq!(
            entry(name)["obligations"][0]["verdict"],
            "skipped",
            "{name}"
        );
    }
    for name in [
        "wrong_field",
        "wrong_count",
        "wrong_loop",
        "discarded",
        "changed",
    ] {
        assert_eq!(entry(name)["complete"], false);
        assert_eq!(
            entry(name)["obligations"][0]["verdict"],
            "violated",
            "{name}"
        );
    }
    assert_eq!(entry("overflow")["complete"], false);
    assert_eq!(entry("ignores")["facts"][0]["replay"], "unused");
    if !briev_verify::smt::is_z3_available() {
        return;
    }
    for name in [
        "caller",
        "opposite",
        "guard_case",
        "count",
        "early",
        "compound",
    ] {
        assert_eq!(entry(name)["complete"], true, "{name}");
    }
    assert_eq!(entry("wrong")["obligations"][0]["verdict"], "violated");
    assert_eq!(entry("count")["obligations"].as_array().unwrap().len(), 3);
    assert_eq!(entry("early")["obligations"].as_array().unwrap().len(), 4);
    for name in ["even_left", "even_right"] {
        assert_eq!(entry(name)["proof"], "unknown");
        assert!(!entry(name)["unresolved"].as_array().unwrap().is_empty());
    }
    for name in ["sink", "relay"] {
        assert_eq!(entry(name)["proof"], "conditional", "{name}");
    }
    assert_eq!(entry("sink")["facts"][0]["target"], entry("relay")["id"]);
    assert_eq!(entry("sink")["unresolved"][0], entry("source")["id"]);
    assert_eq!(entry("relay")["facts"][0]["replay"], "retained");
}

#[test]
fn private_proof_identities_survive_root_relocation() {
    let source = r#"import { east } from "./east.bv"; import { west } from "./west.bv";"#;
    let modules = [
        (
            "east.bv",
            "defn hidden(x: Int) [true][term == x] -> Int { term x; }; defn east(x: Int) [true][term == x] -> Int { term hidden(x); };",
        ),
        (
            "west.bv",
            "defn hidden(x: Int) [true][term == x] -> Int { term x; }; defn west(x: Int) [true][term == x] -> Int { term hidden(x); };",
        ),
    ];
    let ids = || {
        let (code, json) = run_with_modules(source, &modules);
        assert_eq!(code, 0);
        let report: serde_json::Value = serde_json::from_str(&json).unwrap();
        let hidden: Vec<_> = report["declarations"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|entry| {
                entry["name"].as_str().unwrap().contains("hidden")
                    && matches!(entry["module"].as_str(), Some("east.bv" | "west.bv"))
            })
            .cloned()
            .collect();
        assert_eq!(hidden.len(), 2);
        assert_ne!(hidden[0]["id"], hidden[1]["id"]);
        assert_ne!(hidden[0]["module"], hidden[1]["module"]);
        hidden
    };
    assert_eq!(ids(), ids());
}

#[test]
fn forwarding_cannot_erase_a_getter_precondition() {
    let (code, json) = run("obj Sample { value: Int; };
         defn get(a: Sample) [a.value > 0][term == a.value] -> Int { term a.value; };
         defn forward(a: Sample) [true][term == a.value] -> Int { term get(a); };");
    assert_eq!(code, 0);
    let report: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(declaration(&report, "get")["proof"], "independent");
    let caller = declaration(&report, "forward");
    assert_eq!(caller["complete"], false);
    assert_eq!(caller["proof"], "unknown");
    assert_eq!(caller["obligations"][0]["verdict"], "skipped");
}

#[test]
fn guarded_getter_replays_entry_before_checking_the_callers_post() {
    let (code, json) = run("obj Sample { value: Int; };
         defn get(a: Sample) [a.value > 0][term == a.value] -> Int { term a.value; };
         defn strong(b: Sample) [b.value > 5][term == b.value] -> Int { term get(b); };
         defn weak(b: Sample) [b.value >= 0][term == b.value] -> Int { term get(b); };
         defn bad_post(b: Sample) [b.value > 5][term == 0] -> Int { term get(b); };");
    let report: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(declaration(&report, "strong")["proof"], "independent");
    assert_eq!(declaration(&report, "weak")["proof"], "unknown");
    assert_eq!(
        declaration(&report, "bad_post")["obligations"][0]["verdict"],
        "violated"
    );
    assert_ne!(code, 0);
}

#[test]
fn getter_entry_uses_only_checked_conjunctive_field_facts() {
    let (code, json) = run(
        "obj Sample { value: Int; };
         let other: Sample = Sample(6);
         defn bounded(a: Sample) [0 < a.value && a.value <= 8][term == a.value] -> Int { term a.value; };
         defn ok(b: Sample) [b.value >= 1 && 9 > b.value][term == b.value] -> Int { term bounded(b); };
         defn unrelated(b: Sample) [other.value == 6][term == b.value] -> Int { term bounded(b); };
         defn upper(b: Sample) [b.value > 0][term == b.value] -> Int { term bounded(b); };
         defn either(b: Sample) [b.value == 1 || b.value == 20][term == b.value] -> Int { term bounded(b); };
         defn hole(a: Sample) [a.value != 4][term == a.value] -> Int { term a.value; };
         defn same(b: Sample) [b.value != 4][term == b.value] -> Int { term hole(b); };
         defn includes(b: Sample) [b.value >= 1 && b.value <= 8][term == b.value] -> Int { term hole(b); };
         defn arithmetic(a: Sample) [a.value + 1 > 0][term == a.value] -> Int { term a.value; };
         defn unsupported(b: Sample) [b.value == 1][term == b.value] -> Int { term arithmetic(b); };
         defn reversed(a: Sample) [0 <= a.value][term == a.value] -> Int { term a.value; };
         defn opposite(b: Sample) [b.value <= 0][term == b.value] -> Int { term reversed(b); };
         defn watched(a: Sample) -> Int [a.value > 0][term == a.value] ?[a.value > 4] { term a.value; };
         defn guarded(b: Sample) [b.value > 5][term == b.value] -> Int { term watched(b); };
         defn ceiling(a: Sample) [a.value > 9223372036854775807][term == a.value] -> Int { term a.value; };
         defn maximum(b: Sample) [b.value == 9223372036854775807][term == b.value] -> Int { term ceiling(b); };"
    );
    let report: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(code, 0);
    for name in ["ok", "same"] {
        assert_eq!(declaration(&report, name)["proof"], "independent", "{name}");
    }
    for name in [
        "unrelated",
        "upper",
        "either",
        "includes",
        "unsupported",
        "opposite",
        "guarded",
        "maximum",
    ] {
        let caller = declaration(&report, name);
        assert_eq!(caller["proof"], "unknown", "{name}");
        assert_eq!(caller["obligations"][0]["verdict"], "skipped", "{name}");
    }
}

#[test]
fn scoped_contract_reads_preserve_the_field_and_detect_false_claims() {
    let (code,json)=run("obj Sample { value: Int; };
        defn block_read(a: Sample) [true][{ term == a.value }] -> Int { term a.value; };
        defn pattern_read(a: Sample) [true][match a.value { x => term == x }] -> Int { term a.value; };
        defn wild_read(a: Sample) [true][match a.value { _ => term == a.value }] -> Int { term a.value; };
        defn local_read(a: Sample) [true][{ let v: Int = a.value; term == v }] -> Int { term a.value; };
        defn bad_read(a: Sample) [true][match a.value { x => { term != x } }] -> Int { term a.value; };");
    let report: serde_json::Value = serde_json::from_str(&json).unwrap();
    for name in ["block_read", "pattern_read", "wild_read", "local_read"] {
        assert_eq!(declaration(&report, name)["proof"], "independent", "{name}");
    }
    assert_eq!(
        declaration(&report, "bad_read")["obligations"][0]["verdict"],
        "violated"
    );
    assert_ne!(code, 0);
}

#[test]
fn guarded_field_contracts_select_the_first_true_arm() {
    let (code, json) = run(
        "obj Sample { value: Int; };
         defn ordered(a: Sample) [true][match a.value { x when x > 0 => term > 0, x when x >= 0 => term == x, _ => term < 0 }] -> Int { term a.value; };
         defn overlap(a: Sample) [true][match a.value { _ when a.value >= 0 => term >= 0, y when y == 1 => false, _ => term < 0 }] -> Int { term a.value; };
         defn always_wrong(a: Sample) [true][match a.value { x when true => term != x, _ => true }] -> Int { term a.value; };
         defn wrong(a: Sample) [true][match a.value { x when x >= 0 => term > 0, _ => term < 0 }] -> Int { term a.value; };
         defn fall(a: Sample) [true][match a.value { x when x > 0 => term > 0, _ => term < 0 }] -> Int { term a.value; };
         defn second(a: Sample) [true][match a.value { x when x > 0 => term > 0, x when x >= 0 => term != x, _ => term < 0 }] -> Int { term a.value; };",
    );
    let report: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_ne!(code, 0);
    assert_eq!(
        declaration(&report, "always_wrong")["obligations"][0]["verdict"],
        "violated"
    );
    if briev_verify::smt::is_z3_available() {
        for name in ["ordered", "overlap"] {
            assert_eq!(declaration(&report, name)["proof"], "independent", "{name}");
        }
    }
    // A counterexample at zero is input-dependent and remains advisory.
    for name in ["wrong", "fall", "second"] {
        assert_eq!(
            declaration(&report, name)["obligations"][0]["verdict"],
            "unproven",
            "{name}"
        );
    }
}

#[test]
fn compound_guards_preserve_order_and_predicate_structure() {
    let (code, json) = run("obj Sample { value: Int; };
         defn nested_ok(a: Sample) [true][match a.value {
             x when x > 0 && (x < 10 || x == 20) => term > 0 && !(term >= 10 && term != 20),
             _ => term <= 0 || (term >= 10 && term != 20)
         }] -> Int { term a.value; };
         defn first_hit(a: Sample) [true][match a.value {
             x when !(x <= 0) => term > 0,
             x when x > 0 && (x < 10 || x == 20) => term != x,
             _ => term <= 0
         }] -> Int { term a.value; };
         defn negative(a: Sample) [true][match a.value {
             x when x > 0 && (x < 10 || x == 20) => term == x,
             x when x > 0 => term != x,
             _ => term <= 0
         }] -> Int { term a.value; };
         defn always_bad(a: Sample) [true][match a.value {
             x when !false && true => term != x,
             _ => true
         }] -> Int { term a.value; };");
    let report: serde_json::Value = serde_json::from_str(&json).unwrap();
    // At ten the second guard selects a false claim. The verdict is advisory.
    assert_eq!(
        declaration(&report, "negative")["obligations"][0]["verdict"],
        "unproven"
    );
    assert_eq!(
        declaration(&report, "always_bad")["obligations"][0]["verdict"],
        "violated"
    );
    assert_ne!(code, 0);
    if briev_verify::smt::is_z3_available() {
        for name in ["nested_ok", "first_hit"] {
            assert_eq!(declaration(&report, name)["proof"], "independent", "{name}");
        }
    }
}

#[test]
fn literal_field_patterns_require_both_equality_and_guard() {
    let (code, json) = run("obj Sample { value: Int; };
         defn zero(a: Sample) [true][match a.value {
             0 => term == 0, _ => term != 0
         }] -> Int { term a.value; };
         defn retry(a: Sample) [true][match a.value {
             1 when a.value > 2 => false, 1 => term == 1, _ => term != 1
         }] -> Int { term a.value; };
         defn overlap(a: Sample) [true][match a.value {
             1 when true => term == 1, 1 => false, _ => term != 1
         }] -> Int { term a.value; };
         defn missed(a: Sample) [true][match a.value {
             1 when true => true, _ => false
         }] -> Int { term a.value; };
         defn bad_guard(a: Sample) [true][match a.value {
             1 when false => true, 1 => false, _ => true
         }] -> Int { term a.value; };
         defn unsupported(a: Sample) [true][match a.value + 1 {
             1..3 => term > 0, _ => true
         }] -> Int { term a.value; };");
    let report: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(code, 0);
    for name in ["missed", "bad_guard"] {
        assert_eq!(
            declaration(&report, name)["obligations"][0]["verdict"],
            "unproven",
            "{name}"
        );
    }
    assert_eq!(
        declaration(&report, "unsupported")["obligations"][0]["verdict"],
        "skipped"
    );
    if briev_verify::smt::is_z3_available() {
        for name in ["zero", "retry", "overlap"] {
            assert_eq!(declaration(&report, name)["proof"], "independent", "{name}");
        }
    }
}

#[test]
fn field_ranges_preserve_endpoints_guards_and_empty_intervals() {
    let (code, json) = run("obj Sample { value: Int; };
        defn bounds(a: Sample) [true][match a.value {
            1..3 => term >= 1 && term < 3, _ => term < 1 || term >= 3
        }] -> Int { term a.value; };
        defn guarded(a: Sample) [true][match a.value {
            1..=3 when a.value != 2 => term != 2,
            1..=3 => term == 2, _ => term < 1 || term > 3
        }] -> Int { term a.value; };
        defn empty_ranges(a: Sample) [true][match a.value {
            2..2 => false, 3..1 => false, 4..=2 => false, _ => true
        }] -> Int { term a.value; };
        defn maximum(a: Sample) [true][match a.value {
            9223372036854775807..=9223372036854775807 => term == 9223372036854775807,
            _ => term != 9223372036854775807
        }] -> Int { term a.value; };
        defn open_edge(a: Sample) [true][match a.value {
            1..3 => true, 3 => false, _ => true
        }] -> Int { term a.value; };
        defn closed_edge(a: Sample) [true][match a.value {
            1..=3 => term < 3, _ => true
        }] -> Int { term a.value; };");
    let report: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(code, 0);
    for name in ["open_edge", "closed_edge"] {
        assert_eq!(
            declaration(&report, name)["obligations"][0]["verdict"],
            "unproven",
            "{name}"
        );
    }
    if briev_verify::smt::is_z3_available() {
        for name in ["bounds", "guarded", "empty_ranges", "maximum"] {
            assert_eq!(declaration(&report, name)["proof"], "independent", "{name}");
        }
    }
}

#[test]
fn checked_measures_and_bound_parameters_respect_effects_and_units() {
    let (code, json) = run(include_str!("fixtures/verification_measures.bv"));
    let report: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_ne!(code, 0);
    let entry = |name: &str| declaration(&report, name);
    for name in ["size", "names", "bytes", "chars", "keep"] {
        assert_eq!(entry(name)["proof"], "independent", "{name}");
    }
    for name in ["false_bytes", "false_count"] {
        assert_eq!(
            entry(name)["obligations"][0]["verdict"],
            "violated",
            "{name}"
        );
    }
    for name in ["discarded", "cyclic", "unmet", "consumed"] {
        assert_eq!(
            entry(name)["obligations"][0]["verdict"],
            "skipped",
            "{name}"
        );
    }
    for name in ["same", "bad_bound"] {
        assert_eq!(
            entry(name)["obligations"][0]["verdict"],
            "unproven",
            "{name}"
        );
    }
    if briev_verify::smt::is_z3_available() {
        assert_eq!(entry("dyn")["proof"], "independent");
    }
}

#[test]
fn dependency_evidence_excludes_unused_facts_and_identifies_cycles() {
    let (_, json) = run(include_str!("fixtures/verification_evidence.bv"));
    let report: serde_json::Value = serde_json::from_str(&json).unwrap();
    let entry = |name: &str| declaration(&report, name);
    let edges = entry("source")["reverse_edges"].as_array().unwrap();
    assert_eq!(edges.len(), 1);
    assert_eq!(edges[0]["from"], entry("relay")["id"]);
    assert_eq!(edges[0]["fact_index"], 0);
    assert_eq!(edges[0]["replay"], "retained");
    assert_eq!(entry("sink")["diagnostics"], serde_json::json!([]));
    for name in ["even_left", "even_right"] {
        let p = entry(name);
        assert_eq!(p["proof"], "unknown");
        let d = &p["diagnostics"][0];
        assert_eq!(d["code"], "proof.dependency_cycle");
        assert_eq!(d["target"], p["id"]);
        assert_eq!(d["declaration_id"], p["id"]);
        assert_eq!(d["status"], "unknown");
    }
}

#[test]
fn measure_versions_require_preservation_on_every_loop_path() {
    let (code, json) = run(include_str!("fixtures/verification_loop_measures.bv"));
    let report: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_ne!(code, 0);
    let entry = |name: &str| declaration(&report, name);
    for name in [
        "counted",
        "zero",
        "nested",
        "disjoint",
        "replaced",
        "text_replace",
        "bool_write",
        "unrelated_bound",
        "discarded_unknown",
        "discarded_clock",
    ] {
        assert_eq!(entry(name)["proof"], "independent", "{name}");
    }
    for name in ["stale", "bad_loop", "wrong_parameter"] {
        assert_eq!(
            entry(name)["obligations"][0]["verdict"],
            "violated",
            "{name}"
        );
    }
    for name in [
        "loop_write",
        "indirect_write",
        "alias_write",
        "shadow",
        "exits",
        "unknown_bound",
        "unknown_call",
        "hidden_write",
        "nondeterministic",
        "volatile_pair",
        "syscall_pair",
    ] {
        assert_eq!(
            entry(name)["obligations"][0]["verdict"],
            "skipped",
            "{name}"
        );
    }
}

#[test]
fn collection_counts_follow_checked_operations() {
    let (code, json) = run(include_str!("fixtures/verification_collection_counts.bv"));
    let report: serde_json::Value = serde_json::from_str(&json).unwrap();
    let entry = |name: &str| declaration(&report, name);
    for name in [
        "size_int",
        "mixed_growth",
        "max_walk",
        "count_scalar",
        "mixed_slice",
        "resize_copy",
        "size_row",
        "last_int",
        "last_row",
        "walk_rows",
        "appended",
        "removed",
        "sliced",
        "empty_slice",
        "updated_slice",
        "append_twice",
        "remove_last",
        "bounds_early",
        "empty_walk",
    ] {
        assert_eq!(entry(name)["proof"], "independent", "{}", entry(name));
    }
    for name in ["walk_rows", "empty_walk", "max_walk"] {
        let obligations = entry(name)["obligations"].as_array().unwrap();
        for phase in ["init", "preserve", "exit"] {
            assert!(
                obligations.iter().any(|o| {
                    o["name"] == format!("{name}_{phase}") && o["verdict"] == "proven"
                })
            );
        }
    }
    assert_eq!(code, 1);
    assert!(report["violated"].as_array().unwrap().iter().any(|v| {
        v["name"] == "wrong_append" && v["reason"].as_str().unwrap().contains("term = 1")
    }));
    for name in ["wrong_append", "past_end"] {
        assert_eq!(entry(name)["obligations"][0]["verdict"], "violated");
    }
    assert_eq!(
        entry("overflow_count")["obligations"][0]["verdict"],
        "unproven"
    );
    assert!(
        entry("wrong_early")["obligations"]
            .as_array()
            .unwrap()
            .iter()
            .any(|o| { o["name"] == "wrong_early_return_loop" && o["verdict"] != "proven" })
    );
    for name in [
        "stale_count",
        "mixed_shrink",
        "inclusive_empty",
        "outside_read",
        "shadow_walk",
        "resize_view",
        "backward_slice",
        "stale_call",
        "invalid_index",
        "changed_rows",
        "underflow_pop",
        "invalid_slice",
        "strided",
        "view_write",
        "lookalike",
    ] {
        assert_eq!(
            entry(name)["obligations"][0]["verdict"],
            "skipped",
            "{}",
            entry(name)
        );
    }
}

#[test]
fn aggregate_measures_follow_bindings_and_reject_ambiguous_writes() {
    let (code, json) = run(include_str!("fixtures/verification_aggregate_measures.bv"));
    let report: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_ne!(code, 0);
    let entry = |name: &str| declaration(&report, name);
    for name in [
        "independent_list",
        "disjoint_element",
        "alias_chain",
        "separate_alias",
        "same_alias",
        "alias_after_replace",
        "text_copy",
    ] {
        assert_eq!(entry(name)["proof"], "independent", "{name}");
    }
    for name in [
        "wrong_list",
        "wrong_alias",
        "wrong_target",
        "stale_alias",
        "replace_alias",
    ] {
        assert_eq!(
            entry(name)["obligations"][0]["verdict"],
            "violated",
            "{name}"
        );
    }
    for name in [
        "bad_index",
        "dynamic_slot",
        "effectful_slot",
        "loop_replace",
    ] {
        assert_eq!(
            entry(name)["obligations"][0]["verdict"],
            "skipped",
            "{name}"
        );
    }
}

#[test]
fn replacements_and_helper_stores_require_live_binding_and_slot_evidence() {
    let (code, json) = run(include_str!("fixtures/verification_alias_lifetimes.bv"));
    let report: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_ne!(code, 0);
    let entry = |name: &str| declaration(&report, name);
    for name in [
        "dead",
        "last_copy",
        "loop_store",
        "many",
        "dead_after_loop",
        "live_third",
        "live_bound",
        "old_slot",
        "copied_again",
    ] {
        assert_eq!(entry(name)["proof"], "independent", "{name}");
    }
    for name in ["stale", "wrong_count", "wrong_return", "nested_wrong"] {
        assert_eq!(
            entry(name)["obligations"][0]["verdict"],
            "violated",
            "{name}"
        );
    }
    for name in [
        "too_short",
        "unknown_rhs",
        "shortened",
        "partial_store",
        "below_zero",
        "new_slot",
        "nested_effect",
        "nested_cycle",
    ] {
        assert_eq!(
            entry(name)["obligations"][0]["verdict"],
            "skipped",
            "{name}"
        );
    }
}

#[test]
fn helper_writes_follow_each_actual_through_every_call_edge() {
    let (code, json) = run(include_str!("fixtures/verification_formal_writes.bv"));
    let report: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_ne!(code, 0);
    let entry = |name: &str| declaration(&report, name);
    for name in [
        "asymmetric",
        "reordered",
        "same_actual",
        "duplicate_long",
        "edge_shared",
        "live_versions",
        "loop_pair",
    ] {
        assert_eq!(entry(name)["proof"], "independent", "{name}");
    }
    assert_eq!(
        entry("wrong_formal")["obligations"][0]["verdict"],
        "violated"
    );
    for name in [
        "bad_order",
        "duplicate_short",
        "short_second",
        "edge_union",
        "edge_union_reverse",
        "pair_cycle",
        "pair_unknown",
        "literal_arg",
        "stale_version",
    ] {
        assert_eq!(
            entry(name)["obligations"][0]["verdict"],
            "skipped",
            "{name}"
        );
    }
}

#[test]
fn mixed_calls_check_scalar_evaluation_and_sequence_slots_separately() {
    let (code, json) = run(include_str!("fixtures/verification_mixed_arguments.bv"));
    let report: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_ne!(code, 0);
    let entry = |name: &str| declaration(&report, name);
    for name in [
        "first_scalar",
        "scalar_copy",
        "local_scalar",
        "both_sequences",
        "repeated",
        "read_only",
        "bool_input",
        "loop_input",
    ] {
        assert_eq!(entry(name)["proof"], "independent", "{name}");
    }
    assert_eq!(
        entry("wrong_count")["obligations"][0]["verdict"],
        "violated"
    );
    for name in [
        "short_second",
        "short_repeated",
        "unused_effect",
        "unsafe_copy",
        "hidden_effect",
        "unknown_value",
        "index_input",
        "recursive_input",
    ] {
        assert_eq!(
            entry(name)["obligations"][0]["verdict"],
            "skipped",
            "{name}"
        );
    }
}

#[test]
fn different_sequence_types_keep_their_own_bounds_and_measures() {
    let (code, json) = run(include_str!(
        "fixtures/verification_heterogeneous_sequences.bv"
    ));
    let report: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_ne!(code, 0);
    let entry = |name: &str| declaration(&report, name);
    for name in [
        "both",
        "backwards",
        "shared_edge",
        "copy_ok",
        "direct_ok",
        "loop_ok",
        "byte_length",
        "characters",
    ] {
        assert_eq!(entry(name)["proof"], "independent", "{name}");
    }
    for name in ["wrong_receiver", "wrong_chars"] {
        assert_eq!(
            entry(name)["obligations"][0]["verdict"],
            "violated",
            "{name}"
        );
    }
    for name in [
        "too_short",
        "second_edge",
        "first_edge",
        "direct_short",
        "opaque",
        "recursive",
    ] {
        assert_eq!(
            entry(name)["obligations"][0]["verdict"],
            "skipped",
            "{name}"
        );
    }
}

#[test]
fn signed_order_proofs_respect_wrapping_and_zero_factors() {
    let (code, json) = run(include_str!("fixtures/verification_wrapping_order.bv"));
    let report: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_ne!(code, 0);
    let entry = |name: &str| declaration(&report, name);
    for name in ["bounded", "bounded_sum", "bounded_product", "safe_mask"] {
        assert_eq!(entry(name)["proof"], "independent", "{name}");
    }
    for name in ["overflow_explicit", "zero_product"] {
        assert_eq!(
            entry(name)["obligations"][0]["verdict"],
            "violated",
            "{name}"
        );
    }
    for name in [
        "overflow_scalar",
        "unchecked_ge",
        "unchecked_mono",
        "unchecked_product",
        "negative_limit",
        "masked_wrap",
        "variable_zero",
        "negative_sum",
    ] {
        assert_eq!(
            entry(name)["obligations"][0]["verdict"],
            "unproven",
            "{name}"
        );
    }
}

#[test]
fn word_order_requires_nonwrapping_bounds() {
    let (code, json) = run(
        "defn increment(n: Int) [n >= 0][term > 0] -> Int { term n + 1; };
         defn maximum(n: Int) [n == 9223372036854775807][term > 0] -> Int { term n + 1; };
         defn safe(n: Int) [n >= 0 && n < 9223372036854775807][term > 0] -> Int { term n + 1; };
         defn doubling(n: Int) [n >= 0][term >= n] -> Int { term n * 2; };
         defn bounded(n: Int) [n >= 0 && n <= 12][term >= n] -> Int { term n * 2; };",
    );
    let report: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_ne!(code, 0);
    for (name, expected) in [
        ("increment", "unproven"),
        ("maximum", "violated"),
        ("safe", "proven"),
        ("doubling", "unproven"),
        ("bounded", "proven"),
    ] {
        let entry = declaration(&report, name);
        assert_eq!(entry["obligations"][0]["verdict"], expected, "{entry}");
    }
}

#[test]
fn exact_text_observations_require_valid_versions_and_byte_bounds() {
    let (code, json) = run(include_str!("fixtures/verification_text.bv"));
    let report: serde_json::Value = serde_json::from_str(&json).unwrap();
    let entry = |name: &str| declaration(&report, name);
    for name in [
        "text_empty",
        "text_concat",
        "text_chars",
        "text_part",
        "text_prefix",
        "text_byte",
        "text_nul",
        "text_same_len",
        "text_first",
        "text_nul_len",
        "text_after_zero",
        "text_suffix",
        "text_empty_slice",
        "text_preserved",
        "text_rebind",
        "text_nested",
        "text_direct",
    ] {
        assert_eq!(entry(name)["proof"], "independent", "{}", entry(name));
    }
    assert_eq!(code, 1);
    for (name, witness) in [("text_wrong", "term = 1"), ("text_wrong_len", "term = 0")] {
        assert_eq!(entry(name)["obligations"][0]["verdict"], "violated");
        assert!(
            report["violated"]
                .as_array()
                .unwrap()
                .iter()
                .any(|v| v["name"] == name && v["reason"].as_str().unwrap().contains(witness))
        );
    }
    for name in [
        "text_end",
        "text_invalid",
        "text_split",
        "text_overflow",
        "text_cast",
        "text_wide",
        "text_mutated",
        "text_reverse",
        "text_stride",
        "text_negative",
        "text_wrapped",
        "text_transitive",
        "text_opaque",
        "text_unknown",
        "text_store",
        "text_zero",
    ] {
        assert_eq!(
            entry(name)["obligations"][0]["verdict"],
            "skipped",
            "{}",
            entry(name)
        );
    }
}

#[test]
fn repeated_text_doubling_stops_before_materializing_unbounded_content() {
    let doubling = |name: &str, count: usize, expected: usize| {
        let steps = "a = a + a;".repeat(count);
        format!(
            r#"defn {name}() [true][term == {expected}] -> Int {{
            let a: String = "A"; {steps} term a::Length;
        }};"#
        )
    };
    let src = doubling("bounded", 64, 1) + &doubling("small", 4, 16);
    let (code, json) = run(&src);
    let report: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(code, 0);
    assert_eq!(declaration(&report, "small")["proof"], "independent");
    assert_eq!(
        declaration(&report, "bounded")["obligations"][0]["verdict"],
        "skipped"
    );
}

#[test]
fn induction_requires_all_bases_entry_and_signed_progress() {
    let (code, json) = run(concat!(
        include_str!("fixtures/verification_induction_positive.bv"),
        include_str!("fixtures/verification_induction.bv")
    ));
    let report: serde_json::Value = serde_json::from_str(&json).unwrap();
    let entry = |name: &str| declaration(&report, name);
    assert_eq!(code, 1);
    let solver = briev_verify::smt::is_z3_available();
    for name in ["countdown", "walk", "upper", "lower", "two"] {
        let p = entry(name);
        if solver {
            assert_eq!(p["proof"], "independent", "{p}");
            assert_eq!(p["induction"]["partial_correctness"], "proven");
            assert_eq!(p["induction"]["termination"], "proven");
            assert_eq!(p["facts"].as_array().unwrap().len(), 0);
        } else {
            assert_eq!(p["proof"], "unknown", "{p}");
            assert!(p.get("induction").is_none());
        }
    }
    let caller = entry("traverse");
    assert_eq!(
        caller["proof"],
        if solver { "independent" } else { "conditional" }
    );
    assert_eq!(caller["facts"][0]["target"], entry("walk")["id"]);
    assert_eq!(caller["facts"][0]["replay"], "retained");
    for name in [
        "stuck",
        "wrap",
        "failed",
        "skip_max",
        "under",
        "changed",
        "unstable",
        "nested",
        "frozen",
        "unchecked",
        "left_a",
        "right_a",
    ] {
        let p = entry(name);
        assert_eq!(p["proof"], "unknown", "{p}");
        assert!(p.get("induction").is_none());
    }
    for name in ["wrong", "bad_second"] {
        assert_eq!(entry(name)["obligations"][0]["verdict"], "violated");
    }
}

#[test]
fn reachable_recursive_returns_have_executable_witnesses() {
    let (code, json) = run(include_str!("fixtures/verification_recursive_returns.bv"));
    let report: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(code, 1);
    let failures = report["violated"].as_array().unwrap();
    assert_eq!(failures.len(), 3, "{failures:?}");
    for (name, args, term) in [
        ("line_number_loop", r#""", 0, 0, -1"#, 0),
        ("common_prefix_loop", r#""", "", -1, -1"#, -1),
        ("common_suffix_loop", r#""", "", -1, -1"#, -1),
    ] {
        let witness = format!("{name}({args}) returns term = {term}");
        assert!(
            failures
                .iter()
                .any(|v| v["name"] == name && v["reason"].as_str().unwrap().contains(&witness)),
            "{failures:?}"
        );
    }
}
