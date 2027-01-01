//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//
//! 2026-12-31 (#346) Project one immutable read into an independent scalar
//! proof. Never publish a scalarized signature to ordinary callers. Retire
//! this bridge when the verifier accepts typed HIR projection terms.
mod scopes;

use super::{BodyTypeModel, WordPredicate};
use crate::analysis::coll_storage::{CollStorage, TypeShapes, coll_storage_mode};
use crate::ast::{BinaryOpKind, Expr, Statement, TopLevel, Type};
use crate::hir::{
    expr::{HirExpr, HirExprKind as E, HirLiteral},
    fact_layer::{BodyBindings, BodyTargets, CallTarget, body_bindings, body_parameter},
    ids::{DefId, ItemId},
    ownership::HirValueKey,
    program::{HirCallable, HirOutput, HirProgram, HirTypeDefKind},
    stmt::{HirStmt, HirStmtKind as S},
    type_shapes::HirShapes,
};
use briev_verify::domain::ScalarModel;
use std::collections::{HashMap, HashSet};

pub(super) struct Projections<'a> {
    declarations: Vec<Option<&'a HirCallable>>,
    targets: BodyTargets,
    fields: HashMap<&'a str, (ItemId, &'a str, &'a Type)>,
    collections: HashSet<&'a str>,
    getters: HashMap<DefId, (ItemId, Vec<WordPredicate>)>,
}

impl<'a> Projections<'a> {
    pub(super) fn new(
        items: &'a [TopLevel],
        program: &'a HirProgram,
        origins: &[std::ops::Range<usize>],
        model: &BodyTypeModel<'_>,
    ) -> Self {
        let shapes = HirShapes::from_program(program);
        let mut result = Self {
            targets: BodyTargets::new(program),
            declarations: origins
                .iter()
                .map(|range| match program.callables.get(range.clone()) {
                    Some([c])
                        if c.owner.is_none() && c.kind == crate::hir::HirCallableKind::Defn =>
                    {
                        Some(c)
                    }
                    _ => None,
                })
                .collect(),
            fields: HashMap::new(),
            collections: HashSet::new(),
            getters: HashMap::new(),
        };
        let mut seen = HashSet::new();
        for def in &program.type_defs {
            if !seen.insert(def.name.as_str()) {
                result.fields.remove(def.name.as_str());
                result.collections.remove(def.name.as_str());
                continue;
            }
            let Some(TopLevel::TypeDef(source)) = items.get(def.declaration_order) else {
                continue;
            };
            if !plain(def, source, model) {
                continue;
            }
            if def.is_coll
                && matches!(
                    coll_storage_mode(&source.body.slots, shapes.nested_map()),
                    Some(CollStorage::HeapGrowable)
                )
            {
                result.collections.insert(&def.name);
                continue;
            }
            if let Some((name, ty)) = scalar_field(def, source, model) {
                result.fields.insert(&def.name, (def.item, name, ty));
            }
        }
        result.index_getters(items);
        result
    }

    fn index_getters(&mut self, items: &[TopLevel]) {
        for (index, item) in items.iter().enumerate() {
            let TopLevel::Definition(_) = item else {
                continue;
            };
            let Some(c) = self.declarations[index] else {
                continue;
            };
            let Some((owner, _, scalar)) = self.field(c) else {
                continue;
            };
            let Some(value) = returned(c) else { continue };
            // 2026-12-31: replacing a call with its value erases the call
            // obligation. Retain the checked entry for replay at the call.
            // A watchdog can change the result even with a proven entry.
            let Some(contract) = &c.contract else {
                continue;
            };
            if contract.watchdog.is_none()
                && matches!(&c.outputs,Some(HirOutput::Single(ty)) if ty==scalar)
                && self.direct_field(c, value)
                && let Some(entry) = self.entry(c)
            {
                self.getters.insert(c.id, (owner, entry));
            }
        }
    }

    fn field(&self, c: &HirCallable) -> Option<(ItemId, &'a str, &'a Type)> {
        let [param] = c.params.as_slice() else {
            return None;
        };
        let Type::Custom(key) = &param.ty else {
            return None;
        };
        if c.variadic || !c.type_params.is_empty() {
            return None;
        }
        self.fields.get(key.as_str()).copied()
    }

    fn direct_field(&self, c: &HirCallable, value: &HirExpr) -> bool {
        matches!(value.kind, E::Field { .. }) && self.checked_field(c, value, &body_bindings(c))
    }

    fn checked_field(&self, c: &HirCallable, value: &HirExpr, bindings: &BodyBindings) -> bool {
        let Some((_, field, ty)) = self.field(c) else {
            return false;
        };
        let E::Field { receiver, name } = &value.kind else {
            return false;
        };
        name == field
            && value.ty.as_ref() == Some(ty)
            && receiver.ty.as_ref() == Some(&c.params[0].ty)
            && bindings.uses.get(&receiver.id) == Some(&body_parameter(c, 0))
    }

    // A one-statement forwarding body has exactly its entry facts at
    // the call. Do not lift conditions out of disjunctions or expressions
    // that could change the value before the call.
    fn entry(&self, c: &HirCallable) -> Option<Vec<WordPredicate>> {
        let pre = &c.contract.as_ref()?.pre;
        let mut facts = Vec::new();
        if matches!(pre.kind, E::Literal(HirLiteral::Bool(true))) {
            return Some(facts);
        }
        let bindings = self.targets.entry_bindings(c, pre);
        let mut pending = vec![pre];
        while let Some(expr) = pending.pop() {
            let E::Binary { op, left, right } = &expr.kind else {
                return None;
            };
            if *op == BinaryOpKind::And {
                pending.extend([right.as_ref(), left.as_ref()]);
                continue;
            }
            let (field, literal, flipped) = match (&left.kind, &right.kind) {
                (_, E::Literal(HirLiteral::Int(n))) => (left, *n, false),
                (E::Literal(HirLiteral::Int(n)), _) => (right, *n, true),
                _ => return None,
            };
            if !self.checked_field(c, field, &bindings) {
                return None;
            }
            facts.push(WordPredicate::comparison(*op, literal, flipped)?);
        }
        Some(facts)
    }

    fn forwards(&self, c: &HirCallable, value: &HirExpr, owner: ItemId) -> bool {
        let E::Call { args, .. } = &value.kind else {
            return false;
        };
        let [arg] = args.as_slice() else { return false };
        let (bindings, calls) = self.targets.resolve(c);
        let Some(CallTarget::Callable(id)) = calls.get(&value.id) else {
            return false;
        };
        let Some((target, required)) = self.getters.get(id) else {
            return false;
        };
        *target == owner
            && arg.ty.as_ref() == Some(&c.params[0].ty)
            && bindings.uses.get(&arg.id) == Some(&body_parameter(c, 0))
            && (required.is_empty()
                || self
                    .entry(c)
                    .is_some_and(|facts| WordPredicate::entails(&facts, required)))
    }

    pub(super) fn project(&self, index: usize, item: &TopLevel) -> Option<TopLevel> {
        let TopLevel::Definition(d) = item else {
            return None;
        };
        let c = self.declarations.get(index).copied().flatten()?;
        if !d.type_params.is_empty() || d.variadic_param.is_some() || !d.contract.explicit {
            return None;
        }
        if let Some(count) = self.literal_count(c) {
            let mut projected = d.clone();
            projected.body = vec![Statement::Term(Some(Expr::Decimal(count)))];
            return Some(TopLevel::Definition(projected));
        }
        let (owner, _, scalar) = self.field(c)?;
        let param = &c.params[0].name;
        let value = returned(c)?;
        if !self.direct_field(c, value) && !self.forwards(c, value, owner) {
            return None;
        }
        let mut projected = d.clone();
        let atom = format!("projection#{param}");
        self.rewrite_contract(c, &mut projected.contract, &atom)?;
        projected.parameters = vec![(atom.clone(), scalar.clone())];
        projected.body = vec![Statement::Term(Some(Expr::Identifier(atom)))];
        Some(TopLevel::Definition(projected))
    }

    // 2027-01-01: normalization may clone the AST and replace constants.
    // Follow corresponding child edges, never pointer addresses or a queue
    // of field names. Retire this bridge with AST proof terms.
    fn rewrite_contract(
        &self,
        c: &HirCallable,
        source: &mut crate::ast::Contract,
        atom: &str,
    ) -> Option<()> {
        let checked = c.contract.as_ref()?;
        let rewrite = |expr: &mut Expr, hir: &HirExpr| {
            let bindings = self.targets.entry_bindings(c, hir);
            ContractRead {
                projections: self,
                callable: c,
                bindings: &bindings,
                aliases: Vec::new(),
                atom,
            }
            .rewrite(expr, hir)
        };
        rewrite(&mut source.pre_condition, &checked.pre)?;
        rewrite(&mut source.post_condition, &checked.post)?;
        match (&mut source.watchdog, &checked.watchdog) {
            (None, None) => Some(()),
            (Some(w), Some(h)) => {
                rewrite(&mut w.condition, &h.condition)?;
                match (&mut w.fallback, &h.fallback) {
                    (None, None) => Some(()),
                    (Some(a), Some(b)) => rewrite(a, b),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    fn literal_count(&self, c: &HirCallable) -> Option<i64> {
        let [binding, ret] = c.body.statements.as_slice() else {
            return None;
        };
        let S::Let {
            name,
            names,
            ty: Some(ty @ Type::Applied(base, args)),
            expr: Some(expr),
            modifiers,
        } = &binding.kind
        else {
            return None;
        };
        let E::List(elements) = &expr.kind else {
            return None;
        };
        if !self.collections.contains(base.as_str())
            || !modifiers.is_empty()
            || names.len() > 1
            || args.len() != 1
            || c.params.iter().any(|p| &p.name == name)
            || !elements
                .iter()
                .all(|e| matches!(e.kind, E::Literal(HirLiteral::Int(_))))
        {
            return None;
        }
        returns_count(c, binding, ret, ty).then_some(())?;
        i64::try_from(elements.len()).ok()
    }
}

fn returns_count(c: &HirCallable, binding: &HirStmt, ret: &HirStmt, ty: &Type) -> bool {
    let (S::Term(Some(value)) | S::Tail(value)) = &ret.kind else {
        return false;
    };
    let E::MethodCall {
        receiver,
        name: op,
        args,
        ..
    } = &value.kind
    else {
        return false;
    };
    let key = HirValueKey::Let {
        statement: binding.id,
        binding: 0,
    };
    op == "Count#"
        && args.is_empty()
        && receiver.ty.as_ref() == Some(ty)
        && body_bindings(c).uses.get(&receiver.id) == Some(&key)
}

fn returned(c: &HirCallable) -> Option<&HirExpr> {
    let [ret] = c.body.statements.as_slice() else {
        return None;
    };
    match &ret.kind {
        S::Term(Some(v)) | S::Tail(v) => Some(v),
        _ => None,
    }
}

struct ContractRead<'a, 'p> {
    projections: &'a Projections<'p>,
    callable: &'a HirCallable,
    bindings: &'a BodyBindings,
    atom: &'a str,
    aliases: Vec<(String, HirValueKey)>,
}

impl ContractRead<'_, '_> {
    fn rewrite(&mut self, source: &mut Expr, checked: &HirExpr) -> Option<()> {
        let param = &self.callable.params[0].name;
        if let (Expr::Block(_), E::Block(stmts)) = (&*source, &checked.kind) {
            return self.block(source, stmts);
        }
        if let Expr::Match(_, arms) = source
            && matches!(arms.as_slice(),[a] if a.guard.is_none())
        {
            return self.single_match(source, checked);
        }
        match (source, &checked.kind) {
            (slot @ Expr::Field(..), E::Field { receiver, name }) => {
                let Expr::Field(base, field) = slot else {
                    return None;
                };
                if !ident(base, param)
                    || field != name
                    || !matches!(&receiver.kind,E::Identifier(n) if n==param)
                {
                    return None;
                }
                self.projections
                    .checked_field(self.callable, checked, self.bindings)
                    .then_some(())?;
                *slot = Expr::Identifier(self.atom.into());
                Some(())
            }
            (
                Expr::BinaryOp(op, a, b),
                E::Binary {
                    op: other,
                    left,
                    right,
                },
            ) if op == other => {
                self.rewrite(a, left)?;
                self.rewrite(b, right)
            }
            (Expr::UnaryOp(op, a), E::Unary { op: other, inner }) if op == other => {
                self.rewrite(a, inner)
            }
            (Expr::Cast(a, ty), E::Cast { inner, to, .. }) if ty == to => self.rewrite(a, inner),
            (
                Expr::Call(n, args, _),
                E::Call {
                    callee,
                    args: values,
                    ..
                },
            ) if n == callee && !self.aliases.iter().any(|(name, _)| name == n) => {
                self.sequence(args, values)
            }
            (Expr::Tuple(args), E::Tuple(values)) => self.sequence(args, values),
            (
                Expr::If(a, b, c),
                E::If {
                    condition,
                    then_branch,
                    else_branch,
                },
            ) => {
                self.rewrite(a, condition)?;
                self.rewrite(b, then_branch)?;
                self.optional(c.as_deref_mut(), else_branch.as_deref())
            }
            (
                Expr::Match(subject, arms),
                E::Match {
                    scrutinee,
                    arms: branches,
                },
            ) if arms.len() == branches.len() => {
                self.rewrite(subject, scrutinee)?;
                arms.iter_mut().zip(branches).try_for_each(|(a, b)| {
                    if !matches!(a.pattern, crate::ast::Pattern::Wildcard)
                        || !matches!(
                            b.pattern.kind,
                            crate::hir::pattern::HirPatternKind::Wildcard
                        )
                    {
                        return None;
                    }
                    self.optional(a.guard.as_mut(), b.guard.as_ref())?;
                    self.rewrite(&mut a.body, &b.body)
                })
            }
            (Expr::Identifier(n), E::Identifier(other))
                if n == other && n != param && n != self.atom =>
            {
                self.resolve_alias(n, checked)
            }
            (Expr::Decimal(n), E::Literal(HirLiteral::Int(m))) if n == m => Some(()),
            (Expr::Bool(n), E::Literal(HirLiteral::Bool(m))) if n == m => Some(()),
            _ => None,
        }
    }

    fn sequence(&mut self, args: &mut [Expr], values: &[HirExpr]) -> Option<()> {
        (args.len() == values.len()).then_some(())?;
        args.iter_mut()
            .zip(values)
            .try_for_each(|(a, b)| self.rewrite(a, b))
    }

    fn optional(&mut self, a: Option<&mut Expr>, b: Option<&HirExpr>) -> Option<()> {
        match (a, b) {
            (None, None) => Some(()),
            (Some(a), Some(b)) => self.rewrite(a, b),
            _ => None,
        }
    }
}

fn ident(e: &Expr, name: &str) -> bool {
    matches!(e,Expr::Identifier(n) if n==name)
}

fn plain(
    def: &crate::hir::program::HirTypeDef,
    source: &crate::ast::TypeDef,
    model: &BodyTypeModel<'_>,
) -> bool {
    !(source.name != def.name
        || model.overridden.contains(&def.name)
        || def.parent.is_some()
        || def.has_user_operators
        || !def.op_bindings.is_empty()
        || !def.metadata.is_empty()
        || !source.body.projections.is_empty()
        || !source.body.hold_laws.is_empty()
        || !source.ports_in.is_empty()
        || !source.ports_out.is_empty()
        || !source.body.bindings.is_empty()
        || !source.body.modes.is_empty())
}

fn scalar_field<'a>(
    def: &'a crate::hir::program::HirTypeDef,
    source: &'a crate::ast::TypeDef,
    model: &BodyTypeModel<'_>,
) -> Option<(&'a str, &'a Type)> {
    if source.coll || !source.type_params.is_empty() || source.protocol.is_some() {
        return None;
    }
    let [field] = source.body.slots.as_slice() else {
        return None;
    };
    let (HirTypeDefKind::Object { fields } | HirTypeDefKind::Struct { fields }) = &def.kind else {
        return None;
    };
    let [checked] = fields.as_slice() else {
        return None;
    };
    (checked.name == field.name
        && checked.ty == field.ty
        && field.bit_range.is_none()
        && model.resolve(&field.ty) == (ScalarModel::SignedWord { bits: 64 }))
    .then_some((checked.name.as_str(), &checked.ty))
}

#[cfg(test)]
mod tests;
