//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//
//! 2026-12-31 (#341): specialize immutable literal reads before building
//! summaries or admitting a body. Keep every unresolved global in the veto
//! set. Retire this scoped projection when checked HIR supplies binding IDs.

use crate::ast::{Expr, Statement, TopLevel, UnaryOpKind, visit};
use crate::domain::{ScalarModel, TypeResolver, visit_globals};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

type Values = HashMap<String, Expr>;

fn declaration(item: &TopLevel) -> &TopLevel {
    match item {
        TopLevel::Export(e) => declaration(&e.inner),
        TopLevel::SyncGroup { item, .. } => declaration(item),
        _ => item,
    }
}

fn literal(expr: &Expr, model: ScalarModel) -> Option<Expr> {
    match (model, expr) {
        (ScalarModel::Bool, Expr::Bool(_))
        | (ScalarModel::SignedWord { bits: 64 }, Expr::Decimal(_)) => Some(expr.clone()),
        (ScalarModel::SignedWord { bits: 64 }, Expr::UnaryOp(UnaryOpKind::Neg, inner)) => {
            let Expr::Decimal(value) = **inner else {
                return None;
            };
            value.checked_neg().map(Expr::Decimal)
        }
        _ => None,
    }
}

fn values(items: &[TopLevel], resolve: &TypeResolver<'_>) -> Values {
    let mut seen = HashSet::new();
    let mut known = Values::new();
    for item in items {
        let item = declaration(item);
        let mut record = |name| {
            if !seen.insert(name) {
                known.remove(name);
            } else if let TopLevel::Constant(c) = item
                && let Some(value) = literal(&c.expr, resolve(&c.ty))
            {
                known.insert(c.name.clone(), value);
            }
        };
        match item {
            TopLevel::Definition(d) => record(d.name.as_str()),
            TopLevel::Transaction(t) => record(t.name.as_str()),
            TopLevel::ForeignBinding(f) => record(f.effective_briev_name()),
            _ => visit_globals(item, &mut record),
        }
    }
    known
}

pub(super) fn normalize<'a>(
    items: &'a [TopLevel],
    resolve: &TypeResolver<'_>,
) -> Vec<Cow<'a, TopLevel>> {
    let known = values(items, resolve);
    items
        .iter()
        .map(|item| {
            let mut result = Cow::Borrowed(item);
            if known.is_empty() || super::contract_target(item).is_none() {
                return result;
            }
            let mut used = false;
            visit::walk_toplevel(item, &mut |e| {
                used |= matches!(e, Expr::Identifier(n) if known.contains_key(n));
            });
            if used {
                specialize(result.to_mut(), &known);
            }
            result
        })
        .collect()
}

fn specialize(item: &mut TopLevel, known: &Values) {
    let (params, contract, body) = match item {
        TopLevel::Export(e) => return specialize(&mut e.inner, known),
        TopLevel::SyncGroup { item, .. } => return specialize(item, known),
        TopLevel::Definition(d) => (&d.parameters, &mut d.contract, &mut d.body),
        TopLevel::Transaction(t) => (&t.parameters, &mut t.contract, &mut t.body),
        _ => return,
    };
    let mut scope: HashSet<String> = params.iter().map(|(n, _)| n.clone()).collect();
    scope.insert("term".into());
    let bindings = Bindings { known };
    bindings.read(&mut contract.pre_condition, &scope);
    bindings.read(&mut contract.post_condition, &scope);
    bindings.body(body, &mut scope);
}

struct Bindings<'a> {
    known: &'a Values,
}
impl Bindings<'_> {
    fn read(&self, expr: &mut Expr, scope: &HashSet<String>) {
        match expr {
            Expr::Identifier(name) if !scope.contains(name) => {
                if let Some(value) = self.known.get(name) {
                    *expr = value.clone();
                }
            }
            Expr::BinaryOp(_, a, b) => {
                self.read(a, scope);
                self.read(b, scope);
            }
            Expr::UnaryOp(_, inner) | Expr::Cast(inner, _) => self.read(inner, scope),
            Expr::Call(_, args, _) | Expr::Tuple(args) => {
                for arg in args {
                    self.read(arg, scope);
                }
            }
            Expr::If(cond, yes, no) => {
                self.read(cond, scope);
                self.read(yes, scope);
                if let Some(other) = no {
                    self.read(other, scope);
                }
            }
            Expr::Match(scrutinee, arms) => {
                self.read(scrutinee, scope);
                for arm in arms
                    .iter_mut()
                    .filter(|a| matches!(a.pattern, crate::ast::Pattern::Wildcard))
                {
                    if let Some(guard) = &mut arm.guard {
                        self.read(guard, scope);
                    }
                    self.read(&mut arm.body, scope);
                }
            }
            Expr::Block(body) => self.body(body, &mut scope.clone()),
            // Unknown binders and non-scalar operations keep their global veto.
            _ => {}
        }
    }

    fn body(&self, body: &mut [Statement], scope: &mut HashSet<String>) {
        for stmt in body {
            match stmt {
                Statement::Let {
                    name, names, expr, ..
                } => {
                    if let Some(value) = expr {
                        self.read(value, scope);
                    }
                    scope.insert(name.clone());
                    scope.extend(names.iter().cloned());
                }
                Statement::Guarded(cond, inner) => {
                    self.read(cond, scope);
                    self.body(inner, &mut scope.clone());
                }
                Statement::Block(inner) => self.body(inner, &mut scope.clone()),
                Statement::Term(Some(e))
                | Statement::Tail(e)
                | Statement::Gate(e)
                | Statement::Check(e)
                | Statement::Expression(e)
                | Statement::Assign(_, e)
                | Statement::EndProgram(Some(e)) => self.read(e, scope),
                _ => {}
            }
        }
    }
}
