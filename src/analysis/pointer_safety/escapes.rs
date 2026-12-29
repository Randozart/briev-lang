//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//
//! Local address origins for the early, pre-guard escape check.
//! 2026-12-29: names conflated siblings and expired shadows. Resolve every
//! use on one immutable HIR body. Keep the 2026-12-28 conservative union
//! across writes until path-specific proofs cover all continuing edges.

use super::{
    call_may_carry_pointer, dangling_return_error, dangling_state_error, escaped_param_error,
    is_pointer_type, Taint,
};
use crate::ast::{Expr, Statement, Type};
use crate::errors::TypeError;
use crate::hir::expr::{HirExpr, HirExprKind as E};
use crate::hir::ids::NodeId;
use crate::hir::pattern::{HirPattern, HirPatternKind};
use crate::hir::stmt::{HirStmt, HirStmtKind as S};
use crate::hir::{fact_layer, walk, HirValueKey as Key};
use std::collections::{BTreeMap, BTreeSet, HashMap};

pub(super) fn check(
    params: &[(String, Type)],
    body: &[Statement],
    carriers: &HashMap<String, bool>,
) -> Vec<TypeError> {
    // The only seeds are local address expressions and incoming pointers.
    // Avoid lowering bodies with neither. Add any new origin producer here.
    let mut active = params.iter().any(|(_, ty)| is_pointer_type(ty));
    if !active {
        crate::ast::visit::walk_stmts(body, &mut |expr| active |= matches!(expr, Expr::AddrOf(_)));
    }
    if !active {
        return Vec::new();
    }
    let body = crate::hir::lower_body_statements(body);
    let uses = fact_layer::body_bindings(params, &body);
    let pointer_bindings = pointer_bindings(params, &body, &uses);
    let mut origins = Origins {
        uses,
        pointer_bindings,
        values: BTreeMap::new(),
        carriers,
        changed: false,
    };
    for (index, _) in params
        .iter()
        .enumerate()
        .filter(|(_, (_, ty))| is_pointer_type(ty))
    {
        origins
            .values
            .entry(fact_layer::body_parameter(index))
            .or_default()
            .params
            .insert(index);
    }
    loop {
        origins.changed = false;
        origins.propagate(&body);
        walk::walk_body(&body, &mut |expr| origins.expression_bindings(expr));
        if !origins.changed {
            break;
        }
    }
    let mut errors = Vec::new();
    let mut seen = BTreeSet::new();
    let closed = std::cell::LazyCell::new(|| fact_layer::closed_scalar_borrows(params, &body));
    origins.diagnose(&body, Some(&|| *closed), &mut seen, &mut errors);
    walk::walk_body(&body, &mut |expr| {
        if let E::Block(block) = &expr.kind {
            origins.diagnose(block, None, &mut seen, &mut errors);
        }
    });
    errors
}

struct Origins<'a> {
    uses: BTreeMap<NodeId, Key>,
    /// Declarations whose value is a pointer or slice. An index/field through
    /// one addresses its pointee; every other root addresses the binding's own
    /// storage. Unknown binding shapes keep the conservative local origin.
    pointer_bindings: BTreeSet<Key>,
    values: BTreeMap<Key, Taint>,
    carriers: &'a HashMap<String, bool>,
    changed: bool,
}

fn place(mut expr: &HirExpr) -> Option<&HirExpr> {
    while let E::Field { receiver: base, .. } | E::Index(base, _) = &expr.kind {
        expr = base;
    }
    matches!(expr.kind, E::Identifier(_)).then_some(expr)
}

fn pointer_value(expr: &HirExpr, uses: &BTreeMap<NodeId, Key>, pointers: &BTreeSet<Key>) -> bool {
    match &expr.kind {
        E::AddrOf(_) | E::Slice { .. } => true,
        E::Cast { to, .. } => is_pointer_type(to),
        E::Identifier(_) => uses.get(&expr.id).is_some_and(|key| pointers.contains(key)),
        E::If {
            then_branch,
            else_branch: Some(else_branch),
            ..
        } => {
            pointer_value(then_branch, uses, pointers) && pointer_value(else_branch, uses, pointers)
        }
        E::Block(body) => match body.last().map(|stmt| &stmt.kind) {
            Some(S::Expression(value) | S::Tail(value)) => pointer_value(value, uses, pointers),
            _ => false,
        },
        E::Match { arms, .. } => {
            !arms.is_empty()
                && arms
                    .iter()
                    .all(|arm| pointer_value(&arm.body, uses, pointers))
        }
        _ => false,
    }
}

/// Classify only declarations that definitely carry a pointer/slice value.
/// Unknown shapes intentionally fall back to treating an address as local
/// binding storage, never weakening an escape diagnostic.
fn pointer_bindings(
    params: &[(String, Type)],
    body: &[HirStmt],
    uses: &BTreeMap<NodeId, Key>,
) -> BTreeSet<Key> {
    let mut pointers: BTreeSet<Key> = params
        .iter()
        .enumerate()
        .filter(|(_, (_, ty))| is_pointer_type(ty))
        .map(|(index, _)| fact_layer::body_parameter(index))
        .collect();
    loop {
        let mut changed = scan_statement_lets(body, uses, &mut pointers);
        walk::walk_body(body, &mut |expr| {
            if let E::Block(block) = &expr.kind {
                changed |= scan_statement_lets(block, uses, &mut pointers);
            }
        });
        if !changed {
            return pointers;
        }
    }
}

fn scan_statement_lets(
    statements: &[HirStmt],
    uses: &BTreeMap<NodeId, Key>,
    pointers: &mut BTreeSet<Key>,
) -> bool {
    let mut changed = false;
    for stmt in statements {
        match &stmt.kind {
            S::Let {
                names, ty, expr, ..
            } => {
                let pointer = ty.as_ref().map_or_else(
                    || {
                        expr.as_ref()
                            .is_some_and(|value| pointer_value(value, uses, pointers))
                    },
                    is_pointer_type,
                );
                if pointer {
                    changed |= mark_let_bindings(names, stmt.id, pointers);
                }
            }
            S::Guarded(_, body)
            | S::Block(body)
            | S::SyncBlock(body)
            | S::Defer(body)
            | S::Mutex(body)
            | S::Foreach { body, .. } => {
                changed |= scan_statement_lets(body, uses, pointers);
            }
            S::Match { arms, .. } => {
                changed |= scan_match_arms(arms, uses, pointers);
            }
            _ => {}
        }
    }
    changed
}

fn mark_let_bindings(names: &[String], statement: NodeId, pointers: &mut BTreeSet<Key>) -> bool {
    let mut changed = false;
    for binding in 0..names.len().max(1) as u32 {
        changed |= pointers.insert(Key::Let { statement, binding });
    }
    changed
}

fn scan_match_arms(
    arms: &[crate::hir::stmt::HirStmtMatchArm],
    uses: &BTreeMap<NodeId, Key>,
    pointers: &mut BTreeSet<Key>,
) -> bool {
    let mut changed = false;
    for arm in arms {
        changed |= scan_statement_lets(&arm.body, uses, pointers);
    }
    changed
}

impl Origins<'_> {
    fn merge(&mut self, key: Key, value: Taint) {
        if value.is_empty() {
            return;
        }
        let entry = self.values.entry(key).or_default();
        let size = entry.locals.len() + entry.params.len();
        entry.merge(value);
        self.changed |= size != entry.locals.len() + entry.params.len();
    }

    fn read(&self, expr: &HirExpr) -> Taint {
        self.uses
            .get(&expr.id)
            .and_then(|key| self.values.get(key))
            .cloned()
            .unwrap_or_default()
    }

    fn address(&self, inner: &HirExpr) -> Taint {
        if let E::Deref(pointer) = &inner.kind {
            return self.value(pointer);
        }
        let Some(base) = place(inner) else {
            return self.value(inner);
        };
        let Some(key) = self.uses.get(&base.id) else {
            return Taint::default();
        };
        let origins = self.read(base);
        if base.id != inner.id {
            // A pointer/slice root addresses its pointee. A value root
            // addresses storage inside the aggregate binding; keep both
            // origins when its shape was not resolved.
            if matches!(key, Key::Param { .. }) || self.pointer_bindings.contains(key) {
                return origins;
            }
            let mut out = origins;
            if let E::Identifier(name) = &base.kind {
                out.locals.insert(name.clone());
            }
            return out;
        }
        let mut out = Taint::default();
        if let E::Identifier(name) = &base.kind {
            out.locals.insert(name.clone());
        }
        out
    }

    fn combine<'a>(&self, values: impl Iterator<Item = &'a HirExpr>) -> Taint {
        let mut out = Taint::default();
        for expr in values {
            out.merge(self.value(expr));
        }
        out
    }

    fn value(&self, expr: &HirExpr) -> Taint {
        match &expr.kind {
            E::Identifier(_) => self.read(expr),
            E::AddrOf(inner) => self.address(inner),
            E::Cast { inner, .. }
            | E::Deref(inner)
            | E::Unary { inner, .. }
            | E::Field {
                receiver: inner, ..
            }
            | E::Index(inner, _)
            | E::Consume(inner)
            | E::Await(inner) => self.value(inner),
            E::Binary { left, right, .. } => {
                self.combine([left.as_ref(), right.as_ref()].into_iter())
            }
            E::If {
                then_branch,
                else_branch,
                ..
            } => self.combine(std::iter::once(then_branch.as_ref()).chain(else_branch.as_deref())),
            // Selectors and guards control which value is returned. Only the
            // arm results and their bound inputs carry origins to the result.
            E::Match { arms, .. } => self.combine(arms.iter().map(|arm| &arm.body)),
            E::Block(body) => match body.last().map(|stmt| &stmt.kind) {
                Some(S::Expression(value) | S::Tail(value)) => self.value(value),
                _ => Taint::default(),
            },
            E::Tuple(items) | E::List(items) | E::Spawn { args: items, .. } => {
                self.combine(items.iter())
            }
            E::StructLiteral { fields, .. } => self.combine(fields.iter().map(|(_, value)| value)),
            E::Call { callee, args, .. } if call_may_carry_pointer(callee, self.carriers) => {
                self.combine(args.iter())
            }
            E::MethodCall {
                receiver,
                name,
                args,
                ..
            } if call_may_carry_pointer(name, self.carriers) => {
                self.combine(std::iter::once(receiver.as_ref()).chain(args))
            }
            _ => Taint::default(),
        }
    }

    fn pattern(&mut self, pattern: &HirPattern, source: &Taint) {
        walk::walk_pattern(pattern, &mut |p| {
            if matches!(
                p.kind,
                HirPatternKind::Binding(_) | HirPatternKind::TypedBinding(..)
            ) {
                self.merge(
                    Key::PatternBinding {
                        pattern: p.id,
                        binding: 0,
                    },
                    source.clone(),
                );
            }
        });
    }

    fn expression_bindings(&mut self, expr: &HirExpr) {
        match &expr.kind {
            E::Block(body) => self.propagate(body),
            E::Match { scrutinee, arms } => {
                let source = self.value(scrutinee);
                for arm in arms {
                    self.pattern(&arm.pattern, &source);
                }
            }
            _ => {}
        }
    }

    fn propagate(&mut self, body: &[HirStmt]) {
        for stmt in body {
            self.transfer(stmt);
        }
    }

    fn transfer(&mut self, stmt: &HirStmt) {
        let statement = stmt.id;
        match &stmt.kind {
            S::Let {
                names,
                expr: Some(expr),
                ..
            } => {
                let value = self.value(expr);
                for binding in 0..names.len().max(1) as u32 {
                    self.merge(Key::Let { statement, binding }, value.clone());
                }
            }
            S::Assign(lhs, rhs) => {
                if let Some(key) = place(lhs).and_then(|root| self.uses.get(&root.id)) {
                    self.merge(key.clone(), self.value(rhs));
                }
            }
            S::Foreach { list, body, .. } => {
                self.merge(Key::ForeachItem { statement }, self.value(list));
                self.propagate(body);
            }
            S::Match { expr, arms } => {
                let source = self.value(expr);
                for arm in arms {
                    arm.patterns.iter().for_each(|p| self.pattern(p, &source));
                    self.propagate(&arm.body);
                }
            }
            S::Guarded(_, body)
            | S::Block(body)
            | S::SyncBlock(body)
            | S::Defer(body)
            | S::Mutex(body) => self.propagate(body),
            _ => {}
        }
    }

    fn diagnose(
        &self,
        body: &[HirStmt],
        proof: Option<&dyn Fn() -> bool>,
        seen: &mut BTreeSet<NodeId>,
        errors: &mut Vec<TypeError>,
    ) {
        for stmt in body {
            if !seen.insert(stmt.id) {
                continue;
            }
            match &stmt.kind {
                S::Term(Some(expr)) | S::Tail(expr) => {
                    errors.extend(self.return_error(expr, proof))
                }
                S::Assign(lhs, rhs)
                    if place(lhs).is_some_and(|base| !self.uses.contains_key(&base.id)) =>
                {
                    errors.extend(self.store_error(rhs))
                }
                S::Guarded(_, body)
                | S::Block(body)
                | S::SyncBlock(body)
                | S::Defer(body)
                | S::Mutex(body)
                | S::Foreach { body, .. } => self.diagnose(body, None, seen, errors),
                S::Match { arms, .. } => arms
                    .iter()
                    .for_each(|arm| self.diagnose(&arm.body, None, seen, errors)),
                _ => {}
            }
        }
    }

    fn return_error(&self, expr: &HirExpr, proof: Option<&dyn Fn() -> bool>) -> Option<TypeError> {
        let value = self.value(expr);
        let name = value.locals.first()?;
        // Never allow scalar discharge for nested returns or state stores.
        if proof.is_some_and(|prove| prove()) {
            return None;
        }
        Some(dangling_return_error(name))
    }

    fn store_error(&self, expr: &HirExpr) -> Option<TypeError> {
        let value = self.value(expr);
        value
            .locals
            .first()
            .map(|name| dangling_state_error(name))
            .or_else(|| value.params.first().copied().map(escaped_param_error))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ast::TopLevel;

    fn parse_body(src: &str) -> (Vec<(String, Type)>, Vec<Statement>) {
        let tokens = crate::lexer::tokenize(src).expect("tokenize");
        let items = crate::parser::Parser::new(tokens, src)
            .parse_program()
            .expect("parse");
        let TopLevel::Definition(definition) = &items[0] else {
            panic!("expected one definition");
        };
        (definition.parameters.clone(), definition.body.clone())
    }

    #[test]
    fn same_immutable_body_resolves_sibling_r_declarations_distinctly() {
        let (params, body) = parse_body(
            r#"
defn probe(n: Int) -> Int {
    let r: Int = 1;
    let s: Int = r;
    when n > 0 { let r: Int = 2; term r; };
    term r + s;
};
"#,
        );
        let body = crate::hir::lower_body_statements(&body);
        let uses = fact_layer::body_bindings(&params, &body);
        let mut keys = Vec::new();
        walk::walk_body(&body, &mut |expr| {
            if matches!(&expr.kind, E::Identifier(name) if name == "r") {
                keys.push(
                    uses.get(&expr.id)
                        .cloned()
                        .expect("every r occurrence has a resolved binding"),
                );
            }
        });
        assert_eq!(keys.len(), 3, "expected outer, inner, outer r uses");
        assert_eq!(keys[0], keys[2], "outer r survives the guarded inner scope");
        assert_ne!(keys[0], keys[1], "inner r has its own declaration key");
    }
}
