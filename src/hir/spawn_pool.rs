// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//! H3.5 — spawn-pool capacity analysis over HIR.
//!
//! Mirror of `analysis::spawn_pool` (AST, authoritative until parity).
//! Reuses `SpawnStorage`; `DependentTerm` is HIR-typed because it carries a
//! bound expression.

use super::expr::{HirExpr, HirExprKind};
use super::program::{HirCallable, HirCallableKind, HirProgram};
use super::stmt::{HirStmt, HirStmtKind};
use crate::analysis::spawn_pool::{DependentTerm, PoolBound};
use crate::ast::SpawnStorage;
use crate::ast::top::{BoundSpec, BoundTerm};
use std::collections::HashMap;

#[derive(Clone, PartialEq)]
enum Firing {
    Static(i64),
    Dependent(PoolBound),
    Unprovable,
}

pub fn analyze(
    program: &HirProgram,
) -> (
    HashMap<String, usize>,
    HashMap<String, Vec<DependentTerm>>,
    Vec<String>,
    HashMap<String, SpawnStorage>,
) {
    let mut capacities: HashMap<String, usize> = HashMap::new();
    let mut dependent: HashMap<String, Vec<DependentTerm>> = HashMap::new();
    let mut errors: Vec<String> = Vec::new();
    let init_maxes: HashMap<String, i64> = program
        .inits
        .iter()
        .filter_map(|i| {
            i.bound
                .as_ref()
                .and_then(bound_set_max)
                .map(|m| (i.name.clone(), m))
        })
        .collect();

    for c in program.callables.iter().filter(|c| {
        matches!(c.kind, HirCallableKind::Defn | HirCallableKind::Transaction)
            && c.owner.is_none()
            && !c.exported
    }) {
        let firing = node_firing(c, &init_maxes);
        let mut live: HashMap<String, i64> = HashMap::new();
        let mut terms: HashMap<String, Vec<DependentTerm>> = HashMap::new();
        let mut ctx = WalkCtx {
            firing: &firing,
            bound_terms: &[],
        };
        let mut sink = Sink {
            live: &mut live,
            terms: &mut terms,
            errors: &mut errors,
        };
        walk_stmts(&c.body.statements, 1, &mut ctx, &mut sink);
        merge_total(&mut capacities, &live);
        merge_dependent(&mut dependent, terms);
    }
    for g in &program.globals {
        let stmt = HirStmt {
            id: g.node,
            span: g.span,
            kind: HirStmtKind::Let {
                name: g.name.clone(),
                names: vec![g.name.clone()],
                ty: g.ty.clone(),
                expr: g.expr.clone(),
                modifiers: g
                    .modifiers
                    .iter()
                    .map(|m| crate::ast::Annotation {
                        name: m.clone(),
                        value: None,
                    })
                    .collect(),
            },
        };
        let mut live: HashMap<String, i64> = HashMap::new();
        let mut terms: HashMap<String, Vec<DependentTerm>> = HashMap::new();
        let mut ctx = WalkCtx {
            firing: &Firing::Static(1),
            bound_terms: &[],
        };
        let mut sink = Sink {
            live: &mut live,
            terms: &mut terms,
            errors: &mut errors,
        };
        walk_stmt(&stmt, 1, &mut ctx, &mut sink);
        merge_total(&mut capacities, &live);
        merge_dependent(&mut dependent, terms);
    }

    let storage_classes = collect_storage_classes(program);
    (capacities, dependent, errors, storage_classes)
}

fn collect_storage_classes(program: &HirProgram) -> HashMap<String, SpawnStorage> {
    let mut out = HashMap::new();
    for c in program.callables.iter().filter(|c| {
        matches!(c.kind, HirCallableKind::Defn | HirCallableKind::Transaction)
            && c.owner.is_none()
            && !c.exported
    }) {
        collect_callable_storage(c, &mut out);
    }
    for g in &program.globals {
        if let Some(e) = &g.expr {
            walk_expr_for_storage(e, &mut out);
        }
    }
    out
}

/// Storage classes declared by one callable body.
fn collect_callable_storage(c: &HirCallable, out: &mut HashMap<String, SpawnStorage>) {
    for s in &c.body.statements {
        walk_stmt_for_storage(s, out);
    }
}

fn walk_stmt_for_storage(s: &HirStmt, out: &mut HashMap<String, SpawnStorage>) {
    match &s.kind {
        HirStmtKind::Let { expr, .. } => {
            if let Some(e) = expr {
                walk_expr_for_storage(e, out);
            }
        }
        HirStmtKind::Assign(l, r) => {
            walk_expr_for_storage(l, out);
            walk_expr_for_storage(r, out);
        }
        HirStmtKind::ArrowAssign { target, value, .. } => {
            if let Some(t) = target {
                walk_expr_for_storage(t, out);
            }
            walk_expr_for_storage(value, out);
        }
        HirStmtKind::Term(Some(e)) | HirStmtKind::EndProgram(Some(e)) | HirStmtKind::Tail(e) => {
            walk_expr_for_storage(e, out);
        }
        HirStmtKind::Expression(e) | HirStmtKind::Gate(e) | HirStmtKind::Wait(e) => {
            walk_expr_for_storage(e, out)
        }
        HirStmtKind::Guarded(_, body) => {
            for s in body {
                walk_stmt_for_storage(s, out);
            }
        }
        HirStmtKind::Block(b) | HirStmtKind::SyncBlock(b) => {
            for s in b {
                walk_stmt_for_storage(s, out);
            }
        }
        _ => {}
    }
}

fn walk_expr_for_storage(e: &HirExpr, out: &mut HashMap<String, SpawnStorage>) {
    match &e.kind {
        HirExprKind::Spawn {
            type_name, storage, ..
        } if *storage != SpawnStorage::Pooled => {
            out.entry(type_name.clone()).or_insert(*storage);
        }
        HirExprKind::Spawn { args, .. }
        | HirExprKind::Call { args, .. }
        | HirExprKind::List(args)
        | HirExprKind::Tuple(args) => {
            for a in args {
                walk_expr_for_storage(a, out);
            }
        }
        HirExprKind::Binary { left, right, .. } => {
            walk_expr_for_storage(left, out);
            walk_expr_for_storage(right, out);
        }
        HirExprKind::Unary { inner, .. }
        | HirExprKind::Deref(inner)
        | HirExprKind::AddrOf(inner)
        | HirExprKind::Cast { inner, .. }
        | HirExprKind::Consume(inner)
        | HirExprKind::IsType { inner, .. } => walk_expr_for_storage(inner, out),
        HirExprKind::Field { receiver, .. }
        | HirExprKind::Index(receiver, _)
        | HirExprKind::Reflect { receiver, .. } => walk_expr_for_storage(receiver, out),
        HirExprKind::MethodCall { receiver, args, .. } => {
            walk_expr_for_storage(receiver, out);
            for a in args {
                walk_expr_for_storage(a, out);
            }
        }
        HirExprKind::If {
            condition,
            then_branch,
            else_branch,
        } => {
            walk_expr_for_storage(condition, out);
            walk_expr_for_storage(then_branch, out);
            if let Some(e) = else_branch {
                walk_expr_for_storage(e, out);
            }
        }
        HirExprKind::Match { scrutinee, arms } => {
            walk_expr_for_storage(scrutinee, out);
            for arm in arms {
                if let Some(g) = &arm.guard {
                    walk_expr_for_storage(g, out);
                }
                walk_expr_for_storage(&arm.body, out);
            }
        }
        HirExprKind::Slice {
            array,
            start,
            end,
            stride,
        } => {
            walk_expr_for_storage(array, out);
            for b in [start, end, stride].into_iter().flatten() {
                walk_expr_for_storage(b, out);
            }
        }
        HirExprKind::StructLiteral { fields, .. } => {
            for (_, f) in fields {
                walk_expr_for_storage(f, out);
            }
        }
        HirExprKind::Range { start, end, .. } => {
            walk_expr_for_storage(start, out);
            walk_expr_for_storage(end, out);
        }
        HirExprKind::Block(stmts) => {
            for s in stmts {
                walk_stmt_for_storage(s, out);
            }
        }
        _ => {}
    }
}

struct WalkCtx<'a> {
    firing: &'a Firing,
    bound_terms: &'a [PoolBound],
}

/// Mutable walk accumulator (pool counts, dependent terms, diagnostics).
struct Sink<'a> {
    live: &'a mut HashMap<String, i64>,
    terms: &'a mut HashMap<String, Vec<DependentTerm>>,
    errors: &'a mut Vec<String>,
}

fn node_firing(c: &super::program::HirCallable, init_maxes: &HashMap<String, i64>) -> Firing {
    if !c.is_reactive {
        return Firing::Static(1);
    }
    let Some(pre) = c.contract.as_ref().map(|ct| &ct.pre) else {
        return Firing::Unprovable;
    };
    match &pre.kind {
        HirExprKind::Literal(super::expr::HirLiteral::Bool(true)) => Firing::Unprovable,
        HirExprKind::Binary {
            op: crate::ast::BinaryOpKind::Lt | crate::ast::BinaryOpKind::Le,
            right,
            ..
        } => match &right.kind {
            HirExprKind::Literal(super::expr::HirLiteral::Int(n)) if *n >= 0 => {
                let inclusive = matches!(
                    pre.kind,
                    HirExprKind::Binary {
                        op: crate::ast::BinaryOpKind::Le,
                        ..
                    }
                );
                Firing::Static(if inclusive { n + 1 } else { *n })
            }
            HirExprKind::Identifier(name) => match init_maxes.get(name) {
                Some(&max) => Firing::Static(max),
                None => Firing::Dependent(PoolBound::Var(name.clone())),
            },
            _ => Firing::Unprovable,
        },
        _ => Firing::Unprovable,
    }
}

fn bound_set_max(bound: &BoundSpec) -> Option<i64> {
    match bound {
        BoundSpec::Single(term) => bound_term_value(term),
        BoundSpec::Range(_, hi) => bound_term_value(hi),
        BoundSpec::Choice(parts) => parts
            .iter()
            .map(bound_set_max)
            .try_fold(i64::MIN, |acc, v| v.map(|v| acc.max(v))),
    }
}

fn bound_term_value(term: &BoundTerm) -> Option<i64> {
    match term {
        BoundTerm::Lit(n) => Some(*n),
        BoundTerm::Ref(_) => None,
    }
}

fn foreach_bound(list: &HirExpr) -> Option<PoolBound> {
    match &list.kind {
        HirExprKind::Range { start, end, .. } => match (&start.kind, &end.kind) {
            (
                HirExprKind::Literal(super::expr::HirLiteral::Int(_)),
                HirExprKind::Literal(super::expr::HirLiteral::Int(_)),
            ) => None,
            (_, HirExprKind::Identifier(_) | HirExprKind::Field { .. }) => hir_expr_bound(end),
            _ => None,
        },
        _ => None,
    }
}

/// Project an HIR expression onto the provable bound shape (shared with the
/// AST analysis via `PoolBound`).
fn hir_expr_bound(e: &HirExpr) -> Option<PoolBound> {
    match &e.kind {
        HirExprKind::Literal(super::expr::HirLiteral::Int(n)) => Some(PoolBound::Literal(*n)),
        HirExprKind::Identifier(n) => Some(PoolBound::Var(n.clone())),
        HirExprKind::Field { receiver, name } => {
            hir_expr_bound(receiver).map(|b| PoolBound::Field(Box::new(b), name.clone()))
        }
        _ => None,
    }
}

fn walk_stmts(stmts: &[HirStmt], multiplier: i64, ctx: &mut WalkCtx, sink: &mut Sink<'_>) {
    for s in stmts {
        walk_stmt(s, multiplier, ctx, sink);
    }
}

fn walk_stmt(stmt: &HirStmt, multiplier: i64, ctx: &mut WalkCtx, sink: &mut Sink<'_>) {
    match &stmt.kind {
        HirStmtKind::Foreach { list, body, .. } => {
            let count = match &list.kind {
                HirExprKind::Range {
                    start,
                    end,
                    inclusive,
                } => match (&start.kind, &end.kind) {
                    (
                        HirExprKind::Literal(super::expr::HirLiteral::Int(s)),
                        HirExprKind::Literal(super::expr::HirLiteral::Int(e)),
                    ) if *s <= *e => Some((if *inclusive { e - s + 1 } else { e - s }).max(0)),
                    _ => None,
                },
                HirExprKind::List(elems) => Some(elems.len() as i64),
                _ => None,
            };
            match count {
                Some(c) => walk_stmts(body, multiplier * c, ctx, sink),
                None => {
                    if let Some(bound) = foreach_bound(list) {
                        let nested = ctx.bound_terms;
                        let extended: Vec<PoolBound> = nested
                            .iter()
                            .cloned()
                            .chain(std::iter::once(bound))
                            .collect();
                        let mut inner_ctx = WalkCtx {
                            firing: ctx.firing,
                            bound_terms: &extended,
                        };
                        walk_stmts(body, multiplier, &mut inner_ctx, sink);
                    } else {
                        let mut inner_live: HashMap<String, i64> = HashMap::new();
                        let mut inner_terms: HashMap<String, Vec<DependentTerm>> = HashMap::new();
                        let mut inner_errors = Vec::new();
                        let extended: Vec<PoolBound> = ctx.bound_terms.to_vec();
                        let mut inner_ctx = WalkCtx {
                            firing: ctx.firing,
                            bound_terms: &extended,
                        };
                        let mut inner_sink = Sink {
                            live: &mut inner_live,
                            terms: &mut inner_terms,
                            errors: &mut inner_errors,
                        };
                        walk_stmts(body, 0, &mut inner_ctx, &mut inner_sink);
                        for e in inner_errors {
                            sink.errors.push(e);
                        }
                        for (base, ts) in inner_terms {
                            sink.terms.entry(base).or_default().extend(ts);
                        }
                    }
                }
            }
        }
        HirStmtKind::Guarded(_, body) => walk_stmts(body, multiplier, ctx, sink),
        HirStmtKind::Block(body) | HirStmtKind::SyncBlock(body) => {
            walk_stmts(body, multiplier, ctx, sink)
        }
        HirStmtKind::Assign(_, rhs) => walk_expr(rhs, multiplier, ctx, sink),
        HirStmtKind::Term(Some(e)) | HirStmtKind::EndProgram(Some(e)) | HirStmtKind::Tail(e) => {
            walk_expr(e, multiplier, ctx, sink)
        }
        HirStmtKind::Expression(e) | HirStmtKind::Gate(e) | HirStmtKind::Wait(e) => {
            walk_expr(e, multiplier, ctx, sink)
        }
        HirStmtKind::FreeHint(_) | HirStmtKind::KeepHint(_) => {}
        HirStmtKind::Let { expr: Some(e), .. } => walk_expr(e, multiplier, ctx, sink),
        _ => {}
    }
}

fn walk_expr(expr: &HirExpr, multiplier: i64, ctx: &mut WalkCtx, sink: &mut Sink<'_>) {
    match &expr.kind {
        HirExprKind::Spawn {
            type_name,
            args,
            storage,
        } => record_spawn(type_name, args, (*storage, multiplier), ctx, sink),

        HirExprKind::Binary { left, right, .. } => {
            walk_expr(left, multiplier, ctx, sink);
            walk_expr(right, multiplier, ctx, sink);
        }
        HirExprKind::Call { args, .. } | HirExprKind::List(args) | HirExprKind::Tuple(args) => {
            for a in args {
                walk_expr(a, multiplier, ctx, sink);
            }
        }
        HirExprKind::Cast { inner, .. }
        | HirExprKind::IsType { inner, .. }
        | HirExprKind::Consume(inner)
        | HirExprKind::Deref(inner)
        | HirExprKind::AddrOf(inner) => walk_expr(inner, multiplier, ctx, sink),
        HirExprKind::Field { receiver, .. }
        | HirExprKind::Index(receiver, _)
        | HirExprKind::Reflect { receiver, .. } => walk_expr(receiver, multiplier, ctx, sink),
        HirExprKind::MethodCall { receiver, args, .. } => {
            walk_expr(receiver, multiplier, ctx, sink);
            for a in args {
                walk_expr(a, multiplier, ctx, sink);
            }
        }
        HirExprKind::If {
            condition,
            then_branch,
            else_branch,
        } => {
            walk_expr(condition, multiplier, ctx, sink);
            walk_expr(then_branch, multiplier, ctx, sink);
            if let Some(e) = else_branch {
                walk_expr(e, multiplier, ctx, sink);
            }
        }
        HirExprKind::Match { scrutinee, arms } => {
            walk_expr(scrutinee, multiplier, ctx, sink);
            for arm in arms {
                if let Some(g) = &arm.guard {
                    walk_expr(g, multiplier, ctx, sink);
                }
                walk_expr(&arm.body, multiplier, ctx, sink);
            }
        }
        HirExprKind::Slice {
            array,
            start,
            end,
            stride,
        } => {
            walk_expr(array, multiplier, ctx, sink);
            for b in [start, end, stride].into_iter().flatten() {
                walk_expr(b, multiplier, ctx, sink);
            }
        }
        HirExprKind::StructLiteral { fields, .. } => {
            for (_, f) in fields {
                walk_expr(f, multiplier, ctx, sink);
            }
        }
        HirExprKind::Range { start, end, .. } => {
            walk_expr(start, multiplier, ctx, sink);
            walk_expr(end, multiplier, ctx, sink);
        }
        _ => {}
    }
}

/// Record one spawn site's pool contribution (storage-kind gate + firing
/// multiplicity). `(storage, multiplier)` keeps the parameter count sane.
fn record_spawn(
    type_name: &str,
    args: &[HirExpr],
    (storage, multiplier): (SpawnStorage, i64),
    ctx: &mut WalkCtx<'_>,
    sink: &mut Sink<'_>,
) {
    if storage != SpawnStorage::Pooled {
        for a in args {
            walk_expr(a, multiplier, ctx, sink);
        }
        return;
    }
    match ctx.firing {
        Firing::Static(n) if ctx.bound_terms.is_empty() => {
            let entry = sink.live.entry(type_name.to_string()).or_insert(0);
            *entry += multiplier * (*n).max(1);
        }
        Firing::Static(n) => {
            let bound = product(ctx.bound_terms);
            let entry = sink.terms.entry(type_name.to_string()).or_default();
            entry.push(DependentTerm {
                multiplier: multiplier * (*n).max(1),
                bound,
            });
        }
        Firing::Dependent(countdown_bound) => {
            let mut bounds: Vec<PoolBound> = Vec::with_capacity(ctx.bound_terms.len() + 1);
            bounds.push(countdown_bound.clone());
            bounds.extend(ctx.bound_terms.iter().cloned());
            let bound = product(&bounds);
            let entry = sink.terms.entry(type_name.to_string()).or_default();
            entry.push(DependentTerm { multiplier, bound });
        }
        Firing::Unprovable => {
            sink.errors.push(format!(
                "spawn of '{}' is not statically bounded — the pool must be predictably \
                         inexhaustible; spawn inside a countdown node with a compile-time constant \
                         or runtime-field bound",
                type_name
            ));
        }
    }
    for a in args {
        walk_expr(a, multiplier, ctx, sink);
    }
}

fn product(bounds: &[PoolBound]) -> PoolBound {
    if bounds.is_empty() {
        return PoolBound::Literal(1);
    }
    let mut acc = bounds[0].clone();
    for b in &bounds[1..] {
        acc = PoolBound::Mul(Box::new(acc), Box::new(b.clone()));
    }
    acc
}

/// Fold one callable's dependent terms into the program map.
fn merge_dependent(
    out: &mut HashMap<String, Vec<DependentTerm>>,
    terms: HashMap<String, Vec<DependentTerm>>,
) {
    for (base, ts) in terms {
        out.entry(base).or_default().extend(ts);
    }
}

fn merge_total(out: &mut HashMap<String, usize>, live: &HashMap<String, i64>) {
    for (base, n) in live {
        let entry = out.entry(base.clone()).or_insert(0);
        *entry += (*n as usize).max(1);
    }
}
