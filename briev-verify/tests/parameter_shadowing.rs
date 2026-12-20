// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//! Lexical binders shadow top-level globals in the verifier's state-free
//! admission gate; genuine global reads remain outside the model.
use briev_verify::ast::{
    BinaryOpKind as Op, Contract, Definition, Expr, Statement, TopLevel, Type,
};
use briev_verify::domain::ScalarModel;
use briev_verify::verify::{BodyReport, verify_bodies_with_types};

fn id(name: &str) -> Expr {
    Expr::Identifier(name.into())
}

fn number(value: i64) -> Expr {
    Expr::Decimal(value)
}

fn binary(op: Op, left: Expr, right: Expr) -> Expr {
    Expr::BinaryOp(op, Box::new(left), Box::new(right))
}

fn global_let(name: &str) -> TopLevel {
    TopLevel::Statement(Box::new(Statement::Let {
        name: name.into(),
        names: vec![name.into()],
        ty: Some(Type::int()),
        expr: Some(number(0)),
        modifiers: vec![],
    }))
}

fn defn(name: &str, parameters: &[&str], pre: Expr, post: Expr, body: Vec<Statement>) -> TopLevel {
    let mut definition = Definition::prover_defn(name, Contract::proven(pre, post), body);
    definition.parameters = parameters
        .iter()
        .map(|name| ((*name).to_string(), Type::int()))
        .collect();
    TopLevel::Definition(definition)
}

fn verify(items: &[TopLevel]) -> BodyReport {
    verify_bodies_with_types(items, &|_| ScalarModel::SignedWord { bits: 64 })
}

fn assert_proven(report: &BodyReport, name: &str) {
    assert!(
        report.proven.iter().any(|entry| entry == name),
        "expected `{name}` to be proven: {report:?}"
    );
    assert!(
        report.skipped.iter().all(|entry| !entry.starts_with(name)),
        "unexpected skip for `{name}`: {report:?}"
    );
}

fn assert_global_skip(report: &BodyReport, name: &str, global: &str) {
    let expected = format!("{name}: global {global} is outside the state-free model");
    assert!(
        report.skipped.iter().any(|entry| entry == &expected),
        "expected global skip `{expected}`: {report:?}"
    );
    assert!(
        report.proven.iter().all(|entry| entry != name),
        "a genuine global read must not be proven: {report:?}"
    );
}

#[test]
fn parameter_shadows_a_same_named_global_in_contract_and_body() {
    let items = [
        global_let("position"),
        defn(
            "echo_value",
            &["position"],
            binary(Op::Ge, id("position"), number(0)),
            binary(Op::Eq, id("term"), id("position")),
            vec![Statement::Term(Some(id("position")))],
        ),
    ];
    let report = verify(&items);
    assert_proven(&report, "echo_value");
}

#[test]
fn local_shadowing_let_hides_a_global_after_its_initializer() {
    let items = [
        global_let("position"),
        defn(
            "local_shadow",
            &[],
            Expr::Bool(true),
            binary(Op::Eq, id("term"), number(5)),
            vec![
                Statement::Let {
                    name: "position".into(),
                    names: vec!["position".into()],
                    ty: Some(Type::int()),
                    expr: Some(number(5)),
                    modifiers: vec![],
                },
                Statement::Term(Some(id("position"))),
            ],
        ),
    ];
    let report = verify(&items);
    assert_proven(&report, "local_shadow");
}

#[test]
fn genuine_global_read_is_still_skipped() {
    let items = [
        global_let("position"),
        defn(
            "reads_global",
            &["value"],
            Expr::Bool(true),
            binary(Op::Eq, id("term"), id("position")),
            vec![Statement::Term(Some(id("position")))],
        ),
    ];
    let report = verify(&items);
    assert_global_skip(&report, "reads_global", "position");
}

#[test]
fn a_shadowing_let_initializer_still_reads_the_outer_global() {
    let items = [
        global_let("position"),
        defn(
            "reads_before_shadow",
            &[],
            Expr::Bool(true),
            binary(Op::Eq, id("term"), number(1)),
            vec![
                Statement::Let {
                    name: "position".into(),
                    names: vec!["position".into()],
                    ty: Some(Type::int()),
                    expr: Some(binary(Op::Add, id("position"), number(1))),
                    modifiers: vec![],
                },
                Statement::Term(Some(id("position"))),
            ],
        ),
    ];
    let report = verify(&items);
    assert_global_skip(&report, "reads_before_shadow", "position");
}

#[test]
fn a_guard_local_does_not_shadow_a_later_outer_read() {
    let items = [
        global_let("position"),
        defn(
            "guard_scope",
            &["flag"],
            Expr::Bool(true),
            binary(Op::Eq, id("term"), number(0)),
            vec![
                Statement::Guarded(
                    binary(Op::Gt, id("flag"), number(0)),
                    vec![
                        Statement::Let {
                            name: "position".into(),
                            names: vec!["position".into()],
                            ty: Some(Type::int()),
                            expr: Some(number(5)),
                            modifiers: vec![],
                        },
                        Statement::Term(Some(id("position"))),
                    ],
                ),
                Statement::Term(Some(id("position"))),
            ],
        ),
    ];
    let report = verify(&items);
    assert_global_skip(&report, "guard_scope", "position");
}

#[test]
fn parameter_shadowing_also_applies_inside_a_guard_body() {
    let items = [
        global_let("position"),
        defn(
            "guard_parameter_return",
            &["flag", "position"],
            Expr::Bool(true),
            binary(Op::Eq, id("term"), id("position")),
            vec![
                Statement::Guarded(
                    binary(Op::Gt, id("flag"), number(0)),
                    vec![Statement::Term(Some(id("position")))],
                ),
                Statement::Term(Some(id("position"))),
            ],
        ),
    ];
    let report = verify(&items);
    assert_proven(&report, "guard_parameter_return");
}

#[test]
fn parameter_shadowing_preserves_helper_summaries() {
    let items = [
        global_let("position"),
        defn(
            "identity",
            &["position"],
            Expr::Bool(true),
            binary(Op::Eq, id("term"), id("position")),
            vec![Statement::Term(Some(id("position")))],
        ),
        defn(
            "caller",
            &["value"],
            Expr::Bool(true),
            binary(Op::Eq, id("term"), id("value")),
            vec![Statement::Term(Some(Expr::Call(
                "identity".into(),
                vec![id("value")],
                None,
            )))],
        ),
    ];
    let report = verify(&items);
    assert_proven(&report, "identity");
    assert_proven(&report, "caller");
}
