// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//! Shared HIR expression walker (mirrors `ast::visit::walk_stmts`): every
//! expression reachable from a statement tree is visited exactly once.

use super::expr::{HirExpr, HirExprKind};
use super::stmt::{HirStmt, HirStmtKind};

/// Visit one expression tree (mirrors AST `visit::walk_expr`).
pub(crate) fn walk_expr_pub(expr: &HirExpr, f: &mut dyn FnMut(&HirExpr)) {
    walk_expr(expr, f);
}

/// Visit every expression in a statement tree (mirrors AST `visit::walk_stmts`).
pub(crate) fn walk_stmts(stmts: &[HirStmt], f: &mut dyn FnMut(&HirExpr)) {
    for s in stmts {
        walk_stmt(s, f);
    }
}

fn walk_stmt(stmt: &HirStmt, f: &mut dyn FnMut(&HirExpr)) {
    let rec = |e: &HirExpr, f: &mut dyn FnMut(&HirExpr)| walk_expr(e, f);
    match &stmt.kind {
        HirStmtKind::Let { expr: Some(e), .. } => rec(e, f),
        HirStmtKind::Assign(l, r) => {
            rec(l, f);
            rec(r, f);
        }
        HirStmtKind::ArrowAssign { target, value, .. } => {
            if let Some(t) = target {
                rec(t, f);
            }
            rec(value, f);
        }
        HirStmtKind::Term(Some(e))
        | HirStmtKind::EndProgram(Some(e))
        | HirStmtKind::Rollback(Some(e))
        | HirStmtKind::Tail(e)
        | HirStmtKind::Check(e)
        | HirStmtKind::Gate(e)
        | HirStmtKind::Wait(e)
        | HirStmtKind::Expression(e) => rec(e, f),
        HirStmtKind::Guarded(c, b) => {
            rec(c, f);
            walk_stmts(b, f);
        }
        HirStmtKind::Block(b)
        | HirStmtKind::SyncBlock(b)
        | HirStmtKind::Defer(b)
        | HirStmtKind::Mutex(b) => walk_stmts(b, f),
        HirStmtKind::Foreach { list, body, .. } => {
            rec(list, f);
            walk_stmts(body, f);
        }
        HirStmtKind::TempTransfer { expr, .. } | HirStmtKind::LetInsert { expr, .. } => {
            rec(expr, f)
        }
        HirStmtKind::Match { expr: e, arms } => {
            rec(e, f);
            for a in arms {
                a.patterns.iter().for_each(|p| walk_pattern(p, f));
                walk_stmts(&a.body, f);
            }
        }
        HirStmtKind::TrgBinding { instance, .. } => rec(instance, f),
        HirStmtKind::Open(l, r) => {
            rec(l, f);
            rec(r, f);
        }
        HirStmtKind::Let { expr: None, .. }
        | HirStmtKind::Term(None)
        | HirStmtKind::EndProgram(None)
        | HirStmtKind::Rollback(None)
        | HirStmtKind::ReleaseOwned { .. }
        | HirStmtKind::Break
        | HirStmtKind::Trap
        | HirStmtKind::Halt
        | HirStmtKind::Yield
        | HirStmtKind::FreeHint(_)
        | HirStmtKind::KeepHint(_)
        | HirStmtKind::MetadataAssignment(..)
        | HirStmtKind::InlineAsm { .. }
        | HirStmtKind::InlineDefn(_)
        | HirStmtKind::Other(_) => {}
    }
}

pub(crate) fn walk_expr(expr: &HirExpr, f: &mut dyn FnMut(&HirExpr)) {
    f(expr);
    match &expr.kind {
        HirExprKind::Call { args, .. } | HirExprKind::Tuple(args) | HirExprKind::List(args) => {
            for a in args {
                walk_expr(a, f);
            }
        }
        HirExprKind::MethodCall { receiver, args, .. } => {
            walk_expr(receiver, f);
            for a in args {
                walk_expr(a, f);
            }
        }
        HirExprKind::Binary { left, right, .. } => {
            walk_expr(left, f);
            walk_expr(right, f);
        }
        HirExprKind::Unary { inner, .. }
        | HirExprKind::Cast { inner, .. }
        | HirExprKind::IsType { inner, .. }
        | HirExprKind::Deref(inner)
        | HirExprKind::AddrOf(inner)
        | HirExprKind::Consume(inner)
        | HirExprKind::Await(inner)
        | HirExprKind::Field {
            receiver: inner, ..
        }
        | HirExprKind::Reflect {
            receiver: inner, ..
        }
        | HirExprKind::Lambda { body: inner, .. } => walk_expr(inner, f),
        HirExprKind::Index(a, b) | HirExprKind::Within(a, b) => {
            walk_expr(a, f);
            walk_expr(b, f);
        }
        HirExprKind::Slice {
            array,
            start,
            end,
            stride,
        } => {
            walk_expr(array, f);
            if let Some(s) = start {
                walk_expr(s, f);
            }
            if let Some(e) = end {
                walk_expr(e, f);
            }
            if let Some(s) = stride {
                walk_expr(s, f);
            }
        }
        HirExprKind::Range { start, end, .. } => {
            walk_expr(start, f);
            walk_expr(end, f);
        }
        HirExprKind::Spawn { args, .. } => {
            for a in args {
                walk_expr(a, f);
            }
        }
        HirExprKind::Block(stmts) => walk_stmts(stmts, f),
        HirExprKind::If {
            condition,
            then_branch,
            else_branch,
        } => {
            walk_expr(condition, f);
            walk_expr(then_branch, f);
            if let Some(e) = else_branch {
                walk_expr(e, f);
            }
        }
        HirExprKind::Match { scrutinee, arms } => {
            walk_expr(scrutinee, f);
            arms.iter().for_each(|arm| walk_arm(arm, f));
        }
        HirExprKind::StructLiteral { fields, specs, .. } => {
            for (_, e) in fields.iter().chain(specs) {
                walk_expr(e, f);
            }
        }
        HirExprKind::PluginIntercept { args, receiver, .. } => {
            for a in args {
                walk_expr(a, f);
            }
            if let Some(r) = receiver {
                walk_expr(r, f);
            }
        }
        HirExprKind::Literal(_)
        | HirExprKind::Identifier(_)
        | HirExprKind::Wildcard
        | HirExprKind::UnitLiteral { .. }
        | HirExprKind::Exists(_)
        | HirExprKind::FormattingAnnotation(_)
        | HirExprKind::Other(_) => {}
    }
}

fn walk_arm(arm: &super::expr::HirMatchArm, f: &mut dyn FnMut(&HirExpr)) {
    walk_pattern(&arm.pattern, f);
    if let Some(guard) = &arm.guard {
        walk_expr(guard, f);
    }
    walk_expr(&arm.body, f);
}

// Keep the original preorder for analyses which record first uses.
// Literal and range endpoints are expressions even inside nested patterns.
fn walk_pattern(pattern: &super::pattern::HirPattern, f: &mut dyn FnMut(&HirExpr)) {
    use super::pattern::HirPatternKind::*;
    super::walk::walk_pattern(pattern, &mut |p| match &p.kind {
        Literal(e) => walk_expr(e, f),
        Range(a, b) | RangeInclusive(a, b) => {
            walk_expr(a, f);
            walk_expr(b, f);
        }
        Wildcard | Binding(_) | TypedBinding(..) | EnumVariant(..) | Tuple(_) | Multi(_) => {}
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hir::{expr::HirLiteral, ids::NodeId};

    #[test]
    fn preorder_includes_bounds_specs_and_inserted_expressions_once() {
        let leaf = |i| HirExpr {
            id: NodeId(i),
            span: None,
            ty: None,
            kind: HirExprKind::Literal(HirLiteral::Int(i.into())),
        };
        let stmt = |i, kind| HirStmt {
            id: NodeId(i),
            span: None,
            kind,
        };
        let mut list = leaf(1);
        list.kind = HirExprKind::Within(Box::new(leaf(2)), Box::new(leaf(3)));
        let mut init = leaf(4);
        init.kind = HirExprKind::StructLiteral {
            type_name: "Cell".into(),
            fields: vec![("value".into(), leaf(5))],
            specs: vec![("size".into(), leaf(6))],
        };
        let body = vec![stmt(
            8,
            HirStmtKind::LetInsert {
                name: "x".into(),
                ty: None,
                expr: Box::new(init),
            },
        )];
        let statements = [stmt(
            7,
            HirStmtKind::Foreach {
                item: "i".into(),
                list,
                body,
                modifiers: vec![],
            },
        )];
        let mut seen = Vec::new();
        walk_stmts(&statements, &mut |e| seen.push(e.id.0));
        assert_eq!(seen, [1, 2, 3, 4, 5, 6]);
        let mut reference = Vec::new();
        crate::hir::walk::walk_body(&statements, &mut |e| reference.push(e.id.0));
        reference.sort_unstable();
        assert_eq!(seen, reference);
        let mut pattern = super::super::pattern::HirPattern {
            id: NodeId(9),
            kind: super::super::pattern::HirPatternKind::Range(leaf(10), leaf(11)),
        };
        seen.clear();
        walk_pattern(&pattern, &mut |e| seen.push(e.id.0));
        pattern.kind = super::super::pattern::HirPatternKind::Literal(leaf(12));
        walk_pattern(&pattern, &mut |e| seen.push(e.id.0));
        assert_eq!(seen, [10, 11, 12]);
    }
}
