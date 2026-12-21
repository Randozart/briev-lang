//===-- hir/cast_census.rs - Checked cast census -----------------*- Rust -*-===//
//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//
//===----------------------------------------------------------------------===//
//! Census of cast nodes and their resolved conversion paths.

use super::HirProgram;
use super::expr::{HirExpr, HirExprKind};
use std::collections::BTreeMap;

#[derive(Default)]
struct CastCensus {
    total: usize,
    unresolved: usize,
    missing: usize,
    empty: usize,
    routed: usize,
    unresolved_kinds: BTreeMap<&'static str, usize>,
}

fn operand_bucket(kind: &HirExprKind) -> &'static str {
    match kind {
        HirExprKind::Literal(_) => "literal",
        HirExprKind::Identifier(_) => "identifier",
        HirExprKind::Call { .. } => "call",
        HirExprKind::Binary { .. } => "binary",
        HirExprKind::Unary { .. } => "unary",
        HirExprKind::Field { .. } => "field",
        HirExprKind::Cast { .. } => "cast",
        HirExprKind::MethodCall { .. } => "method_call",
        HirExprKind::Index(..) => "index",
        HirExprKind::If { .. } => "if",
        HirExprKind::Block(_) => "block",
        HirExprKind::Deref(_) => "deref",
        HirExprKind::AddrOf(_) => "address",
        HirExprKind::Reflect { .. } => "reflect",
        HirExprKind::Match { .. } => "match",
        HirExprKind::Slice { .. } => "slice",
        HirExprKind::Consume(_) => "consume",
        _ => "other",
    }
}

fn visit_cast(census: &mut CastCensus, expr: &HirExpr) {
    let HirExprKind::Cast { inner, via, .. } = &expr.kind else {
        return;
    };
    census.total += 1;
    if inner.ty.is_none() {
        census.unresolved += 1;
        *census
            .unresolved_kinds
            .entry(operand_bucket(&inner.kind))
            .or_default() += 1;
        return;
    }
    match via {
        None => census.missing += 1,
        Some(steps) if steps.is_empty() => census.empty += 1,
        Some(_) => census.routed += 1,
    }
}

fn cast_census(program: &HirProgram) -> CastCensus {
    let mut census = CastCensus::default();
    super::walk::walk_program_expressions(program, &mut |expr| visit_cast(&mut census, expr));
    census
}

/// Emit the cast census line when `BRIEV_CAST_CENSUS=1`.
pub fn report_if_requested(program: &HirProgram) {
    match std::env::var("BRIEV_CAST_CENSUS") {
        Ok(value) if value == "1" => {}
        _ => return,
    }
    let census = cast_census(program);
    let mut line = format!(
        "checked_casts total={} unresolved={} missing={} empty={} routed={}",
        census.total, census.unresolved, census.missing, census.empty, census.routed
    );
    for (kind, count) in census.unresolved_kinds {
        line.push_str(&format!(" unresolved_{kind}={count}"));
    }
    eprintln!("{line}");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_and_annotate(src: &str) -> HirProgram {
        let tokens = crate::lexer::tokenize(src).expect("tokenize");
        let mut parser = crate::parser::Parser::new(tokens, src);
        let items = parser.parse_program().expect("parse");
        let mut program = crate::hir::lower_program(&items);
        let universe = crate::type_universe::TypeUniverse::new();
        let graph = crate::casting::graph::CastingGraph::new();
        crate::hir::typing::annotate_types(&mut program, &universe, &graph);
        program
    }

    fn global_cast_mut<'a>(program: &'a mut HirProgram, name: &str) -> &'a mut HirExpr {
        program
            .globals
            .iter_mut()
            .find(|global| global.name == name)
            .expect("global")
            .expr
            .as_mut()
            .expect("global expression")
    }

    #[test]
    fn counts_every_cast_root() {
        let program = parse_and_annotate(
            r#"const N: Int = 7;
const C: Float = N as Float;
let x: Float = 2.0;
let y: Int = x as Int;
init z: Float = N as Float;
defn f(x: Int) [(x as Float) > 0.0][true] -> Float { term (x as Float); }"#,
        );
        let census = cast_census(&program);
        assert_eq!(census.total, 5);
        assert_eq!(census.unresolved, 0);
        assert_eq!(census.missing, 0);
        assert_eq!(census.empty, 0);
        assert_eq!(census.routed, 5);
        assert!(census.unresolved_kinds.is_empty());
    }

    #[test]
    fn empty_path_is_distinct_from_none() {
        let program = parse_and_annotate("let x: Int = 1; let y: Int = x as Int;");
        let expr = program
            .globals
            .iter()
            .find(|global| global.name == "y")
            .expect("global")
            .expr
            .as_ref()
            .expect("global expression");
        let HirExprKind::Cast { via, .. } = &expr.kind else {
            panic!("cast expected");
        };
        assert!(matches!(via, Some(steps) if steps.is_empty()));
        let census = cast_census(&program);
        assert_eq!(census.total, 1);
        assert_eq!(census.unresolved, 0);
        assert_eq!(census.missing, 0);
        assert_eq!(census.empty, 1);
        assert_eq!(census.routed, 0);
    }

    #[test]
    fn missing_route_and_untyped_source_are_distinct() {
        let mut program = parse_and_annotate("let x: Int = 1; let y: Float = x as Float;");
        let HirExprKind::Cast { via, .. } = &mut global_cast_mut(&mut program, "y").kind else {
            panic!("cast expected");
        };
        *via = None;
        let known = cast_census(&program);
        assert_eq!((known.total, known.missing, known.unresolved), (1, 1, 0));
        let HirExprKind::Cast { inner, .. } = &mut global_cast_mut(&mut program, "y").kind else {
            panic!("cast expected");
        };
        inner.ty = None;
        let unknown = cast_census(&program);
        assert_eq!(
            (unknown.total, unknown.missing, unknown.unresolved),
            (1, 0, 1)
        );
        assert_eq!(unknown.unresolved_kinds["identifier"], 1);
    }
}
