//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//
//! 2027-01-01: erase lexical wrappers only when all discarded evaluations
//! read the same immutable field. Model integer patterns by comparison.
//! Keep writes, conversions and other refutable patterns out until the
//! prover models their effects and control flow.
use super::{ContractRead, E, Expr, HirExpr, HirStmt, HirValueKey, S, Statement, ident};
use crate::ast::{BinaryOpKind as Op, MatchArm, Pattern, UnaryOpKind};
use crate::hir::expr::HirMatchArm;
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
        if self.callable.params.iter().skip(1).any(|p| p.name == *name) {
            return self.parameter(name, checked).then_some(());
        }
        if let Some((_, key)) = self.aliases.iter().find(|(n, _)| n == name) {
            (self.bindings.uses.get(&checked.id) == Some(key)).then_some(())?;
            *name = self.atom.into();
        }
        Some(())
    }

    fn bind(&mut self, name: &str, key: HirValueKey) -> Option<()> {
        if name == self.atom
            || self.callable.params.iter().any(|p| p.name == name)
            || name == "term"
            || self.aliases.iter().any(|(n, _)| n == name)
        {
            return None;
        }
        self.aliases.push((name.to_owned(), key));
        Some(())
    }

    pub(super) fn match_read(&mut self, source: &mut Expr, checked: &HirExpr) -> Option<()> {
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
        // 2027-01-01: a flat arm list becomes a nested verifier term.
        // Bound its depth until the verifier can consume HIR branches directly.
        if arms.len() != branches.len() || arms.len() > 64 {
            return None;
        }
        self.field_alias(subject, scrutinee)?;
        let (last, guarded) = branches.split_last()?;
        let mut fallback = arms.pop()?;
        if fallback.guard.is_some()
            || (!guarded.is_empty() && !matches!(fallback.pattern, Pattern::Wildcard))
        {
            return None;
        }
        self.arm(&mut fallback, last)?;
        *source = *self.ordered(arms, guarded, fallback.body)?;
        Some(())
    }

    fn ordered(
        &mut self,
        arms: &mut Vec<MatchArm>,
        guarded: &[HirMatchArm],
        mut result: Box<Expr>,
    ) -> Option<Box<Expr>> {
        if !guarded.is_empty() && !self.predicate(&result) {
            return None;
        }
        for (mut arm, branch) in arms.drain(..).zip(guarded).rev() {
            let guard = self.condition(&mut arm, branch)?;
            if !self.predicate(&guard) || !self.predicate(&arm.body) {
                return None;
            }
            result = select(guard, arm.body, result);
        }
        Some(result)
    }

    // 2027-01-01: an optional guard narrows an integer pattern. Only
    // ordered arms can introduce comparisons, never the total fallback.
    // Retire this translation when the verifier consumes HIR matches.
    fn condition(&mut self, arm: &mut MatchArm, branch: &HirMatchArm) -> Option<Expr> {
        use HirPatternKind as H;
        let test = match (&arm.pattern, &branch.pattern.kind) {
            (Pattern::Literal(v), H::Literal(h)) => self.comparison(Op::Eq, v, h)?,
            (Pattern::Range(a, b), H::Range(lo, hi)) => self.interval((a, lo), (b, hi), Op::Lt)?,
            (Pattern::RangeInclusive(a, b), H::RangeInclusive(lo, hi)) => {
                self.interval((a, lo), (b, hi), Op::Le)?
            }
            _ => {
                self.arm(arm, branch)?;
                return arm.guard.take();
            }
        };
        self.rewrite_arm(arm, branch)?;
        Some(match arm.guard.take() {
            Some(guard) => Expr::BinaryOp(Op::And, Box::new(test), Box::new(guard)),
            None => test,
        })
    }

    // 2027-01-01: keep the original upper relation. Adding one to an
    // inclusive bound would overflow at the signed word maximum.
    fn interval(
        &self,
        lower: (&Expr, &HirExpr),
        upper: (&Expr, &HirExpr),
        end: Op,
    ) -> Option<Expr> {
        let start = self.comparison(Op::Ge, lower.0, lower.1)?;
        let stop = self.comparison(end, upper.0, upper.1)?;
        Some(Expr::BinaryOp(Op::And, Box::new(start), Box::new(stop)))
    }

    fn comparison(&self, op: Op, source: &Expr, literal: &HirExpr) -> Option<Expr> {
        let (_, _, scalar) = self.projections.field(self.callable)?;
        (literal.ty.as_ref() == Some(scalar)).then_some(())?;
        match (source, &literal.kind) {
            (Expr::Decimal(v), E::Literal(super::HirLiteral::Int(n))) if n == v => {}
            (Expr::Identifier(n), E::Identifier(m)) if n == m && self.parameter(n, literal) => {}
            _ => return None,
        }
        Some(Expr::BinaryOp(
            op,
            Box::new(Expr::Identifier(self.atom.into())),
            Box::new(source.clone()),
        ))
    }

    // 2027-01-01: an additional scalar argument is immutable throughout
    // this single-return projection. Never substitute by spelling alone.
    fn parameter(&self, name: &str, expr: &HirExpr) -> bool {
        self.callable
            .params
            .iter()
            .enumerate()
            .skip(1)
            .any(|(i, p)| {
                p.name == name
                    && expr.ty.as_ref() == Some(&p.ty)
                    && self.bindings.uses.get(&expr.id)
                        == Some(&super::body_parameter(self.callable, i))
            })
    }

    fn arm(&mut self, arm: &mut MatchArm, branch: &HirMatchArm) -> Option<()> {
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
        let result = self.rewrite_arm(arm, branch);
        self.aliases.truncate(depth);
        result
    }

    fn rewrite_arm(&mut self, arm: &mut MatchArm, branch: &HirMatchArm) -> Option<()> {
        self.optional(arm.guard.as_mut(), branch.guard.as_ref())?;
        self.rewrite(&mut arm.body, &branch.body)
    }

    fn predicate(&self, expr: &Expr) -> bool {
        // 2027-01-01: an inner match may already have expanded into a
        // Boolean tree. Bound each projected predicate before select
        // copies it. Retire these limits with the private AST bridge.
        let mut remaining = 256;
        self.boolean(expr, 64, &mut remaining)
    }

    fn boolean(&self, expr: &Expr, depth: usize, remaining: &mut usize) -> bool {
        if depth == 0 || *remaining == 0 {
            return false;
        }
        *remaining -= 1;
        let scalar = |v: &Expr| {
            matches!(v, Expr::Decimal(_))
                || ident(v, self.atom)
                || ident(v, "term")
                || self
                    .callable
                    .params
                    .iter()
                    .skip(1)
                    .any(|p| ident(v, &p.name))
        };
        match expr {
            Expr::Bool(_) => true,
            Expr::UnaryOp(UnaryOpKind::Not, inner) => self.boolean(inner, depth - 1, remaining),
            Expr::BinaryOp(Op::And | Op::Or, a, b) => {
                self.boolean(a, depth - 1, remaining) && self.boolean(b, depth - 1, remaining)
            }
            Expr::BinaryOp(op, a, b) => op.is_comparison() && scalar(a) && scalar(b),
            _ => false,
        }
    }
}

// 2027-01-01: only pure scalar predicates may be duplicated. A later
// arm contributes exclusively when this guard fails, even on overlap.
fn select(guard: Expr, yes: Box<Expr>, no: Box<Expr>) -> Box<Expr> {
    let hit = Expr::BinaryOp(Op::And, Box::new(guard.clone()), yes);
    let inverse = Expr::UnaryOp(UnaryOpKind::Not, Box::new(guard));
    let miss = Expr::BinaryOp(Op::And, Box::new(inverse), no);
    Box::new(Expr::BinaryOp(Op::Or, Box::new(hit), Box::new(miss)))
}
