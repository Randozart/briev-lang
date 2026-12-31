// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//! Condition tables lower to guarded wildcard matches. The body prover must
//! execute their first-match semantics instead of skipping them as generic
//! unsupported expressions.
use briev_verify::ast::{
    BinaryOpKind as Op, Contract, Definition, Expr, MatchArm, Pattern, Statement, TopLevel, Type,
};
use briev_verify::domain::ScalarModel;
use briev_verify::verify::{BodyReport, verify_bodies_with_types};

fn id(name: &str) -> Expr {
    Expr::Identifier(name.into())
}

fn number(value: i64) -> Expr {
    Expr::Decimal(value)
}

fn bin(op: Op, left: Expr, right: Expr) -> Expr {
    Expr::BinaryOp(op, Box::new(left), Box::new(right))
}

fn block(statements: Vec<Statement>) -> Expr {
    Expr::Block(statements)
}

fn term(value: Expr) -> Statement {
    Statement::Term(Some(value))
}

fn arm(guard: Option<Expr>, body: Expr) -> MatchArm {
    MatchArm {
        pattern: Pattern::Wildcard,
        guard,
        body: Box::new(body),
    }
}

fn table(arms: Vec<MatchArm>) -> Statement {
    Statement::Expression(Expr::Match(Box::new(number(0)), arms))
}

fn defn(name: &str, params: &[&str], pre: Expr, post: Expr, body: Vec<Statement>) -> TopLevel {
    let mut definition = Definition::prover_defn(name, Contract::proven(pre, post), body);
    definition.parameters = params
        .iter()
        .map(|param| ((*param).to_string(), Type::int()))
        .collect();
    TopLevel::Definition(definition)
}

fn verify(items: &[TopLevel]) -> BodyReport {
    verify_bodies_with_types(items, &|_| ScalarModel::SignedWord { bits: 64 })
}

fn proven(report: &BodyReport, name: &str) -> bool {
    report.proven.iter().any(|entry| entry == name)
}

fn skipped_for(report: &BodyReport, name: &str, needle: &str) -> bool {
    report
        .skipped
        .iter()
        .any(|entry| entry.starts_with(&format!("{name}:")) && entry.contains(needle))
}

#[test]
fn issue_320_condition_table_with_term_arms_is_proven() {
    let arms = vec![
        arm(
            Some(bin(Op::Eq, id("x"), number(0))),
            block(vec![term(number(1))]),
        ),
        arm(None, block(vec![term(number(0))])),
    ];
    let post = bin(
        Op::Or,
        bin(Op::Eq, id("term"), number(0)),
        bin(Op::Eq, id("term"), number(1)),
    );
    let report = verify(&[defn(
        "table",
        &["x"],
        Expr::Bool(true),
        post,
        vec![table(arms)],
    )]);
    assert!(proven(&report, "table"), "{report:?}");
    assert!(report.violated.is_empty(), "{report:?}");
    assert!(report.skipped.is_empty(), "{report:?}");
}

#[test]
fn first_true_arm_wins_and_later_arms_never_authorize_a_false_post() {
    let arms = vec![
        arm(Some(Expr::Bool(true)), block(vec![term(number(1))])),
        arm(Some(Expr::Bool(true)), block(vec![term(number(2))])),
        arm(None, block(vec![term(number(3))])),
    ];
    let report = verify(&[defn(
        "first_wins",
        &[],
        Expr::Bool(true),
        bin(Op::Eq, id("term"), number(2)),
        vec![table(arms)],
    )]);
    assert!(!proven(&report, "first_wins"), "{report:?}");
    assert!(
        report
            .violated
            .iter()
            .any(|entry| entry.starts_with("first_wins:")),
        "the selected first arm must refute term == 2: {report:?}"
    );
}

#[test]
fn repeated_guard_second_arm_is_unreachable() {
    let arms = vec![
        arm(
            Some(bin(Op::Gt, id("x"), number(0))),
            block(vec![term(number(1))]),
        ),
        arm(
            Some(bin(Op::Gt, id("x"), number(0))),
            block(vec![term(number(2))]),
        ),
        arm(None, block(vec![term(number(0))])),
    ];
    let post = bin(
        Op::Or,
        bin(Op::Eq, id("term"), number(0)),
        bin(Op::Eq, id("term"), number(1)),
    );
    let report = verify(&[defn(
        "overlap",
        &["x"],
        Expr::Bool(true),
        post,
        vec![table(arms)],
    )]);
    // arm 1 returns 1; arm 2 is guarded by !(x > 0) && (x > 0); the fallback
    // is reachable for x <= 0 and returns 0. Both feasible arms satisfy the
    // postcondition, and the unreachable second arm must not add a term-2 path.
    assert!(proven(&report, "overlap"), "{report:?}");
    assert!(report.violated.is_empty(), "{report:?}");
}

#[test]
fn selected_guard_facts_reach_the_arm_postcondition() {
    let arms = vec![
        arm(
            Some(bin(Op::Ge, id("x"), number(0))),
            block(vec![term(id("x"))]),
        ),
        arm(None, block(vec![term(number(0))])),
    ];
    let report = verify(&[defn(
        "guard_fact",
        &["x"],
        Expr::Bool(true),
        bin(Op::Ge, id("term"), number(0)),
        vec![table(arms)],
    )]);
    assert!(proven(&report, "guard_fact"), "{report:?}");
    assert!(report.violated.is_empty(), "{report:?}");
}

#[test]
fn selected_arm_fallthrough_assignments_reach_the_next_statement() {
    let body = vec![
        Statement::Let {
            name: "y".into(),
            names: vec!["y".into()],
            ty: Some(Type::int()),
            expr: Some(number(0)),
            modifiers: vec![],
        },
        table(vec![
            arm(
                Some(bin(Op::Ge, id("x"), number(0))),
                block(vec![Statement::Assign(id("y"), number(1))]),
            ),
            arm(None, block(vec![Statement::Assign(id("y"), number(2))])),
        ]),
        term(id("y")),
    ];
    let report = verify(&[defn(
        "fallthrough",
        &["x"],
        bin(Op::Ge, id("x"), number(0)),
        bin(Op::Eq, id("term"), number(1)),
        body,
    )]);
    assert!(proven(&report, "fallthrough"), "{report:?}");
    assert!(report.violated.is_empty(), "{report:?}");
}

#[test]
fn non_wildcard_match_patterns_remain_explicit_skips() {
    let arms = vec![MatchArm {
        pattern: Pattern::Literal(number(0)),
        guard: None,
        body: Box::new(block(vec![term(number(1))])),
    }];
    let report = verify(&[defn(
        "pattern_match",
        &["x"],
        Expr::Bool(true),
        bin(Op::Eq, id("term"), number(1)),
        vec![table(arms)],
    )]);
    assert!(skipped_for(&report, "pattern_match", "non-wildcard"));
    assert!(!proven(&report, "pattern_match"), "{report:?}");
}

#[test]
fn value_position_match_remains_an_explicit_skip() {
    let arms = vec![arm(Some(Expr::Bool(true)), number(1)), arm(None, number(0))];
    let body = vec![term(Expr::Match(Box::new(number(0)), arms))];
    let report = verify(&[defn(
        "value_match",
        &[],
        Expr::Bool(true),
        bin(Op::Eq, id("term"), number(1)),
        body,
    )]);
    assert!(skipped_for(
        &report,
        "value_match",
        "outside a statement position"
    ));
    assert!(!proven(&report, "value_match"), "{report:?}");
}

fn partial(body: Vec<Statement>) -> BodyReport {
    verify(&[defn(
        "partial",
        &["x"],
        bin(Op::Ge, id("x"), number(0)),
        bin(Op::Ge, id("term"), number(0)),
        body,
    )])
}

fn opaque() -> Expr {
    Expr::Call("unknown".into(), vec![id("x")], None)
}

#[test]
fn independent_returns_survive_blocked_calls() {
    let bad = term(number(-1));
    let blocked = Statement::Guarded(opaque(), vec![term(number(1))]);
    let first = Statement::Guarded(bin(Op::Eq, id("x"), number(0)), vec![bad.clone()]);
    let nested = Statement::Guarded(
        bin(Op::Gt, id("x"), number(0)),
        vec![bad.clone(), blocked.clone()],
    );
    for body in [
        vec![first.clone(), term(number(0))],
        vec![first, blocked, term(number(0))],
        vec![nested, term(number(0))],
        vec![
            Statement::Guarded(bin(Op::Gt, id("x"), number(0)), vec![term(opaque())]),
            bad.clone(),
        ],
        vec![table(vec![
            arm(
                Some(bin(Op::Gt, id("x"), number(0))),
                block(vec![term(opaque())]),
            ),
            arm(None, block(vec![bad])),
        ])],
    ] {
        let r = partial(body);
        assert_eq!(r.violated.len(), 1, "{r:?}");
        assert!(r.skipped.is_empty() && r.proven.is_empty(), "{r:?}");
    }
}

#[test]
fn blocked_paths_neither_prove_nor_create_counterexamples() {
    let bad = term(number(-1));
    let unknown = term(opaque());
    for body in [
        vec![
            Statement::Guarded(bin(Op::Eq, id("x"), number(0)), vec![term(number(1))]),
            unknown.clone(),
        ],
        vec![
            Statement::Guarded(bin(Op::Lt, id("x"), number(0)), vec![bad.clone()]),
            unknown.clone(),
        ],
        vec![
            Statement::Guarded(opaque(), vec![bad.clone()]),
            term(number(0)),
        ],
        vec![unknown.clone(), bad.clone()],
        vec![table(vec![
            arm(Some(opaque()), block(vec![unknown])),
            arm(None, block(vec![bad])),
        ])],
    ] {
        let r = partial(body);
        assert!(skipped_for(&r, "partial", "no value summary"), "{r:?}");
        assert!(r.violated.is_empty() && r.proven.is_empty(), "{r:?}");
    }
}
