//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//
//! 2027-01-01 #347/#348/#351. Project a literal's measure on successful
//! construction. No fact about allocation success or contents follows.
//! Replace this bridge when the verifier models checked sequence versions.
use super::*;

impl Projections<'_> {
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
        let (receiver, n) = self.measure(ty, expr, value)?;
        let (bindings, calls) = self.targets.resolve(c);
        let key = HirValueKey::Let {
            statement: binding.id,
            binding: 0,
        };
        let local =
            |v: &HirExpr| v.ty.as_ref() == Some(ty) && bindings.uses.get(&v.id) == Some(&key);
        if !local(receiver) {
            return None;
        }
        for stmt in middle {
            let S::Expression(call) = &stmt.kind else {
                return None;
            };
            let E::Call { args, .. } = &call.kind else {
                return None;
            };
            let CallTarget::Callable(id) = calls.get(&call.id)? else {
                return None;
            };
            if !matches!(args.as_slice(), [arg] if local(arg)) || !self.preserves(*id, ty, expr) {
                return None;
            }
        }
        i64::try_from(n).ok()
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
            if !self.collections.contains(base.as_str())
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
