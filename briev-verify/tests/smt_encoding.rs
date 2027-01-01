// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
use briev_verify::ast::{BinaryOpKind as Op, Expr, ReflectKind, Type, UnaryOpKind};
use briev_verify::smt::{
    SmtResult, build_contract_query, build_vc_query, encode_identifier_for_proof, is_z3_available,
    prove_smt, prove_smt_formula,
};

fn eq(left: Expr, right: Expr) -> Expr {
    Expr::BinaryOp(Op::Eq, Box::new(left), Box::new(right))
}
fn id(name: &str) -> Expr {
    Expr::Identifier(name.into())
}

#[test]
#[ignore = "requires real Z3; exercised by the encoding gate"]
fn unsupported_forms_cannot_become_proofs() {
    assert!(is_z3_available());
    for post in [
        Expr::If(
            Box::new(Expr::Bool(true)),
            Box::new(Expr::Bool(false)),
            Some(Box::new(Expr::Bool(false))),
        ),
        eq(
            Expr::UnaryOp(UnaryOpKind::BitNot, Box::new(Expr::Decimal(0))),
            Expr::Decimal(0),
        ),
    ] {
        assert!(matches!(
            prove_smt_formula(&build_vc_query(&[], &post), 1000),
            SmtResult::Unknown
        ));
        assert!(matches!(
            prove_smt_formula(&build_contract_query(&post, &[]), 1000),
            SmtResult::Unknown
        ));
        assert!(matches!(prove_smt(&post, &[]), SmtResult::Unknown));
    }
}

#[test]
#[ignore = "requires real Z3; exercised by the encoding gate"]
fn distinct_names_and_self_aliases_have_consistent_declarations() {
    assert!(is_z3_available());
    for (a, b) in [
        ("#Foo", "hash_Foo"),
        ("#Self", "self_var"),
        ("#Self", "b_self"),
        ("α", "v_ceb1"),
    ] {
        assert!(
            matches!(
                prove_smt_formula(&build_vc_query(&[], &eq(id(a), id(b))), 1000),
                SmtResult::Sat(_)
            ),
            "{a} / {b}"
        );
    }
    assert!(matches!(
        prove_smt_formula(&build_vc_query(&[], &eq(id("#Self"), id("#self"))), 1000),
        SmtResult::Unsat
    ));
    assert!(matches!(
        prove_smt_formula(
            &build_contract_query(
                &eq(id("#Self"), id("#self")),
                &[("#Self".into(), Type::int()), ("#self".into(), Type::int())]
            ),
            1000
        ),
        SmtResult::Unsat
    ));
}

#[test]
#[ignore = "requires real Z3; exercised by the encoding gate"]
fn sort_mismatches_fail_closed_and_boolean_equalities_remain_supported() {
    let invalid = eq(Expr::Bool(true), Expr::Decimal(1));
    assert!(matches!(
        prove_smt_formula(&build_vc_query(&[], &invalid), 1000),
        SmtResult::Unknown
    ));
    let valid = eq(Expr::Bool(true), Expr::Bool(true));
    assert!(matches!(
        prove_smt_formula(&build_vc_query(&[], &valid), 1000),
        SmtResult::Unsat
    ));
}

#[test]
#[ignore = "requires real Z3; exercised by the encoding gate"]
fn identifier_contents_cannot_escape_a_declaration() {
    let name = "x) (assert false) ;";
    assert!(matches!(
        prove_smt_formula(&build_vc_query(&[], &eq(id(name), id(name))), 1000),
        SmtResult::Unsat
    ));
}

/// 2026-12-20 (issue #319): length reflection encodes to a synthetic SMT
/// symbol (`len#<shape>`). The VC query builder must declare that symbol too;
/// otherwise Z3 rejects the query as an undeclared constant and every length
/// invariant remains `unknown`.
#[test]
fn length_atoms_are_declared_in_vc_and_contract_queries() {
    let len_s = Expr::Reflect(
        Box::new(id("s")),
        "Length".to_string(),
        ReflectKind::Runtime,
    );
    let len_t = Expr::Reflect(
        Box::new(id("t")),
        "Length".to_string(),
        ReflectKind::Runtime,
    );
    let goal = Expr::BinaryOp(Op::Le, Box::new(len_s.clone()), Box::new(len_t.clone()));

    let len_s_sym = encode_identifier_for_proof("len#s");
    let len_t_sym = encode_identifier_for_proof("len#t");
    let vc = build_vc_query(&[], &goal);
    assert!(
        !vc.contains("briev: unsupported"),
        "length query must be encodable: {vc}"
    );
    assert!(
        vc.contains(&format!("(declare-const {len_s_sym} ")),
        "length symbol for s must be declared: {vc}"
    );
    assert!(
        vc.contains(&format!("(declare-const {len_t_sym} ")),
        "length symbol for t must be declared: {vc}"
    );

    let contract = build_contract_query(
        &goal,
        &[("s".into(), Type::string()), ("t".into(), Type::string())],
    );
    assert!(
        !contract.contains("briev: unsupported"),
        "length over declared parameters must be admitted: {contract}"
    );
    for symbol in [&len_s_sym, &len_t_sym] {
        assert!(
            contract.contains(&format!("(declare-const {symbol} ")),
            "both length symbols must be declared: {contract}"
        );
    }

    // 2027-01-01 #348: the old shared symbol proved byte count equal
    // to scalar count even for UTF-8 é. Both require a declared base.
    let chars = encode_identifier_for_proof("chars#s");
    let char_count = Expr::Call("CharCount#".into(), vec![id("s")], None);
    let char_goal = Expr::BinaryOp(
        Op::Ge,
        Box::new(char_count.clone()),
        Box::new(Expr::Decimal(0)),
    );
    let char_vc = build_vc_query(&[], &char_goal);
    assert!(
        !char_vc.contains("briev: unsupported"),
        "CharCount# must be encodable: {char_vc}"
    );
    assert!(
        char_vc.contains(&format!("(declare-const {chars} ")),
        "CharCount# must declare the character count: {char_vc}"
    );
    assert!(!char_vc.contains(&len_s_sym));
    let mixed = Expr::BinaryOp(Op::Eq, Box::new(char_count), Box::new(len_s));
    for query in [
        build_vc_query(&[], &mixed),
        build_contract_query(&mixed, &[("s".into(), Type::string())]),
    ] {
        for symbol in [&chars, &len_s_sym] {
            assert_eq!(
                query.matches(&format!("(declare-const {symbol} ")).count(),
                1,
                "{query}"
            );
        }
    }
    assert!(build_contract_query(&char_goal, &[]).contains("briev: unsupported"));

    // A length atom whose handle is not a declared parameter is still rejected
    // by the contract-query gate rather than emitted with an undeclared symbol.
    let undeclared = build_contract_query(&goal, &[]);
    assert!(
        undeclared.contains("briev: unsupported"),
        "undeclared length handle must fail closed: {undeclared}"
    );
}
