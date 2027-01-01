//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//
//! 2027-01-01 #347/#348/#351. Project a literal's measure on successful
//! construction. No fact about allocation success or contents follows.
//! Replace this bridge when the verifier models checked sequence versions.
use super::*;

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
            bindings,
            calls,
            key: local_key(binding),
            ty,
            literal: expr,
            result: value,
            count,
            scalars: Default::default(),
        };
        if !flow.observed(receiver) {
            return None;
        }
        for stmt in middle {
            flow.step(stmt)?;
        }
        i64::try_from(flow.count).ok()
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
    fn preserves(&self, mut target: DefId, ty: &Type, literal: &HirExpr) -> bool {
        let mut seen = HashSet::new();
        while seen.insert(target) {
            let Some(c) = self.helpers.get(&target) else {
                return false;
            };
            if !simple_helper(c, ty) {
                return false;
            }
            let Some(value) = returned(c) else {
                return false;
            };
            // The general effects pass treats method dispatch as opaque.
            // Admit only the same checked terminal read as the caller,
            // on its sole forwarded parameter, with no other operations.
            if let Some((receiver, _)) = self.measure(ty, literal, value) {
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

// 2027-01-01 #351. A straight-line replacement starts a new literal
// version. A loop must preserve the observed version on every back edge,
// including the first trip. Retire this bridge with general loop effects.
struct MeasureFlow<'a, 'p> {
    projections: &'a Projections<'p>,
    bindings: BodyBindings,
    calls: std::collections::BTreeMap<crate::hir::ids::NodeId, CallTarget>,
    key: HirValueKey,
    ty: &'a Type,
    literal: &'a HirExpr,
    result: &'a HirExpr,
    count: usize,
    scalars: std::collections::BTreeMap<HirValueKey, &'a Type>,
}

fn local_key(stmt: &HirStmt) -> HirValueKey {
    HirValueKey::Let {
        statement: stmt.id,
        binding: 0,
    }
}

impl<'a> MeasureFlow<'a, '_> {
    fn observed(&self, v: &HirExpr) -> bool {
        matches!(v.kind, E::Identifier(_))
            && v.ty.as_ref() == Some(self.ty)
            && self.bindings.uses.get(&v.id) == Some(&self.key)
    }

    fn step(&mut self, stmt: &'a HirStmt) -> Option<()> {
        match &stmt.kind {
            S::Let {
                names,
                ty: Some(ty),
                expr: Some(expr),
                modifiers,
                ..
            } if names.len() == 1 && modifiers.is_empty() && self.scalar(ty, expr) => {
                self.scalars.insert(local_key(stmt), ty);
                Some(())
            }
            S::Assign(target, rhs) if self.observed(target) => {
                self.count = self.projections.measure(self.ty, rhs, self.result)?.1;
                self.literal = rhs;
                Some(())
            }
            _ => self.preserving(stmt).then_some(()),
        }
    }

    fn scalar(&self, ty: &Type, value: &HirExpr) -> bool {
        value.ty.as_ref() == Some(ty)
            && matches!(
                (self.projections.model.resolve(ty), &value.kind),
                (
                    ScalarModel::SignedWord { bits: 64 },
                    E::Literal(HirLiteral::Int(_))
                ) | (ScalarModel::Bool, E::Literal(HirLiteral::Bool(_)))
            )
    }

    fn preserving(&self, stmt: &HirStmt) -> bool {
        match &stmt.kind {
            S::Expression(call) => self.discarded(call),
            S::Assign(lhs, rhs) if matches!(lhs.kind, E::Identifier(_)) => self
                .bindings
                .uses
                .get(&lhs.id)
                .and_then(|key| self.scalars.get(key))
                .is_some_and(|ty| lhs.ty.as_ref() == Some(*ty) && self.scalar(ty, rhs)),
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
        matches!(args.as_slice(),[arg] if self.observed(arg))
            && self.projections.preserves(*id, self.ty, self.literal)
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
        bound(start)
            && (bound(end)
                || self
                    .projections
                    .measure(self.ty, self.literal, end)
                    .is_some_and(|(receiver, _)| self.observed(receiver)))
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
