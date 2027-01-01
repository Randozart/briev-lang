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
        (choose(Pattern::Wildcard), false),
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

#[test]
fn scoped_reads_refuse_unchecked_bindings_and_control_effects() {
    let source = "obj Sample { value: Int; };
        defn get(a: Sample) [true][term == a.value] -> Int { term a.value; };";
    let universe = TypeUniverse::new();
    let project = |items: &[TopLevel]| {
        let model = BodyTypeModel::new(items, &universe, 64);
        let (program, origins) =
            crate::hir::lower::lower_checked_with_origins(items, &universe).unwrap();
        Projections::new(items, &program, &origins, &model).project(1, &items[1])
    };
    for (post, accepted) in [
        ("{ let v: Int = a.value; let y: Int = v; term == y }", true),
        ("match a.value { x => { let v: Int = x; term == v } }", true),
        ("{ let v: Int = a.value; v = 1; term == v }", false),
        ("{ let v: Int = a.value + 1; term == v }", false),
        (
            "{ let v: Int = a.value; let v: Int = a.value; term == v }",
            false,
        ),
        ("match a.value { a => term == a }", false),
        ("match a.value { x when x > 0 => term == x }", false),
        ("match a.value { 1 => term == 1 }", false),
        ("match a.value { x => term == x, _ => false }", false),
        (
            "match a.value { x when x > 0 => true, _ when true => false }",
            false,
        ),
        ("match a.value { a when true => true, _ => false }", false),
        (
            "match a.value { x when x + 1 > 0 => true, _ => false }",
            false,
        ),
        (
            "match a.value { x when true || x + 1 > 0 => true, _ => false }",
            false,
        ),
        (
            "match a.value { x when x != 0 && 100 / x > 2 => true, _ => false }",
            false,
        ),
        (
            "match a.value { x when !(x > 0 || x == 0) => term < 0, _ => term >= 0 }",
            true,
        ),
        ("match a.value { x when true => x, _ => 1 }", false),
        ("match a.value { x when true => true, y => false }", false),
        ("match a.value { x when true => true, _ => false }", true),
        ("match a.value + 1 { x => term == x }", false),
    ] {
        let items = parse_raw_items(&source.replace("term == a.value", post));
        assert_eq!(project(&items).is_some(), accepted, "{post}");
    }
    let mut guard = "true".to_owned();
    for level in 1..=8 {
        guard = format!("({guard} && {guard})");
        let post = format!("match a.value {{ _ when {guard} => true, _ => false }}");
        let items = parse_raw_items(&source.replace("term == a.value", &post));
        assert_eq!(project(&items).is_some(), level <= 7, "level {level}");
    }
    for depth in [63, 64] {
        let mut items = parse_raw_items(&source.replace(
            "term == a.value",
            "match a.value { _ when true => true, _ => false }",
        ));
        let TopLevel::Definition(d) = &mut items[1] else {
            panic!()
        };
        let Expr::Match(_, arms) = &mut d.contract.post_condition else {
            panic!()
        };
        arms[0].guard = Some((0..depth).fold(Expr::Bool(true), |inner, _| {
            Expr::UnaryOp(crate::ast::UnaryOpKind::Not, Box::new(inner))
        }));
        assert_eq!(project(&items).is_some(), depth < 64, "depth {depth}");
    }
    // A linear source can otherwise double the previous guard at every level.
    let mut nested = "true".to_owned();
    for level in 1..=8 {
        nested = format!("match a.value {{ _ when ({nested}) => true, _ => false }}");
        let items = parse_raw_items(&source.replace("term == a.value", &nested));
        assert_eq!(project(&items).is_some(), level <= 6, "nested {level}");
    }
    let mut items = parse_raw_items(source);
    let TopLevel::Definition(d) = &mut items[1] else {
        panic!()
    };
    d.contract.post_condition = Expr::Block(vec![Statement::Tail(Expr::Bool(true))]);
    assert!(project(&items).is_none());
}

#[test]
fn erased_alias_requires_an_occurrence_witness() {
    for predicate in [
        "match a.value { x => term == x }",
        "match a.value { x when x > 0 => true, _ => false }",
        "match a.value { x when false || !(x <= 0) => true, _ => false }",
    ] {
        let items = parse_raw_items(&format!(
            "obj Sample {{ value: Int; }};
        defn get(a: Sample) [true][{predicate}] -> Int {{ term a.value; }};"
        ));
        let universe = TypeUniverse::new();
        let model = BodyTypeModel::new(&items, &universe, 64);
        let (program, origins) =
            crate::hir::lower::lower_checked_with_origins(&items, &universe).unwrap();
        let projections = Projections::new(&items, &program, &origins, &model);
        let callable = &program.callables[origins[1].start];
        let post = &callable.contract.as_ref().unwrap().post;
        let TopLevel::Definition(d) = &items[1] else {
            panic!()
        };
        let mut bindings = projections.targets.entry_bindings(callable, post);
        let rewrite = |bindings: &BodyBindings| {
            let mut expr = d.contract.post_condition.clone();
            ContractRead {
                projections: &projections,
                callable,
                bindings,
                atom: "projection#a",
                aliases: Vec::new(),
            }
            .rewrite(&mut expr, post)
        };
        assert!(rewrite(&bindings).is_some());
        let before = bindings.uses.len();
        bindings
            .uses
            .retain(|_, key| !matches!(key, HirValueKey::PatternBinding { .. }));
        assert_eq!(before, bindings.uses.len() + 1);
        assert!(rewrite(&bindings).is_none());
    }
}

#[test]
fn literal_equality_requires_checked_value_type_and_guard() {
    let items = parse_raw_items(
        "obj Sample { value: Int; };
         defn get(a: Sample) [true][match a.value { 7 when a.value > 0 => term == 7, _ => term != 7 }] -> Int { term a.value; };",
    );
    let universe = TypeUniverse::new();
    let model = BodyTypeModel::new(&items, &universe, 64);
    let (program, origins) =
        crate::hir::lower::lower_checked_with_origins(&items, &universe).unwrap();
    let project =
        |p: &HirProgram| Projections::new(&items, p, &origins, &model).project(1, &items[1]);
    assert!(project(&program).is_some());
    for change in 0..4 {
        let mut changed = program.clone();
        let contract = changed.callables[origins[1].start]
            .contract
            .as_mut()
            .unwrap();
        let E::Match { arms, .. } = &mut contract.post.kind else {
            panic!()
        };
        let crate::hir::pattern::HirPatternKind::Literal(expr) = &mut arms[0].pattern.kind else {
            panic!()
        };
        match change {
            0 => expr.kind = E::Literal(HirLiteral::Int(8)),
            1 => expr.ty = None,
            2 => expr.ty = Some(Type::bool_()),
            _ => arms[0].guard = None,
        }
        assert!(project(&changed).is_none(), "change {change}");
    }
}

#[test]
fn ranges_require_both_endpoint_witnesses_and_matching_inclusivity() {
    use crate::hir::pattern::HirPatternKind as H;
    let items = parse_raw_items(
        "obj Sample { value: Int; };
         defn get(a: Sample) [true][match a.value { 2..=4 => term >= 2, _ => true }] -> Int { term a.value; };",
    );
    let universe = TypeUniverse::new();
    let model = BodyTypeModel::new(&items, &universe, 64);
    let (program, origins) =
        crate::hir::lower::lower_checked_with_origins(&items, &universe).unwrap();
    let project =
        |p: &HirProgram| Projections::new(&items, p, &origins, &model).project(1, &items[1]);
    assert!(project(&program).is_some());
    for change in 0..5 {
        let mut changed = program.clone();
        let contract = changed.callables[origins[1].start]
            .contract
            .as_mut()
            .unwrap();
        let E::Match { arms, .. } = &mut contract.post.kind else {
            panic!()
        };
        let kind = &mut arms[0].pattern.kind;
        let H::RangeInclusive(lo, hi) = kind else {
            panic!()
        };
        match change {
            0 => lo.kind = E::Literal(HirLiteral::Int(1)),
            1 => hi.kind = E::Literal(HirLiteral::Int(5)),
            2 => lo.ty = None,
            3 => hi.ty = Some(Type::bool_()),
            _ => *kind = H::Range(lo.clone(), hi.clone()),
        }
        assert!(project(&changed).is_none(), "change {change}");
    }
}

#[test]
fn dynamic_ranges_require_the_original_typed_parameter_at_each_bound() {
    use crate::hir::pattern::HirPatternKind as H;
    let items = parse_raw_items(
        "obj Sample { value: Int; };
         defn get(a: Sample, low: Int, high: Int) [true][match a.value { low..high => term >= low, _ => true }] -> Int { term a.value; };",
    );
    let universe = TypeUniverse::new();
    let model = BodyTypeModel::new(&items, &universe, 64);
    let (program, origins) =
        crate::hir::lower::lower_checked_with_origins(&items, &universe).unwrap();
    let project =
        |p: &HirProgram| Projections::new(&items, p, &origins, &model).project(1, &items[1]);
    assert!(project(&program).is_some());
    for change in 0..4 {
        let mut changed = program.clone();
        let c = &mut changed.callables[origins[1].start];
        let E::Match { arms, .. } = &mut c.contract.as_mut().unwrap().post.kind else {
            panic!()
        };
        let H::Range(lo, hi) = &mut arms[0].pattern.kind else {
            panic!()
        };
        match change {
            0 => lo.kind = E::Identifier("high".into()),
            1 => hi.ty = None,
            2 => lo.ty = Some(Type::bool_()),
            _ => c.params[2].name = "other".into(),
        }
        assert!(project(&changed).is_none(), "change {change}");
    }
}
