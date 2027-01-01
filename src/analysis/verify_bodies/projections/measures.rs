//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//
//! 2027-01-01 #347/#348/#351. Project a literal's measure on successful
//! construction. No fact about allocation success or contents follows.
//! Replace this bridge when the verifier models checked sequence versions.
use super::*;
use std::collections::BTreeMap;

impl Projections<'_> {
    // 2027-01-01 #351: on normal return a discarded nullary input
    // has no path to a by-value parameter. Do not copy this projection
    // into call summaries or infer anything about repeated observations.
    pub(super) fn preserved_parameter<'a>(&self, c: &'a HirCallable) -> Option<&'a str> {
        let (last, prefix) = c.body.statements.split_last()?;
        let (S::Term(Some(value)) | S::Tail(value)) = &last.kind else {
            return None;
        };
        let E::Identifier(name) = &value.kind else {
            return None;
        };
        if prefix.is_empty() || !prefix.iter().all(discarded_input) {
            return None;
        }
        let bindings = body_bindings(c);
        let (i, p) = c.params.iter().enumerate().find(|(_, p)| p.name == *name)?;
        (bindings.shadowed.is_empty()
            && bindings.uses.get(&value.id) == Some(&body_parameter(c, i))
            && value.ty.as_ref() == Some(&p.ty)
            && matches!(
                self.model.resolve(&p.ty),
                ScalarModel::SignedWord { bits: 64 } | ScalarModel::Bool
            ))
        .then_some(name)
    }

    pub(super) fn literal_measure(&self, c: &HirCallable) -> Option<i64> {
        let [binding, middle @ .., ret] = c.body.statements.as_slice() else {
            return None;
        };
        let S::Let {
            name,
            names,
            ty: Some(ty),
            expr: Some(expr),
            modifiers,
        } = &binding.kind
        else {
            return None;
        };
        if !modifiers.is_empty() || names.len() > 1 || c.params.iter().any(|p| &p.name == name) {
            return None;
        }
        let (S::Term(Some(value)) | S::Tail(value)) = &ret.kind else {
            return None;
        };
        if expr.ty.as_ref() != Some(ty) {
            return None;
        }
        let (receiver, count) = self.measure(ty, expr, value)?;
        let (bindings, calls) = self.targets.resolve(c);
        let mut flow = MeasureFlow {
            projections: self,
            last_uses: last_uses(c, &bindings),
            bindings,
            calls,
            sequences: BTreeMap::from([(
                local_key(binding),
                Sequence {
                    literal: expr,
                    count,
                    shared: false,
                },
            )]),
            ty,
            result: value,
            scalars: Default::default(),
        };
        for (index, stmt) in middle.iter().enumerate() {
            flow.step(stmt, index + 1)?;
        }
        i64::try_from(flow.sequence(receiver)?.count).ok()
    }

    fn measure<'a>(
        &self,
        ty: &Type,
        expr: &HirExpr,
        value: &'a HirExpr,
    ) -> Option<(&'a HirExpr, usize)> {
        if let (Type::Applied(base, params), E::List(elements)) = (ty, &expr.kind) {
            let E::MethodCall {
                receiver,
                name,
                args,
                ..
            } = &value.kind
            else {
                return None;
            };
            if expr.ty.as_ref().is_some_and(|t| t != ty)
                || !self.collections.contains(base.as_str())
                || params.len() != 1
                || name != "Count#"
                || !args.is_empty()
            {
                return None;
            }
            return elements
                .iter()
                .all(inert_literal)
                .then_some((receiver, elements.len()));
        }
        self.string_measure(ty, expr, value)
    }

    fn string_measure<'a>(
        &self,
        ty: &Type,
        expr: &HirExpr,
        value: &'a HirExpr,
    ) -> Option<(&'a HirExpr, usize)> {
        let E::Literal(HirLiteral::Bytes(bytes)) = &expr.kind else {
            return None;
        };
        if expr.ty.as_ref() != Some(ty)
            || !matches!(self.model.resolve(ty), ScalarModel::OpaqueHandle)
            || crate::type_universe::operators::protocol_category(self.model.universe, ty)
                .as_deref()
                != Some("String")
        {
            return None;
        }
        let text = std::str::from_utf8(bytes).ok()?;
        match &value.kind {
            E::Reflect { receiver, name, .. } if name == "Length" => Some((receiver, text.len())),
            E::Call { callee, args, .. } if callee == "CharCount#" && args.len() == 1 => {
                Some((&args[0], text.chars().count()))
            }
            _ => None,
        }
    }

    // Follow only closed, acyclic, unconstrained forwarding chains. A
    // summary alone does not establish termination or discharge a precondition.
    // The returned value is never substituted for a call or used as a fact.
    fn preserves(&self, mut target: DefId, ty: &Type, sequence: Sequence<'_>) -> bool {
        let mut seen = HashSet::new();
        while seen.insert(target) {
            let Some(c) = self.helpers.get(&target) else {
                return false;
            };
            if !simple_helper(c, ty) {
                return false;
            }
            let Some(value) = returned(c) else {
                return self.store_helper(c, ty, sequence);
            };
            // The general effects pass treats method dispatch as opaque.
            // Admit only the same checked terminal read as the caller,
            // on its sole forwarded parameter, with no other operations.
            if let Some((receiver, _)) = self.measure(ty, sequence.literal, value) {
                return forwarded(c, &body_bindings(c), std::slice::from_ref(receiver));
            }
            if !self
                .targets
                .local_effects_allow_read(c, self.model.universe)
            {
                return false;
            }
            if inert_literal(value) {
                return true;
            }
            let E::Call { args, .. } = &value.kind else {
                return false;
            };
            let (bindings, calls) = self.targets.resolve(c);
            if !forwarded(c, &bindings, args) {
                return false;
            }
            let Some(CallTarget::Callable(next)) = calls.get(&value.id) else {
                return false;
            };
            target = *next;
        }
        false
    }
    // Only the checked growable scaffold writes one existing slot.
    // No contents, address, capacity or allocation fact survives.
    fn checked_store<'b>(
        &self,
        bindings: &'b BodyBindings,
        ty: &Type,
        lhs: &HirExpr,
        rhs: &HirExpr,
    ) -> Option<(&'b HirValueKey, usize)> {
        let E::Index(base, index) = &lhs.kind else {
            return None;
        };
        let Type::Applied(coll, args) = ty else {
            return None;
        };
        let [element] = args.as_slice() else {
            return None;
        };
        let E::Literal(HirLiteral::Int(i)) = index.kind else {
            return None;
        };
        if base.ty.as_ref() != Some(ty)
            || !matches!(base.kind, E::Identifier(_))
            || !self.collections.contains(coll.as_str())
        {
            return None;
        }
        let key = bindings.uses.get(&base.id)?;
        let slot = usize::try_from(i).ok()?;
        (bindings.write_targets.contains(&lhs.id)
            && self.scalar(index.ty.as_ref()?, index)
            && lhs.ty.as_ref() == Some(element)
            && self.scalar(element, rhs))
        .then_some((key, slot))
    }

    fn scalar(&self, ty: &Type, value: &HirExpr) -> bool {
        value.ty.as_ref() == Some(ty)
            && matches!(
                (self.model.resolve(ty), &value.kind),
                (
                    ScalarModel::SignedWord { bits: 64 },
                    E::Literal(HirLiteral::Int(_))
                ) | (ScalarModel::Bool, E::Literal(HirLiteral::Bool(_)))
            )
    }

    // 2027-01-01 #351: prove only measure preservation. Each preceding
    // statement must be a checked store on this exact formal. No calls
    // in the prefix and no inference about the returned element value.
    fn store_helper(&self, c: &HirCallable, ty: &Type, sequence: Sequence<'_>) -> bool {
        let Some((last, writes)) = c.body.statements.split_last() else {
            return false;
        };
        let (S::Term(Some(value)) | S::Tail(value)) = &last.kind else {
            return false;
        };
        let bindings = body_bindings(c);
        let formal = body_parameter(c, 0);
        let valid = writes.iter().all(|stmt| {
            let S::Assign(lhs, rhs) = &stmt.kind else {
                return false;
            };
            self.checked_store(&bindings, ty, lhs, rhs)
                .is_some_and(|(key, index)| key == &formal && index < sequence.count)
        });
        valid
            && (inert_literal(value)
                || self
                    .measure(ty, sequence.literal, value)
                    .is_some_and(|(receiver, _)| {
                        forwarded(c, &bindings, std::slice::from_ref(receiver))
                    }))
    }
}

fn forwarded(c: &HirCallable, bindings: &BodyBindings, args: &[HirExpr]) -> bool {
    args.len() == c.params.len()
        && args.iter().enumerate().all(|(i, arg)| {
            bindings.uses.get(&arg.id) == Some(&body_parameter(c, i))
                && arg.ty.as_ref() == Some(&c.params[i].ty)
        })
}

fn inert_literal(expr: &HirExpr) -> bool {
    matches!(
        expr.kind,
        E::Literal(
            HirLiteral::Int(_) | HirLiteral::Bool(_) | HirLiteral::Char(_) | HirLiteral::Bytes(_)
        )
    )
}

fn simple_helper(c: &HirCallable, ty: &Type) -> bool {
    let Some(contract) = &c.contract else {
        return false;
    };
    c.modifiers.is_empty()
        && c.type_params.is_empty()
        && !c.variadic
        && c.params.len() == 1
        && c.params.iter().all(|p| &p.ty == ty)
        && contract.watchdog.is_none()
        && [&contract.pre, &contract.post]
            .iter()
            .all(|e| matches!(e.kind, E::Literal(HirLiteral::Bool(true))))
}

// 2027-01-01 #351. Copies share a measure witness until a possible
// rebind. This tracks logical values, never physical storage. Retire
// when the general loop analysis supplies checked sequence versions.
#[derive(Clone, Copy)]
struct Sequence<'a> {
    literal: &'a HirExpr,
    count: usize,
    shared: bool,
}

struct MeasureFlow<'a, 'p> {
    projections: &'a Projections<'p>,
    last_uses: BTreeMap<HirValueKey, usize>,
    bindings: BodyBindings,
    calls: BTreeMap<crate::hir::ids::NodeId, CallTarget>,
    ty: &'a Type,
    result: &'a HirExpr,
    sequences: BTreeMap<HirValueKey, Sequence<'a>>,
    scalars: BTreeMap<HirValueKey, &'a Type>,
}

// 2027-01-01: use outer statement order, never numeric expression IDs.
// Loops count as one whole use. No replacement is admitted inside them.
// Include assignment targets conservatively until HIR distinguishes kills.
fn last_uses(c: &HirCallable, bindings: &BodyBindings) -> BTreeMap<HirValueKey, usize> {
    let mut last = BTreeMap::new();
    for (i, stmt) in c.body.statements.iter().enumerate() {
        crate::hir::walk::walk_stmt(stmt, &mut |e| {
            if let Some(key) = bindings.uses.get(&e.id) {
                last.insert(key.clone(), i);
            }
        });
    }
    last
}

fn local_key(stmt: &HirStmt) -> HirValueKey {
    HirValueKey::Let {
        statement: stmt.id,
        binding: 0,
    }
}

impl<'a> MeasureFlow<'a, '_> {
    fn key(&self, v: &HirExpr) -> Option<&HirValueKey> {
        if !matches!(v.kind, E::Identifier(_)) || v.ty.as_ref() != Some(self.ty) {
            return None;
        }
        self.bindings.uses.get(&v.id)
    }

    fn sequence(&self, v: &HirExpr) -> Option<Sequence<'a>> {
        self.sequences.get(self.key(v)?).copied()
    }

    fn fresh(&self, expr: &'a HirExpr) -> Option<Sequence<'a>> {
        let (_, count) = self.projections.measure(self.ty, expr, self.result)?;
        Some(Sequence {
            literal: expr,
            count,
            shared: false,
        })
    }

    fn declare(&mut self, stmt: &'a HirStmt) -> Option<()> {
        let S::Let {
            names,
            ty: Some(ty),
            expr: Some(expr),
            modifiers,
            ..
        } = &stmt.kind
        else {
            return None;
        };
        if names.len() != 1 || !modifiers.is_empty() || expr.ty.as_ref() != Some(ty) {
            return None;
        }
        if self.projections.scalar(ty, expr) {
            self.scalars.insert(local_key(stmt), ty);
            return Some(());
        }
        if ty != self.ty {
            return None;
        }
        let sequence = if let Some(source) = self.key(expr).cloned() {
            let prior = self.sequences.get_mut(&source)?;
            prior.shared = true;
            *prior
        } else {
            self.fresh(expr)?
        };
        self.sequences.insert(local_key(stmt), sequence);
        Some(())
    }

    fn live_copy(&self, key: &HirValueKey, index: usize) -> Option<bool> {
        let old = self.sequences.get(key)?;
        Some(
            old.shared
                && self.sequences.iter().any(|(other, seq)| {
                    other != key
                        && seq.literal.id == old.literal.id
                        && self.last_uses.get(other).is_some_and(|last| *last > index)
                }),
        )
    }

    fn step(&mut self, stmt: &'a HirStmt, index: usize) -> Option<()> {
        match &stmt.kind {
            S::Let { .. } => self.declare(stmt),
            S::Assign(target, rhs) if self.sequence(target).is_some() => {
                let key = self.key(target)?.clone();
                if self.live_copy(&key, index)? {
                    return None;
                }
                let next = self.fresh(rhs)?;
                self.sequences.insert(key, next);
                Some(())
            }
            _ => self.preserving(stmt).then_some(()),
        }
    }

    fn preserving(&self, stmt: &HirStmt) -> bool {
        match &stmt.kind {
            S::Expression(call) => self.discarded(call),
            S::Assign(lhs, rhs) if matches!(lhs.kind, E::Identifier(_)) => self
                .bindings
                .uses
                .get(&lhs.id)
                .and_then(|key| self.scalars.get(key))
                .is_some_and(|ty| lhs.ty.as_ref() == Some(*ty) && self.projections.scalar(ty, rhs)),
            S::Assign(lhs, rhs) => self
                .projections
                .checked_store(&self.bindings, self.ty, lhs, rhs)
                .is_some_and(|(key, index)| {
                    self.sequences.get(key).is_some_and(|seq| index < seq.count)
                }),
            S::Foreach {
                list,
                body,
                modifiers,
                ..
            } => {
                modifiers.is_empty() && self.finite(list) && body.iter().all(|s| self.preserving(s))
            }
            _ => false,
        }
    }

    fn discarded(&self, call: &HirExpr) -> bool {
        let E::Call { args, .. } = &call.kind else {
            return false;
        };
        let Some(CallTarget::Callable(id)) = self.calls.get(&call.id) else {
            return false;
        };
        let [arg] = args.as_slice() else {
            return false;
        };
        self.sequence(arg)
            .is_some_and(|seq| self.projections.preserves(*id, self.ty, seq))
    }

    fn finite(&self, list: &HirExpr) -> bool {
        // Only half-open nonnegative ranges. No inclusive successor
        // overflow, custom iterator dispatch or re-evaluation of a call.
        let E::Range {
            start,
            end,
            inclusive: false,
        } = &list.kind
        else {
            return false;
        };
        let bound = |e: &HirExpr| matches!(e.kind,E::Literal(HirLiteral::Int(n)) if n>=0);
        if !bound(start) {
            return false;
        }
        if bound(end) {
            return true;
        }
        let receiver = match &end.kind {
            E::MethodCall { receiver, .. } | E::Reflect { receiver, .. } => receiver.as_ref(),
            E::Call { args, .. } if args.len() == 1 => &args[0],
            _ => return false,
        };
        self.sequence(receiver).is_some_and(|seq| {
            self.projections
                .measure(self.ty, seq.literal, end)
                .is_some()
        })
    }
}

fn discarded_input(stmt: &HirStmt) -> bool {
    use crate::intrinsic_signatures::{ReturnKind, get_intrinsic_signature};
    let S::Expression(call) = &stmt.kind else {
        return false;
    };
    let E::Call { callee, args, .. } = &call.kind else {
        return false;
    };
    args.is_empty()
        && get_intrinsic_signature(callee).is_some_and(|sig| {
            sig.parameters.is_empty()
                && !sig.variadic
                && !sig.observable
                && matches!(sig.return_kind, ReturnKind::Native(_))
        })
}
