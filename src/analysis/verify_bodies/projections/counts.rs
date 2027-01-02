// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//! #347: expose the measure, never the handle, to scalar and loop proofs.
//! Keep this projection private until the prover consumes typed HIR directly.
use super::*;
use crate::ast::Definition;

impl Projections<'_> {
    pub(super) fn count_element<'a>(&self, ty: &'a Type) -> Option<&'a Type> {
        let Type::Applied(base, args) = ty else {
            return None;
        };
        let [element] = args.as_slice() else {
            return None;
        };
        (self.collections.contains(base.as_str())
            && self.model.resolve(&Type::int()) == (ScalarModel::SignedWord { bits: 64 }))
        .then_some(element)
    }

    pub(super) fn parameter_count(&self, c: &HirCallable, d: &Definition) -> Option<Definition> {
        let param = c.params.first()?;
        self.count_element(&param.ty)?;
        let contract = c.contract.as_ref()?;
        if contract.watchdog.is_some()
            || !c.modifiers.is_empty()
            || c.params[1..].iter().any(|p| p.ty != Type::int())
            || !matches!(&c.outputs, Some(HirOutput::Single(ty)) if ty == &Type::int())
        {
            return None;
        }
        let mut result = d.clone();
        let mut context = CountRead {
            callable: c,
            atom: format!("count#{}", param.name),
            bindings: body_bindings(c),
        };
        context.statements(&mut result.body, &c.body.statements)?;
        for (expr, hir) in [
            (&mut result.contract.pre_condition, &contract.pre),
            (&mut result.contract.post_condition, &contract.post),
        ] {
            context.bindings = self.targets.entry_bindings(c, hir);
            context.read(expr, hir)?;
        }
        // Every possible count, including zero and the signed maximum.
        let bound = Expr::BinaryOp(
            BinaryOpKind::Ge,
            Box::new(Expr::Identifier(context.atom.clone())),
            Box::new(Expr::Decimal(0)),
        );
        result.contract.pre_condition = Expr::BinaryOp(
            BinaryOpKind::And,
            Box::new(bound),
            Box::new(result.contract.pre_condition),
        );
        result.parameters[0] = (context.atom, Type::int());
        Some(result)
    }
}

struct CountRead<'a> {
    callable: &'a HirCallable,
    atom: String,
    bindings: BodyBindings,
}

impl CountRead<'_> {
    fn scalar(&self, name: &str) -> bool {
        name != self.callable.params[0].name && name != self.atom
    }

    // Walk corresponding source and checked edges. Do not descend through an
    // arbitrary call, a capture or a write, even if its result is discarded.
    fn read(&self, source: &mut Expr, hir: &HirExpr) -> Option<()> {
        match (&mut *source, &hir.kind) {
            (
                Expr::MethodCall(base, op, args, _),
                E::MethodCall {
                    receiver,
                    name,
                    args: actual,
                    ..
                },
            ) => {
                let param = &self.callable.params[0];
                (name == "Count#"
                    && op == name
                    && args.is_empty()
                    && actual.is_empty()
                    && ident(base, &param.name)
                    && matches!(&receiver.kind,E::Identifier(n) if n==&param.name)
                    && receiver.ty.as_ref() == Some(&param.ty)
                    && self.bindings.uses.get(&receiver.id)
                        == Some(&body_parameter(self.callable, 0)))
                .then_some(())?;
                *source = Expr::Identifier(self.atom.clone());
                Some(())
            }
            (
                Expr::BinaryOp(op, a, b),
                E::Binary {
                    op: checked,
                    left,
                    right,
                },
            ) if op == checked => {
                self.read(a, left)?;
                self.read(b, right)
            }
            (Expr::Decimal(a), E::Literal(HirLiteral::Int(b))) if a == b => Some(()),
            (Expr::Bool(a), E::Literal(HirLiteral::Bool(b))) if a == b => Some(()),
            (Expr::Identifier(a), E::Identifier(b)) if a == b && self.scalar(a) => Some(()),
            _ => None,
        }
    }

    fn statements(&self, body: &mut [Statement], checked: &[HirStmt]) -> Option<()> {
        (body.len() == checked.len() && self.bindings.shadowed.is_empty()).then_some(())?;
        for (stmt, hir) in body.iter_mut().zip(checked) {
            self.statement(stmt, &hir.kind)?;
        }
        Some(())
    }

    fn statement(&self, stmt: &mut Statement, checked: &S) -> Option<()> {
        match (stmt, checked) {
            (Statement::Term(Some(e)), S::Term(Some(h))) | (Statement::Tail(e), S::Tail(h)) => {
                self.read(e, h)
            }
            (
                Statement::Let { expr: Some(e), .. },
                S::Let {
                    name,
                    names,
                    ty: Some(ty),
                    expr: Some(h),
                    modifiers,
                },
            ) if names.len() == 1
                && self.scalar(name)
                && modifiers.is_empty()
                && ty == &Type::int() =>
            {
                self.read(e, h)
            }
            (Statement::Assign(Expr::Identifier(n), e), S::Assign(target, value))
                if self.scalar(n)
                    && matches!(&target.kind, E::Identifier(t) if n == t)
                    && matches!(
                        self.bindings.uses.get(&target.id),
                        Some(HirValueKey::Let { .. })
                    ) =>
            {
                self.read(e, value)
            }
            (Statement::Guarded(e, body), S::Guarded(h, stmts)) => {
                self.read(e, h)?;
                self.statements(body, stmts)
            }
            (
                Statement::Foreach { list, body, .. },
                S::Foreach {
                    item,
                    list: range,
                    body: stmts,
                    modifiers,
                },
            ) if self.scalar(item) && modifiers.is_empty() => {
                let Expr::Range {
                    start,
                    end,
                    inclusive: false,
                } = list.as_mut()
                else {
                    return None;
                };
                let E::Range {
                    start: lo,
                    end: hi,
                    inclusive: false,
                } = &range.kind
                else {
                    return None;
                };
                self.read(start, lo)?;
                self.read(end, hi)?;
                self.statements(body, stmts)
            }
            _ => None,
        }
    }
}
