// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//! Postorder mutable HIR traversal. Replacements are not revisited; callbacks
//! must produce already-normalized nodes.

use super::expr::{HirExpr, HirExprKind};
use super::pattern::{HirPattern, HirPatternKind};
use super::stmt::{HirStmt, HirStmtKind, HirStmtMatchArm};

/// Visit direct and nested assignment targets, including deferred and arrow writes.
/// Shared by representation, state flushing and reactor progress analysis.
pub(super) fn walk_assign_targets(body: &[HirStmt], f: &mut dyn FnMut(&HirExpr)) {
    for stmt in body {
        walk_stmt_assign_targets(stmt, f);
    }
}

fn walk_stmt_assign_targets(stmt: &super::stmt::HirStmt, f: &mut dyn FnMut(&HirExpr)) {
    match &stmt.kind {
        HirStmtKind::Assign(lhs, _) => f(lhs),
        HirStmtKind::ArrowAssign {
            target: Some(t), ..
        } => f(t),
        HirStmtKind::Guarded(_, inner)
        | HirStmtKind::Block(inner)
        | HirStmtKind::SyncBlock(inner)
        | HirStmtKind::Defer(inner)
        | HirStmtKind::Mutex(inner)
        | HirStmtKind::Foreach { body: inner, .. } => walk_assign_targets(inner, f),
        HirStmtKind::Match { arms, .. } => {
            for arm in arms {
                walk_assign_targets(&arm.body, f);
            }
        }
        _ => {}
    }
}

pub fn walk_expr_mut<F: FnMut(&mut HirExpr)>(expr: &mut HirExpr, f: &mut F) {
    match &mut expr.kind {
        HirExprKind::Call { args, .. } => walk_exprs_mut(args, f),
        HirExprKind::Binary { left, right, .. } => {
            walk_expr_mut(left, f);
            walk_expr_mut(right, f);
        }
        HirExprKind::Unary { inner, .. }
        | HirExprKind::Cast { inner, .. }
        | HirExprKind::Deref(inner)
        | HirExprKind::AddrOf(inner)
        | HirExprKind::Consume(inner)
        | HirExprKind::Await(inner)
        | HirExprKind::IsType { inner, .. }
        | HirExprKind::Lambda { body: inner, .. } => walk_expr_mut(inner, f),
        HirExprKind::Field { receiver, .. } | HirExprKind::Reflect { receiver, .. } => {
            walk_expr_mut(receiver, f)
        }
        HirExprKind::MethodCall { receiver, args, .. } => {
            walk_expr_mut(receiver, f);
            walk_exprs_mut(args, f);
        }
        HirExprKind::Index(left, right) => {
            walk_expr_mut(left, f);
            walk_expr_mut(right, f);
        }
        HirExprKind::Wildcard => {}
        HirExprKind::Slice {
            array,
            start,
            end,
            stride,
        } => {
            walk_expr_mut(array, f);
            walk_opt_box_mut(start.as_deref_mut(), f);
            walk_opt_box_mut(end.as_deref_mut(), f);
            walk_opt_box_mut(stride.as_deref_mut(), f);
        }
        HirExprKind::Range { start, end, .. } => {
            walk_expr_mut(start, f);
            walk_expr_mut(end, f);
        }
        HirExprKind::Spawn { args, .. } => walk_exprs_mut(args, f),
        HirExprKind::If {
            condition,
            then_branch,
            else_branch,
        } => {
            walk_expr_mut(condition, f);
            walk_expr_mut(then_branch, f);
            walk_opt_box_mut(else_branch.as_deref_mut(), f);
        }
        HirExprKind::Tuple(items) | HirExprKind::List(items) => walk_exprs_mut(items, f),
        HirExprKind::StructLiteral { fields, specs, .. } => {
            for (_, value) in fields.iter_mut().chain(specs) {
                walk_expr_mut(value, f);
            }
        }
        HirExprKind::PluginIntercept { args, receiver, .. } => {
            for a in args.iter_mut() {
                walk_expr_mut(a, f);
            }
            if let Some(r) = receiver {
                walk_expr_mut(r, f);
            }
        }
        HirExprKind::Match { scrutinee, arms } => {
            walk_expr_mut(scrutinee, f);
            for arm in arms {
                walk_pattern_mut(&mut arm.pattern, f);
                walk_opt_mut(arm.guard.as_mut(), f);
                walk_expr_mut(&mut arm.body, f);
            }
        }
        HirExprKind::Within(l, r) => {
            walk_expr_mut(l, f);
            walk_expr_mut(r, f);
        }
        HirExprKind::Block(body) => walk_body_mut(body, f),
        HirExprKind::Literal(_)
        | HirExprKind::Identifier(_)
        | HirExprKind::UnitLiteral { .. }
        | HirExprKind::Exists(_)
        | HirExprKind::FormattingAnnotation(_)
        | HirExprKind::Other(_) => {}
    }
    f(expr);
}

pub fn walk_body_mut<F: FnMut(&mut HirExpr)>(body: &mut [HirStmt], f: &mut F) {
    for stmt in body {
        walk_stmt_mut(stmt, f);
    }
}

pub fn walk_stmt_mut<F: FnMut(&mut HirExpr)>(stmt: &mut HirStmt, f: &mut F) {
    match &mut stmt.kind {
        HirStmtKind::Let { expr, .. } => walk_opt_mut(expr.as_mut(), f),
        HirStmtKind::Assign(left, right) => {
            walk_expr_mut(left, f);
            walk_expr_mut(right, f);
        }
        HirStmtKind::ArrowAssign { target, value, .. } => {
            if let Some(target) = target.as_mut() {
                walk_expr_mut(target, f);
            }
            walk_expr_mut(value, f);
        }
        HirStmtKind::Term(expr) => walk_opt_mut(expr.as_mut(), f),
        HirStmtKind::TempTransfer { expr, .. } => walk_expr_mut(expr, f),
        HirStmtKind::ReleaseOwned { .. } => {}
        HirStmtKind::LetInsert { expr, .. } => walk_expr_mut(expr, f),
        HirStmtKind::Tail(expr)
        | HirStmtKind::Check(expr)
        | HirStmtKind::Expression(expr)
        | HirStmtKind::Gate(expr)
        | HirStmtKind::Wait(expr) => walk_expr_mut(expr, f),
        HirStmtKind::Guarded(cond, body) => {
            walk_expr_mut(cond, f);
            walk_body_mut(body, f);
        }
        HirStmtKind::Block(body)
        | HirStmtKind::SyncBlock(body)
        | HirStmtKind::Defer(body)
        | HirStmtKind::Mutex(body) => walk_body_mut(body, f),
        HirStmtKind::Foreach { list, body, .. } => {
            walk_expr_mut(list, f);
            walk_body_mut(body, f);
        }
        HirStmtKind::Match { expr, arms } => {
            walk_expr_mut(expr, f);
            walk_stmt_arms_mut(arms, f);
        }
        HirStmtKind::EndProgram(expr) | HirStmtKind::Rollback(expr) => {
            walk_opt_mut(expr.as_mut(), f)
        }
        HirStmtKind::TrgBinding { instance, .. } => walk_expr_mut(instance, f),
        HirStmtKind::Open(left, right) => {
            walk_expr_mut(left, f);
            walk_expr_mut(right, f);
        }
        HirStmtKind::Break
        | HirStmtKind::Trap
        | HirStmtKind::Halt
        | HirStmtKind::Yield
        | HirStmtKind::FreeHint(_)
        | HirStmtKind::KeepHint(_)
        | HirStmtKind::MetadataAssignment(_, _)
        | HirStmtKind::InlineAsm { .. }
        | HirStmtKind::InlineDefn(_)
        | HirStmtKind::Other(_) => {}
    }
}

fn walk_stmt_arms_mut<F: FnMut(&mut HirExpr)>(arms: &mut [HirStmtMatchArm], f: &mut F) {
    for arm in arms {
        walk_patterns_mut(&mut arm.patterns, f);
        walk_body_mut(&mut arm.body, f);
    }
}

fn walk_patterns_mut<F: FnMut(&mut HirExpr)>(patterns: &mut [HirPattern], f: &mut F) {
    for pattern in patterns {
        walk_pattern_mut(pattern, f);
    }
}

pub fn walk_pattern_mut<F: FnMut(&mut HirExpr)>(pattern: &mut HirPattern, f: &mut F) {
    match &mut pattern.kind {
        HirPatternKind::Literal(expr) => walk_expr_mut(expr, f),
        HirPatternKind::Range(start, end) | HirPatternKind::RangeInclusive(start, end) => {
            walk_expr_mut(start, f);
            walk_expr_mut(end, f);
        }
        HirPatternKind::EnumVariant(_, pats)
        | HirPatternKind::Tuple(pats)
        | HirPatternKind::Multi(pats) => {
            for pat in pats {
                walk_pattern_mut(pat, f);
            }
        }
        HirPatternKind::Wildcard
        | HirPatternKind::Binding(_)
        | HirPatternKind::TypedBinding(_, _) => {}
    }
}

fn walk_exprs_mut<F: FnMut(&mut HirExpr)>(exprs: &mut [HirExpr], f: &mut F) {
    for expr in exprs {
        walk_expr_mut(expr, f);
    }
}

fn walk_opt_mut<F: FnMut(&mut HirExpr)>(expr: Option<&mut HirExpr>, f: &mut F) {
    if let Some(expr) = expr {
        walk_expr_mut(expr, f);
    }
}

fn walk_opt_box_mut<F: FnMut(&mut HirExpr)>(expr: Option<&mut HirExpr>, f: &mut F) {
    if let Some(expr) = expr {
        walk_expr_mut(expr, f);
    }
}

pub fn walk_expr<F: FnMut(&HirExpr)>(expr: &HirExpr, f: &mut F) {
    match &expr.kind {
        HirExprKind::Call { args, .. } => walk_exprs(args, f),
        HirExprKind::Binary { left, right, .. } => {
            walk_expr(left, f);
            walk_expr(right, f);
        }
        HirExprKind::Unary { inner, .. }
        | HirExprKind::Cast { inner, .. }
        | HirExprKind::Deref(inner)
        | HirExprKind::AddrOf(inner)
        | HirExprKind::Consume(inner)
        | HirExprKind::Await(inner)
        | HirExprKind::IsType { inner, .. }
        | HirExprKind::Lambda { body: inner, .. } => walk_expr(inner, f),
        HirExprKind::Field { receiver, .. } | HirExprKind::Reflect { receiver, .. } => {
            walk_expr(receiver, f)
        }
        HirExprKind::MethodCall { receiver, args, .. } => {
            walk_expr(receiver, f);
            walk_exprs(args, f);
        }
        HirExprKind::Index(left, right) => {
            walk_expr(left, f);
            walk_expr(right, f);
        }
        HirExprKind::Wildcard => {}
        HirExprKind::Slice {
            array,
            start,
            end,
            stride,
        } => {
            walk_expr(array, f);
            walk_opt_box(start.as_deref(), f);
            walk_opt_box(end.as_deref(), f);
            walk_opt_box(stride.as_deref(), f);
        }
        HirExprKind::Range { start, end, .. } => {
            walk_expr(start, f);
            walk_expr(end, f);
        }
        HirExprKind::Spawn { args, .. } => walk_exprs(args, f),
        HirExprKind::If {
            condition,
            then_branch,
            else_branch,
        } => {
            walk_expr(condition, f);
            walk_expr(then_branch, f);
            walk_opt_box(else_branch.as_deref(), f);
        }
        HirExprKind::Tuple(items) | HirExprKind::List(items) => walk_exprs(items, f),
        HirExprKind::StructLiteral { fields, specs, .. } => {
            for (_, value) in fields.iter().chain(specs) {
                walk_expr(value, f);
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
        HirExprKind::Match { scrutinee, arms } => {
            walk_expr(scrutinee, f);
            for arm in arms {
                walk_pattern_exprs(&arm.pattern, f);
                walk_opt(arm.guard.as_ref(), f);
                walk_expr(&arm.body, f);
            }
        }
        HirExprKind::Within(l, r) => {
            walk_expr(l, f);
            walk_expr(r, f);
        }
        HirExprKind::Block(body) => walk_body(body, f),
        HirExprKind::Literal(_)
        | HirExprKind::Identifier(_)
        | HirExprKind::UnitLiteral { .. }
        | HirExprKind::Exists(_)
        | HirExprKind::FormattingAnnotation(_)
        | HirExprKind::Other(_) => {}
    }
    f(expr);
}

pub fn walk_body<F: FnMut(&HirExpr)>(body: &[HirStmt], f: &mut F) {
    for stmt in body {
        walk_stmt(stmt, f);
    }
}

pub fn walk_stmt<F: FnMut(&HirExpr)>(stmt: &HirStmt, f: &mut F) {
    match &stmt.kind {
        HirStmtKind::Let { expr, .. } => walk_opt(expr.as_ref(), f),
        HirStmtKind::Assign(left, right) => {
            walk_expr(left, f);
            walk_expr(right, f);
        }
        HirStmtKind::ArrowAssign { target, value, .. } => {
            walk_opt(target.as_ref(), f);
            walk_expr(value, f);
        }
        HirStmtKind::Term(expr) => walk_opt(expr.as_ref(), f),
        HirStmtKind::TempTransfer { expr, .. } => walk_expr(expr, f),
        HirStmtKind::ReleaseOwned { .. } => {}
        HirStmtKind::LetInsert { expr, .. } => walk_expr(expr, f),
        HirStmtKind::Tail(expr)
        | HirStmtKind::Check(expr)
        | HirStmtKind::Expression(expr)
        | HirStmtKind::Gate(expr)
        | HirStmtKind::Wait(expr) => walk_expr(expr, f),
        HirStmtKind::Guarded(cond, body) => {
            walk_expr(cond, f);
            walk_body(body, f);
        }
        HirStmtKind::Block(body)
        | HirStmtKind::SyncBlock(body)
        | HirStmtKind::Defer(body)
        | HirStmtKind::Mutex(body) => walk_body(body, f),
        HirStmtKind::Foreach { list, body, .. } => {
            walk_expr(list, f);
            walk_body(body, f);
        }
        HirStmtKind::Match { expr, arms } => {
            walk_expr(expr, f);
            for arm in arms {
                arm.patterns.iter().for_each(|p| walk_pattern_exprs(p, f));
                walk_body(&arm.body, f);
            }
        }
        HirStmtKind::EndProgram(expr) | HirStmtKind::Rollback(expr) => walk_opt(expr.as_ref(), f),
        HirStmtKind::TrgBinding { instance, .. } => walk_expr(instance, f),
        HirStmtKind::Open(left, right) => {
            walk_expr(left, f);
            walk_expr(right, f);
        }
        HirStmtKind::Break
        | HirStmtKind::Trap
        | HirStmtKind::Halt
        | HirStmtKind::Yield
        | HirStmtKind::FreeHint(_)
        | HirStmtKind::KeepHint(_)
        | HirStmtKind::MetadataAssignment(_, _)
        | HirStmtKind::InlineAsm { .. }
        | HirStmtKind::InlineDefn(_)
        | HirStmtKind::Other(_) => {}
    }
}

fn walk_exprs<F: FnMut(&HirExpr)>(exprs: &[HirExpr], f: &mut F) {
    for expr in exprs {
        walk_expr(expr, f);
    }
}

fn walk_opt<F: FnMut(&HirExpr)>(expr: Option<&HirExpr>, f: &mut F) {
    if let Some(expr) = expr {
        walk_expr(expr, f);
    }
}

fn walk_opt_box<F: FnMut(&HirExpr)>(expr: Option<&HirExpr>, f: &mut F) {
    if let Some(expr) = expr {
        walk_expr(expr, f);
    }
}

pub fn walk_pattern<F: FnMut(&HirPattern)>(pattern: &HirPattern, f: &mut F) {
    match &pattern.kind {
        HirPatternKind::EnumVariant(_, patterns)
        | HirPatternKind::Tuple(patterns)
        | HirPatternKind::Multi(patterns) => walk_patterns(patterns, f),
        HirPatternKind::Wildcard
        | HirPatternKind::Literal(_)
        | HirPatternKind::Binding(_)
        | HirPatternKind::TypedBinding(_, _)
        | HirPatternKind::Range(_, _)
        | HirPatternKind::RangeInclusive(_, _) => {}
    }
    f(pattern);
}

pub fn walk_patterns<F: FnMut(&HirPattern)>(patterns: &[HirPattern], f: &mut F) {
    for pattern in patterns {
        walk_pattern(pattern, f);
    }
}

#[derive(Clone, Copy)]
pub(super) enum ExpressionOrigin<'a> {
    Callable(&'a super::program::HirCallable),
    Named(&'static str, usize, &'a str),
}

/// 2026-12-21: keep the isolated and expanded cast audits on the same
/// expression roots as cast resolution. Visit each root exactly once.
pub fn walk_program_expressions<F: FnMut(&HirExpr)>(program: &super::HirProgram, visit: &mut F) {
    walk_program_expressions_with_origins(program, &mut |_, _, expr| visit(expr));
}

/// The ordinal counts all expression visits within one declaration, including
/// its contract. It is local to this lowering, like the callable ID.
pub(super) fn walk_program_expressions_with_origins<'a>(
    program: &'a super::HirProgram,
    visit: &mut impl FnMut(ExpressionOrigin<'a>, usize, &HirExpr),
) {
    fn scoped<'a, 'v>(
        origin: ExpressionOrigin<'a>,
        visitor: &'v mut impl FnMut(ExpressionOrigin<'a>, usize, &HirExpr),
    ) -> impl FnMut(&HirExpr) + 'v
    where
        'a: 'v,
    {
        let mut ordinal = 0;
        move |expr: &HirExpr| {
            visitor(origin, ordinal, expr);
            ordinal += 1;
        }
    }
    for callable in &program.callables {
        let visit = &mut scoped(ExpressionOrigin::Callable(callable), visit);
        if let Some(contract) = &callable.contract {
            contract
                .expressions()
                .for_each(|expr| walk_expr(expr, visit));
        }
        walk_body(&callable.body.statements, visit);
    }
    for (index, global) in program.globals.iter().enumerate() {
        let visit = &mut scoped(
            ExpressionOrigin::Named("global", index, &global.name),
            visit,
        );
        if let Some(expr) = &global.expr {
            walk_expr(expr, visit);
        }
    }
    for (index, (name, expr)) in program.const_exprs.iter().enumerate() {
        let visit = &mut scoped(ExpressionOrigin::Named("constant", index, name), visit);
        walk_expr(expr, visit);
    }
    for (index, init) in program.inits.iter().enumerate() {
        let visit = &mut scoped(ExpressionOrigin::Named("init", index, &init.name), visit);
        if let Some(expr) = &init.value {
            walk_expr(expr, visit);
        }
        walk_body(&init.body, visit);
    }
}

fn walk_pattern_exprs<F: FnMut(&HirExpr)>(pattern: &HirPattern, f: &mut F) {
    walk_pattern(pattern, &mut |p| match &p.kind {
        HirPatternKind::Literal(e) => walk_expr(e, f),
        HirPatternKind::Range(a, b) | HirPatternKind::RangeInclusive(a, b) => {
            walk_expr(a, f);
            walk_expr(b, f);
        }
        _ => {}
    });
}
