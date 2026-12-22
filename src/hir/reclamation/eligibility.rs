//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//
//! HIR evidence for a private, replace-only iteration. The solver still
//! uses names, so a second binding of a candidate name invalidates the
//! proof even in a disjoint scope. IDs are local to the checked owner.

use super::graph::Graph;
use crate::hir::{
    expr::{HirExpr, HirExprKind as E, HirLiteral as L},
    ids::NodeId,
    program::HirCallable,
    stmt::{HirStmt, HirStmtKind as S},
    walk,
};
use std::collections::{BTreeMap, BTreeSet};

pub(super) struct Candidate<'a> {
    pub receiver: &'a str,
    pub ty: &'a str,
    pub field: &'a str,
    pub item: &'a str,
    pub body: &'a [HirStmt],
}

#[derive(Default)]
struct Bindings {
    declarations: BTreeMap<String, NodeId>,
    ids: BTreeSet<NodeId>,
}

impl Bindings {
    fn insert(&mut self, name: &str, id: NodeId) -> bool {
        self.ids.insert(id) && self.declarations.insert(name.into(), id).is_none()
    }

    fn collect(&mut self, body: &[HirStmt]) -> bool {
        body.iter().all(|stmt| match &stmt.kind {
            S::Let {
                name,
                names,
                modifiers,
                ..
            } => {
                names.len() <= 1
                    && names.iter().all(|n| n == name)
                    && modifiers.is_empty()
                    && self.insert(name, stmt.id)
            }
            S::Guarded(_, nested) => self.collect(nested),
            S::Expression(_) | S::EndProgram(_) => true,
            _ => false,
        })
    }

    fn visible(&self, expr: &HirExpr, receiver: NodeId) -> bool {
        match &expr.kind {
            E::Identifier(name) => self.declarations.get(name).is_none_or(|id| *id == receiver),
            E::Block(body) => self.clear(body, receiver),
            _ => true,
        }
    }

    fn clear(&self, body: &[HirStmt], receiver: NodeId) -> bool {
        body.iter().all(|stmt| match &stmt.kind {
            S::Let { name, names, .. } => std::iter::once(name)
                .chain(names)
                .all(|n| !self.declarations.contains_key(n)),
            S::Guarded(_, body) | S::Block(body) => self.clear(body, receiver),
            S::FreeHint(n) | S::KeepHint(n) => {
                self.declarations.get(n).is_none_or(|id| *id == receiver)
            }
            S::Expression(_) | S::EndProgram(_) | S::Assign(..) | S::Check(_) => true,
            _ => false,
        })
    }

    fn surrounding(&self, body: &[HirStmt], receiver: NodeId) -> bool {
        let mut clear = self.clear(body, receiver);
        walk::walk_body(body, &mut |e| clear &= self.visible(e, receiver));
        clear
    }
}

fn bound(expr: &HirExpr, receiver: &str) -> bool {
    match &expr.kind {
        E::Literal(L::Int(_)) => true,
        E::Identifier(n) => n != receiver,
        _ => false,
    }
}

fn simple(body: &[HirStmt]) -> bool {
    let mut simple = true;
    walk::walk_body(body, &mut |e| {
        simple &= matches!(
            e.kind,
            E::Identifier(_)
                | E::Call { .. }
                | E::MethodCall { .. }
                | E::Field { .. }
                | E::Index(..)
                | E::Literal(L::Int(_) | L::Bool(_) | L::Bytes(_) | L::Char(_) | L::Float(_))
                | E::Binary { .. }
                | E::Unary { .. }
                | E::Cast { .. }
        )
    });
    simple
}

fn fresh(receiver: &HirStmt) -> Option<(&str, &str, &str)> {
    let S::Let {
        name,
        names,
        expr: Some(expr),
        modifiers,
        ..
    } = &receiver.kind
    else {
        return None;
    };
    let E::StructLiteral {
        type_name,
        fields,
        specs,
    } = &expr.kind
    else {
        return None;
    };
    let [(field, _)] = fields.as_slice() else {
        return None;
    };
    if names.len() > 1
        || names.iter().any(|n| n != name)
        || !modifiers.is_empty()
        || !specs.is_empty()
    {
        return None;
    }
    Some((name, type_name, field))
}

fn loop_bindings(
    site: &Candidate<'_>,
    receiver: NodeId,
    iteration: NodeId,
    index: &Graph,
) -> Option<Bindings> {
    let mut bindings = Bindings::default();
    if !bindings.insert(site.receiver, receiver)
        || !bindings.insert(site.item, iteration)
        || !bindings.collect(site.body)
        || !simple(site.body)
        || bindings
            .declarations
            .keys()
            .any(|name| index.globals.contains_key(name))
    {
        return None;
    }
    Some(bindings)
}

pub(super) fn candidate<'a>(
    owner: &'a HirCallable,
    i: usize,
    index: &Graph,
) -> Option<Candidate<'a>> {
    let scope = &owner.body.statements;
    let receiver = &scope[i];
    let iteration = &scope[i + 1];
    let (name, type_name, field) = fresh(receiver)?;
    let S::Foreach {
        item, list, body, ..
    } = &iteration.kind
    else {
        return None;
    };
    let E::Range { start, end, .. } = &list.kind else {
        return None;
    };
    if !bound(start, name) || !bound(end, name) {
        return None;
    }
    let site = Candidate {
        receiver: name,
        ty: type_name,
        field,
        item,
        body,
    };
    let bindings = loop_bindings(&site, receiver.id, iteration.id, index)?;
    let mut visible = true;
    walk::walk_expr(&owner.contract.as_ref()?.post, &mut |e| {
        visible &= bindings.visible(e, receiver.id)
    });
    if !visible
        || !bindings.surrounding(&scope[..i], receiver.id)
        || !bindings.surrounding(&scope[i + 2..], receiver.id)
    {
        return None;
    }
    Some(site)
}
