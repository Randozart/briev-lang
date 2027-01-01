//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//
use super::super::tests::parse_raw_items;
use super::*;
use crate::type_universe::TypeUniverse;

#[test]
fn scalar_contract_requires_each_checked_occurrence() {
    let mut items = parse_raw_items(
        "obj Sample { value: Int; };
         defn get(a: Sample) -> Int [a.value > 0][term == a.value && term == a.value] ?[a.value > 4] { term a.value; };",
    );
    let TopLevel::Definition(d) = &mut items[1] else {
        panic!()
    };
    let w = d.contract.watchdog.as_mut().unwrap();
    w.fallback = Some(Box::new(Expr::Field(
        Box::new(Expr::Identifier("a".into())),
        "value".into(),
    )));
    let universe = TypeUniverse::new();
    let model = BodyTypeModel::new(&items, &universe, 64);
    let (program, origins) =
        crate::hir::lower::lower_checked_with_origins(&items, &universe).unwrap();
    let project =
        |p: &HirProgram| Projections::new(&items, p, &origins, &model).project(1, &items[1]);
    let Some(TopLevel::Definition(result)) = project(&program) else {
        panic!("valid projection")
    };
    for n in 0..5 {
        let mut changed = program.clone();
        invalidate_receiver(&mut changed, n);
        assert!(project(&changed).is_none(), "unchecked occurrence {n}");
    }
    let fallback = result.contract.watchdog.unwrap().fallback.unwrap();
    assert!(ident(&fallback, &result.parameters[0].0));
}

#[test]
fn contract_ids_cannot_alias_body_ids() {
    let items = parse_raw_items("defn f(a: Int) [a > 0][term == a] -> Int { term a; };");
    let (mut program, _) =
        crate::hir::lower::lower_checked_with_origins(&items, &TypeUniverse::new()).unwrap();
    let c = &mut program.callables[0];
    crate::hir::verify::verify_single_callable(c).unwrap();
    c.contract.as_mut().unwrap().post.id = c.body.node;
    assert!(
        crate::hir::verify::verify_single_callable(c)
            .unwrap_err()
            .contains("duplicate NodeId")
    );
    assert!(
        crate::hir::verify::verify(&program)
            .unwrap_err()
            .contains("duplicate NodeId")
    );
}

fn invalidate_receiver(changed: &mut HirProgram, n: usize) {
    let contract = changed.callables[0].contract.as_mut().unwrap();
    let mut index = 0;
    let watch = contract.watchdog.as_mut().unwrap();
    for root in [
        &mut contract.pre,
        &mut contract.post,
        &mut watch.condition,
        watch.fallback.as_mut().unwrap(),
    ] {
        crate::hir::walk::walk_expr_mut(root, &mut |e| {
            if let E::Field { receiver, .. } = &mut e.kind {
                if index == n {
                    receiver.ty = None;
                }
                index += 1;
            }
        });
    }
    assert_eq!(index, 5);
}

#[test]
fn original_contract_precedes_literal_specialization() {
    let items = parse_raw_items(
        "const limit: Int = 5;
         obj Sample { value: Int; };
         defn get(a: Sample) [a.value > limit][term > limit] -> Int { term a.value; };",
    );
    let universe = TypeUniverse::new();
    let model = BodyTypeModel::new(&items, &universe, 64);
    let (program, origins) =
        crate::hir::lower::lower_checked_with_origins(&items, &universe).unwrap();
    let projections = Projections::new(&items, &program, &origins, &model);
    let mut forged = items[2].clone();
    let TopLevel::Definition(d) = &mut forged else {
        panic!()
    };
    let Expr::BinaryOp(_, _, right) = &mut d.contract.pre_condition else {
        panic!()
    };
    **right = Expr::Decimal(6);
    assert!(projections.project(2, &forged).is_none());
    let report = super::super::verify_checked_bodies_in_universe(&items, &universe, 64).unwrap();
    assert!(
        report.proven.iter().any(|name| name == "get"),
        "{:?}",
        report.skipped
    );
}

#[test]
fn nested_reads_follow_child_edges_and_reject_shadowing() {
    use crate::ast::{MatchArm, Pattern, UnaryOpKind};
    let mut items = parse_raw_items(
        "obj Sample { value: Int; };
        defn get(a: Sample) [true][term == a.value] -> Int { term a.value; };",
    );
    let field = Expr::Field(Box::new(Expr::Identifier("a".into())), "value".into());
    let predicate = Expr::BinaryOp(
        BinaryOpKind::Gt,
        Box::new(field.clone()),
        Box::new(Expr::Decimal(0)),
    );
    let condition = Expr::UnaryOp(UnaryOpKind::Not, Box::new(predicate.clone()));
    let universe = TypeUniverse::new();
    let project = |items: &[TopLevel]| {
        let model = BodyTypeModel::new(items, &universe, 64);
        let (program, origins) =
            crate::hir::lower::lower_checked_with_origins(items, &universe).unwrap();
        Projections::new(items, &program, &origins, &model).project(1, &items[1])
    };
    let choose = |pattern| {
        Expr::Match(
            Box::new(field.clone()),
            vec![MatchArm {
                pattern,
                guard: Some(predicate.clone()),
                body: Box::new(predicate.clone()),
            }],
        )
    };
    for (pre, valid) in [
        (
            Expr::If(
                Box::new(condition),
                Box::new(predicate.clone()),
                Some(Box::new(Expr::Bool(false))),
            ),
            true,
        ),
        (choose(Pattern::Wildcard), true),
        (choose(Pattern::Binding("a".into())), false),
        (Expr::Identifier("a".into()), false),
        (Expr::Identifier("projection#a".into()), false),
        (
            Expr::BinaryOp(
                BinaryOpKind::Eq,
                Box::new(Expr::Cast(Box::new(field.clone()), Type::int())),
                Box::new(field.clone()),
            ),
            true,
        ),
        (
            Expr::Call(
                "condition".into(),
                vec![Expr::Tuple(vec![field.clone()])],
                None,
            ),
            true,
        ),
    ] {
        let TopLevel::Definition(d) = &mut items[1] else {
            panic!()
        };
        d.contract.pre_condition = pre;
        let result = project(&items);
        assert_eq!(result.is_some(), valid, "{items:?}");
        if let Some(TopLevel::Definition(d)) = result {
            crate::ast::visit::walk_contract(&d.contract, &mut |e| assert!(!ident(e, "a")));
        }
    }
}
