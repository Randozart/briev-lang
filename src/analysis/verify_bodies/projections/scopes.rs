//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//
//! 2027-01-01: erase lexical wrappers only when all discarded evaluations
//! read the same immutable field. Keep writes, conversions and refutable
//! patterns out until the prover models their effects and control flow.
use super::{ContractRead, E, Expr, HirExpr, HirStmt, HirValueKey, S, Statement, ident};
use crate::ast::Pattern;
use crate::hir::pattern::HirPatternKind;

impl ContractRead<'_, '_> {
    pub(super) fn block(&mut self, source: &mut Expr, stmts: &[HirStmt]) -> Option<()> {
        let Expr::Block(body) = source else {
            return None;
        };
        let Statement::Expression(mut value) = body.pop()? else {
            return None;
        };
        let (tail, bindings) = stmts.split_last()?;
        (body.len() == bindings.len()).then_some(())?;
        let depth = self.aliases.len();
        for (binding, hir) in body.iter_mut().zip(bindings) {
            self.bind_let(binding, hir)?;
        }
        let S::Expression(h) = &tail.kind else {
            return None;
        };
        self.rewrite(&mut value, h)?;
        self.aliases.truncate(depth);
        *source = value;
        Some(())
    }

    fn bind_let(&mut self, stmt: &mut Statement, checked: &HirStmt) -> Option<()> {
        let Statement::Let {
            name,
            names,
            ty,
            expr: Some(expr),
            modifiers,
        } = stmt
        else {
            return None;
        };
        let S::Let {
            name: n,
            names: ns,
            ty: t,
            expr: Some(h),
            modifiers: m,
        } = &checked.kind
        else {
            return None;
        };
        if name != n || names != ns || ty != t || !modifiers.is_empty() || !m.is_empty() {
            return None;
        }
        if !names.is_empty() && !matches!(names.as_slice(),[only] if only==n) {
            return None;
        }
        let (_, _, scalar) = self.projections.field(self.callable)?;
        if ty.as_ref().is_some_and(|ty| ty != scalar) {
            return None;
        }
        self.field_alias(expr, h)?;
        self.bind(
            n,
            HirValueKey::Let {
                statement: checked.id,
                binding: 0,
            },
        )
    }

    fn field_alias(&mut self, expr: &mut Expr, hir: &HirExpr) -> Option<()> {
        self.rewrite(expr, hir)?;
        ident(expr, self.atom).then_some(())
    }

    pub(super) fn resolve_alias(&self, name: &mut String, checked: &HirExpr) -> Option<()> {
        if let Some((_, key)) = self.aliases.iter().find(|(n, _)| n == name) {
            (self.bindings.uses.get(&checked.id) == Some(key)).then_some(())?;
            *name = self.atom.into();
        }
        Some(())
    }

    fn bind(&mut self, name: &str, key: HirValueKey) -> Option<()> {
        if name == self.atom
            || name == self.callable.params[0].name
            || name == "term"
            || self.aliases.iter().any(|(n, _)| n == name)
        {
            return None;
        }
        self.aliases.push((name.to_owned(), key));
        Some(())
    }

    pub(super) fn single_match(&mut self, source: &mut Expr, checked: &HirExpr) -> Option<()> {
        let Expr::Match(subject, arms) = source else {
            return None;
        };
        let E::Match {
            scrutinee,
            arms: branches,
        } = &checked.kind
        else {
            return None;
        };
        let ([branch], 1) = (branches.as_slice(), arms.len()) else {
            return None;
        };
        let mut arm = arms.pop()?;
        if arm.guard.is_some() || branch.guard.is_some() {
            return None;
        }
        self.field_alias(subject, scrutinee)?;
        let depth = self.aliases.len();
        match (&arm.pattern, &branch.pattern.kind) {
            (Pattern::Wildcard, HirPatternKind::Wildcard) => {}
            (Pattern::Binding(a), HirPatternKind::Binding(b)) if a == b => {
                self.bind(
                    a,
                    HirValueKey::PatternBinding {
                        pattern: branch.pattern.id,
                        binding: 0,
                    },
                )?;
            }
            _ => return None,
        }
        self.rewrite(&mut arm.body, &branch.body)?;
        self.aliases.truncate(depth);
        *source = *arm.body;
        Some(())
    }
}
