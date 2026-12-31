//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//
//! 2026-12-31 (#344) Validate length facts before lowering can erase
//! effects. Replace this veto only with checked binding and alias facts.
use crate::ast::{Expr, Statement, TopLevel, visit};
use crate::domain::{ScalarModel, TypeResolver};
use std::collections::HashSet;

pub(super) fn unsupported(item: &TopLevel, resolve: &TypeResolver<'_>) -> Option<String> {
    let (params, body) = match item {
        TopLevel::Definition(d) => (&d.parameters, &d.body),
        TopLevel::Transaction(t) => (&t.parameters, &t.body),
        TopLevel::Export(e) => return unsupported(&e.inner, resolve),
        TopLevel::SyncGroup { item, .. } => return unsupported(item, resolve),
        _ => return None,
    };
    if !body.iter().any(|s| matches!(s, Statement::Foreach { .. })) {
        return None;
    }
    let mut bases = HashSet::new();
    let mut unsafe_use = false;
    visit::walk_stmts(body, &mut |expr| match expr {
        Expr::Reflect(base, property, _) if property == "Length" => match base.as_ref() {
            Expr::Identifier(name) => {
                bases.insert(name.clone());
            }
            _ => unsafe_use = true,
        },
        Expr::Call(..)
        | Expr::MethodCall(..)
        | Expr::AddrOf(_)
        | Expr::Consume(_)
        | Expr::Deref(_)
        | Expr::Block(_) => unsafe_use = true,
        _ => {}
    });
    let has_length = body.iter().any(|stmt| match stmt {
        Statement::Foreach { list, .. } => has_reflection(list),
        Statement::Let {
            expr: Some(expr), ..
        }
        | Statement::Assign(_, expr) => has_reflection(expr),
        _ => false,
    });
    if !has_length {
        return None;
    }
    let valid = bases.iter().all(|name| {
        let mut found = params.iter().filter(|(n, _)| n == name);
        found
            .next()
            .is_some_and(|(_, ty)| resolve(ty) == ScalarModel::OpaqueHandle)
            && found.next().is_none()
    });
    (unsafe_use || !valid || !immutable(body, &bases)).then(||
        "loop length requires an immutable handle parameter and a body without possible alias writes".into())
}

fn has_reflection(expr: &Expr) -> bool {
    let mut found = false;
    visit::walk_expr(expr, &mut |e| {
        found |= matches!(e, Expr::Reflect(_, key, _) if key == "Length")
    });
    found
}

fn immutable(body: &[Statement], bases: &HashSet<String>) -> bool {
    body.iter().all(|stmt| match stmt {
        Statement::Let { name, names, .. } => {
            !bases.contains(name) && names.iter().all(|n| !bases.contains(n))
        }
        Statement::Assign(Expr::Identifier(n), _) => !bases.contains(n),
        Statement::Guarded(_, inner) => immutable(inner, bases),
        Statement::Foreach { item, body, .. } => !bases.contains(item) && immutable(body, bases),
        Statement::Tail(_) | Statement::Term(_) | Statement::Check(_) => true,
        _ => false,
    })
}
