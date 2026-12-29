//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//
//! 2026-12-29: project closed, call-only function values into direct calls.
//! Retire the lossless AST projection when all emitters consume checked HIR.

use super::{BodyBindings, CallableInfo, Declarations, DefId, HirCallable};
use crate::ast::{Statement, TopLevel};
use crate::hir::{
    HirValueKey as Key, expr::HirExprKind as E, stmt::HirStmtKind as S, to_ast, walk,
};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub(super) struct Aliases {
    targets: BTreeMap<Key, DefId>,
    unstable: BTreeSet<DefId>,
}

impl Aliases {
    pub fn discover(
        callable: &HirCallable,
        bindings: &mut BodyBindings,
        declarations: &Declarations<'_>,
    ) -> Self {
        let mut result = Self::default();
        let mut copies = BTreeSet::new();
        for stmt in &callable.body.statements {
            let S::Let {
                names,
                expr: Some(init),
                modifiers,
                ..
            } = &stmt.kind
            else {
                continue;
            };
            let E::Identifier(name) = &init.kind else {
                continue;
            };
            if names.len() > 1 || !modifiers.is_empty() {
                continue;
            }
            let target = match bindings.uses.get(&init.id) {
                Some(key) => result.targets.get(key).copied(),
                None => declarations.function_value(name),
            };
            let Some(id) = target else { continue };
            let key = Key::Let {
                statement: stmt.id,
                binding: 0,
            };
            let params = declarations
                .get(id)
                .params
                .iter()
                .map(|(_, t)| t.clone())
                .collect::<Vec<_>>();
            if bindings
                .functions
                .entry(key.clone())
                .or_insert_with(|| params.clone())
                != &params
            {
                result.unstable.insert(id);
            }
            copies.insert(init.id);
            result.targets.insert(key, id);
        }
        // A call's callee is separate from identifier uses. Any other use
        // (including an assignment target or address) invalidates the family.
        for (node, key) in &bindings.uses {
            if !copies.contains(node)
                && let Some(id) = result.targets.get(key)
            {
                result.unstable.insert(*id);
            }
        }
        result
    }

    pub fn rewrite(
        self,
        source: &CallableInfo<'_>,
        callable: &mut HirCallable,
        bindings: &BodyBindings,
        declarations: &Declarations<'_>,
    ) -> Option<Vec<Statement>> {
        let body = &mut callable.body.statements;
        if self.targets.is_empty()
            || source.owner.is_some()
            || bindings.opaque
            || to_ast::stmt_body(body)?.as_slice() != source.body
        {
            return None;
        }
        let mut targets = self.targets;
        targets.retain(|_, id| {
            !self.unstable.contains(id)
                && !bindings.bound_names.contains(declarations.get(*id).name)
        });
        if targets.is_empty() {
            return None;
        }
        let mut calls = 0;
        walk::walk_body_mut(body, &mut |expr| {
            let E::Call { callee, .. } = &mut expr.kind else {
                return;
            };
            let Some(Some(key)) = bindings.shadowed.get(&expr.id) else {
                return;
            };
            if let Some(id) = targets.get(key) {
                *callee = declarations.get(*id).name.to_owned();
                calls += 1;
            }
        });
        if calls == 0 {
            return None;
        }
        body.retain(|stmt| {
            !targets.contains_key(&Key::Let {
                statement: stmt.id,
                binding: 0,
            })
        });
        to_ast::stmt_body(body)
    }
}

/// 2026-12-29: both native routes need the same direct edge. Recheck
/// the result so direct contracts and section checks see the actual target.
pub(crate) fn elaborate(items: &mut [TopLevel]) -> bool {
    let mut ids = super::IdSupply::default();
    let declarations = Declarations::new(items, &mut ids);
    let mut edits = Vec::new();
    for source in declarations.entries.iter().filter(|s| s.owner.is_none()) {
        if !source
            .body
            .iter()
            .any(|stmt| candidate(stmt, &declarations))
        {
            continue;
        }
        let mut callable = source.lower(&mut ids);
        let mut bindings = crate::hir::fact_layer::body_bindings(&callable);
        let aliases = Aliases::discover(&callable, &mut bindings, &declarations);
        if let Some(body) = aliases.rewrite(source, &mut callable, &bindings, &declarations) {
            edits.push((source.item_index, body));
        }
    }
    let changed = !edits.is_empty();
    for (index, replacement) in edits {
        let body = free_body(&mut items[index]).expect("free callable in current revision");
        *body = replacement;
    }
    changed
}

fn candidate(stmt: &Statement, declarations: &Declarations<'_>) -> bool {
    matches!(stmt, Statement::Let {
        expr: Some(crate::ast::Expr::Identifier(name)), ..
    } if declarations.function_value(name).is_some())
}

fn free_body(item: &mut TopLevel) -> Option<&mut Vec<Statement>> {
    match item {
        TopLevel::Definition(d) => Some(&mut d.body),
        TopLevel::Transaction(t) => Some(&mut t.body),
        TopLevel::Export(e) => free_body(&mut e.inner),
        TopLevel::SyncGroup { item, .. } => free_body(item),
        _ => None,
    }
}
