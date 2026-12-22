// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//! P1 negative tests: each verification invariant fails on a crafted
//! violation (a green suite would mean the checker is asleep).

use briev_compiler::analysis::verify_bodies::verify_checked_bodies_in_universe;
use briev_compiler::casting::graph::CastingGraph;
use briev_compiler::hir::expr::{HirExpr, HirExprKind};
use briev_compiler::hir::stmt::{HirStmt, HirStmtKind};
use briev_compiler::hir::{
    HirProgram, lower_checked_typed, lower_program, verify, verify_law_markers, verify_typed,
};
use briev_compiler::type_universe::TypeUniverse;

fn parse_items(src: &str) -> Vec<briev_compiler::ast::TopLevel> {
    let tokens = briev_compiler::lexer::tokenize(src).expect("tokenize");
    let mut parser = briev_compiler::parser::Parser::new(tokens, src);
    parser.parse_program().expect("parse")
}

fn lower(src: &str) -> HirProgram {
    lower_program(&parse_items(src))
}

fn annotate(program: &mut HirProgram) {
    let universe = TypeUniverse::new();
    let graph = CastingGraph::new();
    briev_compiler::hir::typing::annotate_types(program, &universe, &graph);
}

fn first_guarded_body(program: &mut HirProgram) -> &mut Vec<HirStmt> {
    for callable in &mut program.callables {
        for stmt in &mut callable.body.statements {
            if let HirStmtKind::Guarded(_, body) = &mut stmt.kind {
                return body;
            }
        }
    }
    panic!("guarded body expected");
}

fn walk_exprs<F: FnMut(&mut HirExpr)>(program: &mut HirProgram, f: &mut F) {
    for callable in &mut program.callables {
        briev_compiler::hir::walk::walk_body_mut(&mut callable.body.statements, f);
    }
}

#[test]
fn duplicate_node_id_is_rejected() {
    let mut program = lower("defn f() -> Int { term 1; };");
    let body = &mut program.callables[0].body.statements;
    let id = body[0].id;
    let HirStmtKind::Term(Some(expr)) = &mut body[0].kind else {
        panic!("term expected");
    };
    expr.id = id; // an expression and its statement may not share an id
    let err = verify(&program).expect_err("duplicate id must fail");
    assert!(err.contains("duplicate NodeId"), "{err}");
}

#[test]
fn through_without_hold_is_rejected() {
    let mut program = lower("node n [true][true] { when true { term; }; };");
    first_guarded_body(&mut program).push(HirStmt {
        id: briev_compiler::hir::ids::IdSupply::default().node(),
        span: None,
        kind: HirStmtKind::MetadataAssignment(
            "through".to_string(),
            briev_compiler::ast::PropertyValue::Identifier("Fet".into()),
        ),
    });
    let err = verify_law_markers(&program).expect_err("through without hold must fail");
    assert!(err.contains("through"), "{err}");
}

#[test]
fn duplicate_hold_marker_is_rejected() {
    let mut program = lower("node n [true][true] { when true { term; }; };");
    let marker = |id| HirStmt {
        id,
        span: None,
        kind: HirStmtKind::MetadataAssignment(
            "hold".to_string(),
            briev_compiler::ast::PropertyValue::Bool(true),
        ),
    };
    let mut ids = briev_compiler::hir::ids::IdSupply::default();
    let body = first_guarded_body(&mut program);
    body.push(marker(ids.node()));
    body.push(marker(ids.node()));
    let err = verify_law_markers(&program).expect_err("two hold markers must fail");
    assert!(err.contains("2 `hold` markers"), "{err}");
}

#[test]
fn hold_marker_outside_a_guarded_body_is_rejected() {
    let mut program = lower("node n [true][true] { { term; }; };");
    let body = &mut program.callables[0].body.statements;
    let HirStmtKind::Block(inner) = &mut body[0].kind else {
        panic!("block expected");
    };
    inner.push(HirStmt {
        id: briev_compiler::hir::ids::IdSupply::default().node(),
        span: None,
        kind: HirStmtKind::MetadataAssignment(
            "hold".to_string(),
            briev_compiler::ast::PropertyValue::Bool(true),
        ),
    });
    let err = verify_law_markers(&program).expect_err("stray hold marker must fail");
    assert!(err.contains("outside a guarded body"), "{err}");
}

#[test]
fn identifier_type_disagreement_is_rejected() {
    let mut program = lower("defn f(x: Int) -> Int { term x; };");
    annotate(&mut program);
    walk_exprs(&mut program, &mut |expr: &mut HirExpr| {
        if let HirExprKind::Identifier(name) = &expr.kind {
            if name == "x" {
                expr.ty = Some(briev_compiler::ast::Type::float());
            }
        }
    });
    let universe = TypeUniverse::new();
    let graph = CastingGraph::new();
    let err =
        verify_typed(&program, &universe, &graph).expect_err("identifier type drift must fail");
    assert!(err.contains("annotated"), "{err}");
}

#[test]
fn unresolved_cast_path_is_rejected() {
    let mut program = lower("defn f(x: Int) -> Float { term x as Float; };");
    annotate(&mut program);
    walk_exprs(&mut program, &mut |expr: &mut HirExpr| {
        if let HirExprKind::Cast { via, .. } = &mut expr.kind {
            *via = None;
        }
    });
    let universe = TypeUniverse::new();
    let graph = CastingGraph::new();
    let err = verify_typed(&program, &universe, &graph).expect_err("missing cast path must fail");
    assert!(err.contains("resolved `via`"), "{err}");
}

// 2026-12-21: a populated route could survive changes to its endpoints.
// Mutate a checked program so a missing fixture cannot satisfy this test.
fn reject_changed_route(
    src: &str,
    change: impl Fn(&mut Option<Vec<briev_compiler::casting::graph::CastStep>>),
    reason: &str,
) {
    let mut program = lower(src);
    annotate(&mut program);
    let universe = TypeUniverse::new();
    let graph = CastingGraph::new();
    verify_typed(&program, &universe, &graph).expect("original route must verify");
    let mut changed = 0;
    walk_exprs(&mut program, &mut |expr| {
        if let HirExprKind::Cast { via, .. } = &mut expr.kind {
            change(via);
            changed += 1;
        }
    });
    assert_eq!(changed, 1, "expected exactly one cast to mutate");
    let err = verify_typed(&program, &universe, &graph).expect_err("changed route must fail");
    assert!(err.contains(reason), "{err}");
}

#[test]
fn cast_with_wrong_step_is_rejected() {
    reject_changed_route(
        "defn f(x: Int) -> Float { term x as Float; };",
        |via| via.as_mut().expect("conversion path")[0].dst_category = "Wrong".into(),
        "corrupted resolved `via`",
    );
}

#[test]
fn cast_with_bitcast_lane_is_rejected() {
    reject_changed_route(
        "defn f(x: Int) -> Float { term x as Float; };",
        |via| {
            via.as_mut().expect("conversion path")[0].lane =
                briev_compiler::casting::graph::LaneKind::Bitcast
        },
        "corrupted resolved `via`",
    );
}

#[test]
fn cast_with_empty_raw_integer_lane_is_rejected() {
    reject_changed_route(
        "defn f(x: Data) -> Int64 { term x as Int64; };",
        |via| {
            assert!(via.as_ref().is_some_and(|path| path.len() == 1));
            *via = Some(Vec::new());
        },
        "corrupted resolved `via`",
    );
}

#[test]
fn cast_with_stale_empty_via_is_rejected() {
    reject_changed_route(
        "defn f(x: Bool) -> Int64 { term x as Int64; };",
        |via| {
            assert!(via.is_none(), "expected a verified no-route conversion");
            *via = Some(Vec::new());
        },
        "stale resolved `via`",
    );
}

#[test]
fn cast_with_missing_integer_refinement_via_is_rejected() {
    reject_changed_route(
        "defn f(x: Int) -> Int64 { term x as Int64; };",
        |via| {
            assert!(
                via.as_ref().is_some_and(|path| path.is_empty()),
                "expected a resolved empty integer route"
            );
            *via = None;
        },
        "no resolved `via`",
    );
}

#[test]
fn cast_with_stale_route_after_source_changes_from_integer_to_float_is_rejected() {
    let universe = TypeUniverse::new();
    let graph = CastingGraph::new();

    let mut original = lower("defn f(x: Int) -> Int { term x as Int; };");
    annotate(&mut original);
    verify_typed(&original, &universe, &graph).expect("original route must verify");

    let mut stale_via = None;
    walk_exprs(&mut original, &mut |expr| {
        if let HirExprKind::Cast { via, .. } = &mut expr.kind {
            stale_via = via.take();
        }
    });
    assert!(
        stale_via.as_ref().is_some_and(|path| path.is_empty()),
        "expected a checked integer refinement route"
    );

    let mut edited = lower("defn f(x: Float) -> Int { term x as Int; };");
    annotate(&mut edited);
    verify_typed(&edited, &universe, &graph)
        .expect("freshly annotated floating source must verify");

    let mut changed = 0;
    walk_exprs(&mut edited, &mut |expr| {
        if let HirExprKind::Cast { via, .. } = &mut expr.kind {
            assert!(
                via.as_ref().is_some_and(|steps| !steps.is_empty()),
                "floating source needs a conversion"
            );
            *via = stale_via.take();
            changed += 1;
        }
    });
    assert_eq!(
        changed, 1,
        "expected exactly one cast to carry the stale route"
    );

    let err = verify_typed(&edited, &universe, &graph)
        .expect_err("stale route from the old source must fail");
    assert!(err.contains("corrupted resolved `via`"), "{err}");
}

#[test]
fn unknown_source_with_resolved_via_is_rejected() {
    let mut program = lower("defn f(x: Int) -> Float { term x as Float; };");
    annotate(&mut program);
    let mut changed = 0;
    walk_exprs(&mut program, &mut |expr: &mut HirExpr| {
        if let HirExprKind::Cast { inner, via, .. } = &mut expr.kind {
            assert!(via.is_some());
            inner.ty = None;
            changed += 1;
        }
    });
    assert_eq!(changed, 1);
    let err = verify_typed(&program, &TypeUniverse::new(), &CastingGraph::new())
        .expect_err("resolved via with unknown source must fail");
    assert!(err.contains("unknown source"), "{err}");
}

#[test]
fn contract_pre_expression_is_verified() {
    let mut program = lower("defn f(x: Int) -> Int { term x; };");
    annotate(&mut program);
    let mut found = None;
    walk_exprs(&mut program, &mut |expr: &mut HirExpr| {
        if matches!(&expr.kind, HirExprKind::Identifier(name) if name == "x") {
            found = Some(expr.clone());
        }
    });
    let good = found.expect("identifier x");
    let mut bad = good.clone();
    bad.ty = Some(briev_compiler::ast::Type::float());
    program.callables[0].contract = Some(briev_compiler::hir::program::HirContract {
        pre: bad,
        post: good,
        watchdog: None,
    });
    let err = verify_typed(&program, &TypeUniverse::new(), &CastingGraph::new())
        .expect_err("contract type drift must fail");
    assert!(err.contains("annotated"), "{err}");
}

#[test]
fn a_clean_program_passes_both_layers() {
    let mut program = lower(
        "defn f(x: Int) -> Float { term x as Float; };\n\
         node n [true][true] { when true { term; }; };",
    );
    annotate(&mut program);
    verify(&program).expect("clean program must verify");
    verify_law_markers(&program).expect("clean markers must verify");
    let universe = TypeUniverse::new();
    let graph = CastingGraph::new();
    verify_typed(&program, &universe, &graph).expect("clean typed program must verify");
}

#[test]
fn checked_constructor_rejects_unexpanded_frontend_nodes() {
    let universe = TypeUniverse::new();
    let clean = parse_items("defn f(x: Int) -> Int { term x; };");
    let program = lower_checked_typed(&clean, &universe).expect("clean checked HIR");
    verify_typed(&program, &universe, &CastingGraph::new()).expect("checked HIR stays verified");

    let unresolved = parse_items("defn f(x: Int) -> Int { term demo!(x); };");
    let err = lower_checked_typed(&unresolved, &universe)
        .expect_err("unexpanded plugin intercept must not enter checked HIR");
    assert!(err.contains("plugin-intercept"), "{err}");
}

#[test]
fn checked_body_verifier_rejects_unresolved_frontend_nodes() {
    let universe = TypeUniverse::new();
    let unresolved = parse_items("defn f(x: Int) -> Int { term demo!(x); };");
    let err = verify_checked_bodies_in_universe(&unresolved, &universe, 64)
        .err()
        .expect("unexpanded plugin intercept must not enter body verification");
    assert!(err.contains("plugin-intercept"), "{err}");
}

#[test]
fn cast_sources_use_the_scope_of_each_root() {
    let mut program = lower(
        "const N: Int = 7; const C: Float = N as Float;
         let x: Float = 2.0; let y: Int = x as Int;
         init z: Float = N as Float;
         defn f(x: Int) [(x as Float) > 0.0][true] -> Int { term x; }",
    );
    annotate(&mut program);
    let universe = TypeUniverse::new();
    let graph = CastingGraph::new();
    verify_typed(&program, &universe, &graph).expect("annotated program");
    let contract = program.callables[0].contract.as_ref().unwrap();
    let mut casts = 0;
    briev_compiler::hir::walk::walk_expr(&contract.pre, &mut |expr| {
        if let HirExprKind::Cast { inner, via, .. } = &expr.kind {
            assert_eq!(inner.ty, Some(briev_compiler::ast::Type::int()));
            assert!(via.as_ref().is_some_and(|steps| !steps.is_empty()));
            casts += 1;
        }
    });
    assert_eq!(casts, 1);
    let global = program.globals.iter().find(|g| g.name == "y").unwrap();
    let HirExprKind::Cast { inner, via, .. } = &global.expr.as_ref().unwrap().kind else {
        panic!("global cast")
    };
    assert_eq!(inner.ty, Some(briev_compiler::ast::Type::float()));
    assert!(via.as_ref().is_some_and(|steps| !steps.is_empty()));

    for is_init in [false, true] {
        let mut changed = program.clone();
        let expr = if is_init {
            changed.inits[0].value.as_mut().unwrap()
        } else {
            &mut changed
                .const_exprs
                .iter_mut()
                .find(|(name, _)| name == "C")
                .unwrap()
                .1
        };
        let HirExprKind::Cast { via, .. } = &mut expr.kind else {
            panic!("root cast")
        };
        via.as_mut().expect("conversion path")[0].dst_category = "Wrong".into();
        let err = verify_typed(&changed, &universe, &graph).expect_err("corrupted route");
        assert!(err.contains("corrupted resolved `via`"), "{err}");
    }
}

#[test]
fn gate_cast_is_resolved_counted_and_checked() {
    let items = parse_items(
        "txn retry(x: Int) [true][term == x] -> Int { [(x as Float) > 0.0]; term x; };",
    );
    let universe = TypeUniverse::new();
    let mut program = lower_checked_typed(&items, &universe).expect("checked gate");
    let body = &mut program.callables[0].body.statements;
    assert!(matches!(body[0].kind, HirStmtKind::Gate(_)));
    let mut casts = 0;
    briev_compiler::hir::walk::walk_body(body, &mut |expr| {
        if let HirExprKind::Cast { via, .. } = &expr.kind {
            assert!(via.as_ref().is_some_and(|path| !path.is_empty()));
            casts += 1;
        }
    });
    assert_eq!(casts, 1, "expected exactly one gate cast");
    briev_compiler::hir::walk::walk_body_mut(body, &mut |expr| {
        if let HirExprKind::Cast {
            via: Some(path), ..
        } = &mut expr.kind
        {
            path[0].dst_category = "Wrong".into();
        }
    });
    let err =
        verify_typed(&program, &universe, &CastingGraph::new()).expect_err("corrupted gate route");
    assert!(err.contains("corrupted resolved `via`"), "{err}");
}

#[test]
fn match_guard_and_range_end_are_visited_once() {
    use briev_compiler::hir::pattern::HirPatternKind;
    let items = parse_items(
        "defn f(x: Int) -> Int { term match x { 1..=4 => 10, _ when (x as Float) > 5.0 => 20, _ => 0 }; };",
    );
    let mut program = lower_checked_typed(&items, &TypeUniverse::new()).unwrap();
    let mut seen = Vec::new();
    briev_compiler::hir::walk::walk_program_expressions(&program, &mut |expr| {
        seen.push(expr.id);
    });
    let body = &mut program.callables[0].body.statements;
    let HirStmtKind::Term(Some(expr)) = &mut body[0].kind else {
        panic!("term")
    };
    let HirExprKind::Match { arms, .. } = &mut expr.kind else {
        panic!("match")
    };
    let guard = arms[1].guard.as_ref().unwrap();
    assert_eq!(seen.iter().filter(|id| **id == guard.id).count(), 1);
    let HirExprKind::Binary { left, .. } = &guard.kind else {
        panic!("comparison")
    };
    assert!(matches!(&left.kind, HirExprKind::Cast {via: Some(steps), ..} if !steps.is_empty()));
    let HirPatternKind::RangeInclusive(start, end) = &mut arms[0].pattern.kind else {
        panic!("range")
    };
    assert_eq!(seen.iter().filter(|id| **id == end.id).count(), 1);
    end.id = start.id;
    assert!(verify(&program).unwrap_err().contains("duplicate NodeId"));
}

#[test]
fn struct_spec_cast_reaches_both_walkers_and_verification() {
    let mut program =
        lower("struct S { n: Float; } defn f(x: Int) -> S { term S { n: x as Float }; }");
    let HirStmtKind::Term(Some(expr)) = &mut program.callables[0].body.statements[0].kind else {
        panic!("term")
    };
    let HirExprKind::StructLiteral { fields, specs, .. } = &mut expr.kind else {
        panic!("struct")
    };
    specs.append(fields);
    annotate(&mut program);
    let mut casts = 0;
    briev_compiler::hir::walk::walk_program_expressions(&program, &mut |expr| {
        if let HirExprKind::Cast {
            via: Some(path), ..
        } = &expr.kind
        {
            assert!(!path.is_empty());
            casts += 1;
        }
    });
    assert_eq!(casts, 1);
    walk_exprs(&mut program, &mut |expr| {
        if let HirExprKind::Cast { via, .. } = &mut expr.kind {
            *via = None;
        }
    });
    let err = verify_typed(&program, &TypeUniverse::new(), &CastingGraph::new())
        .expect_err("missing spec route");
    assert!(err.contains("no resolved `via`"), "{err}");
}

#[test]
fn branch_join_needs_agreement_and_rejects_stale_types() {
    let universe = TypeUniverse::new();
    let graph = CastingGraph::new();
    for conditional in [true, false] {
        let mut program = lower("defn f(x: Int) -> Int { term match x { 0 => 10, _ => 20 }; };");
        let HirStmtKind::Term(Some(join)) = &mut program.callables[0].body.statements[0].kind
        else {
            panic!("expected term");
        };
        if conditional {
            let HirExprKind::Match { scrutinee, arms } = &join.kind else {
                panic!("expected match")
            };
            join.kind = HirExprKind::If {
                condition: scrutinee.clone(),
                then_branch: Box::new(arms[0].body.clone()),
                else_branch: Some(Box::new(arms[1].body.clone())),
            };
        }
        annotate(&mut program);
        verify_typed(&program, &universe, &graph).unwrap();
        let HirStmtKind::Term(Some(join)) = &mut program.callables[0].body.statements[0].kind
        else {
            panic!("expected term");
        };
        assert_eq!(join.ty, Some(briev_compiler::ast::Type::int()));
        let other = match &mut join.kind {
            HirExprKind::If {
                else_branch: Some(other),
                ..
            } => other.as_mut(),
            HirExprKind::Match { arms, .. } => &mut arms[1].body,
            _ => panic!("expected a join"),
        };
        other.kind = HirExprKind::Literal(briev_compiler::hir::expr::HirLiteral::Bool(true));
        other.ty = Some(briev_compiler::ast::Type::Custom("Bool".into()));
        let err = verify_typed(&program, &universe, &graph).expect_err("stale join");
        assert!(err.contains("branch result"), "{err}");
        annotate(&mut program);
        verify_typed(&program, &universe, &graph).unwrap();
        let HirStmtKind::Term(Some(join)) = &program.callables[0].body.statements[0].kind else {
            panic!("expected term")
        };
        assert!(join.ty.is_none());
    }
}
