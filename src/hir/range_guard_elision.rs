// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//! PE-5 C1: consume HIR range facts to elide proven bounds guards.
//!
//! The source guard stays in HIR (it is the author's intent and the fallback
//! proof obligation). The emitter consults this plan only when the complete
//! guard condition is provably false from the revision-bound range facts, so
//! omitting its branch and trap body cannot change a reachable path.

use super::expr::{HirExpr, HirExprKind, HirLiteral};
use super::fact_layer::{FactStatus, HirFactLayer, ValueVersion};
use super::ids::NodeId;
use super::ownership::HirValueKey;
use super::program::HirProgram;
use super::range::{Interval, RangeFact};
use super::stmt::{HirStmt, HirStmtKind};
use crate::ast::{BinaryOpKind, UnaryOpKind};
use std::collections::{BTreeSet, HashSet};

/// HIR statement IDs whose complete guard condition is proven false.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RangeGuardElisionPlan {
    elided: BTreeSet<NodeId>,
    inspected_guards: usize,
}

impl RangeGuardElisionPlan {
    /// True when the guard branch for `statement` is proven unreachable.
    pub fn is_elided(&self, statement: NodeId) -> bool {
        self.elided.contains(&statement)
    }

    /// Number of guard statements proven unreachable (positive-floor evidence).
    pub fn elided_count(&self) -> usize {
        self.elided.len()
    }

    /// Number of guard statements examined (guards may be archived or absent).
    pub fn inspected_guards(&self) -> usize {
        self.inspected_guards
    }

    /// Statement identities, for deterministic diagnostics and tests.
    pub fn elided(&self) -> &BTreeSet<NodeId> {
        &self.elided
    }
}

/// Build the guard-elision plan once from the final HIR and its fact layer.
pub fn build_range_guard_elision_plan(
    program: &HirProgram,
    layer: &HirFactLayer,
) -> RangeGuardElisionPlan {
    let observable = volatile_let_statements(program);
    let mut builder = PlanBuilder {
        layer,
        observable_lets: observable,
        plan: RangeGuardElisionPlan::default(),
    };
    for callable in &program.callables {
        builder.visit_statements(&callable.body.statements);
    }
    builder.plan
}

struct PlanBuilder<'a> {
    layer: &'a HirFactLayer,
    observable_lets: HashSet<NodeId>,
    plan: RangeGuardElisionPlan,
}

impl PlanBuilder<'_> {
    fn visit_statements(&mut self, statements: &[HirStmt]) {
        for statement in statements {
            self.visit_statement(statement);
        }
    }

    fn visit_statement(&mut self, statement: &HirStmt) {
        match &statement.kind {
            HirStmtKind::Guarded(condition, body) => {
                self.plan.inspected_guards += 1;
                if self.truth(condition) == Truth::False {
                    self.plan.elided.insert(statement.id);
                }
                self.visit_statements(body);
            }
            HirStmtKind::Block(body)
            | HirStmtKind::Foreach { body, .. }
            | HirStmtKind::SyncBlock(body)
            | HirStmtKind::Defer(body)
            | HirStmtKind::Mutex(body) => self.visit_statements(body),
            HirStmtKind::Match { arms, .. } => {
                for arm in arms {
                    self.visit_statements(&arm.body);
                }
            }
            _ => {}
        }
    }

    fn truth(&self, expr: &HirExpr) -> Truth {
        match &expr.kind {
            HirExprKind::Literal(HirLiteral::Bool(value)) => Truth::from_bool(*value),
            HirExprKind::Unary {
                op: UnaryOpKind::Not,
                inner,
            } => self.truth(inner).not(),
            HirExprKind::Binary {
                op: BinaryOpKind::And,
                left,
                right,
            } => self.truth(left).and(self.truth(right)),
            HirExprKind::Binary {
                op: BinaryOpKind::Or,
                left,
                right,
            } => self.truth(left).or(self.truth(right)),
            HirExprKind::Binary { op, left, right } => {
                let Some(left) = self.range_of_expr(left) else {
                    return Truth::Unknown;
                };
                let Some(right) = self.range_of_expr(right) else {
                    return Truth::Unknown;
                };
                compare_intervals(*op, &left.interval, &right.interval)
            }
            _ => Truth::Unknown,
        }
    }

    fn range_of_expr(&self, expr: &HirExpr) -> Option<RangeFact> {
        let fact = match &expr.kind {
            HirExprKind::Literal(HirLiteral::Int(value)) => RangeFact::point(*value),
            HirExprKind::Identifier(_) => self.identifier_range(expr.id)?,
            HirExprKind::Unary {
                op: UnaryOpKind::Neg,
                inner,
            } => self.range_of_expr(inner)?.neg(),
            HirExprKind::Binary { op, left, right } => self.arithmetic_range(*op, left, right)?,
            _ => return None,
        };
        (!fact.is_unknown()).then_some(fact)
    }

    fn identifier_range(&self, node: NodeId) -> Option<RangeFact> {
        let version = self.layer.value_versions.expression_uses.get(&node)?;
        if !self.is_pure_scalar_version(version) {
            return None;
        }
        match self.layer.range(version) {
            FactStatus::Proven(record) => record.value().cloned(),
            _ => None,
        }
    }

    fn is_pure_scalar_version(&self, version: &ValueVersion) -> bool {
        match &version.value {
            HirValueKey::Global { .. } => false,
            HirValueKey::Let { statement, .. } => !self.observable_lets.contains(statement),
            HirValueKey::Param { .. }
            | HirValueKey::ForeachItem { .. }
            | HirValueKey::PatternBinding { .. } => true,
        }
    }

    fn arithmetic_range(
        &self,
        op: BinaryOpKind,
        left: &HirExpr,
        right: &HirExpr,
    ) -> Option<RangeFact> {
        let left = self.range_of_expr(left)?;
        let right = self.range_of_expr(right)?;
        let fact = match op {
            BinaryOpKind::Add => left.add(&right),
            BinaryOpKind::Sub => left.sub(&right),
            BinaryOpKind::Mul => left.mul(&right),
            BinaryOpKind::Div => left.div_const(right.point_value()?),
            BinaryOpKind::Mod => left.rem_const(right.point_value()?),
            BinaryOpKind::BitAnd => left.bitand_const(right.point_value()?),
            BinaryOpKind::Shl => u32::try_from(right.point_value()?)
                .ok()
                .map(|shift| left.shl_const(shift))?,
            BinaryOpKind::Eq
            | BinaryOpKind::Neq
            | BinaryOpKind::Lt
            | BinaryOpKind::Gt
            | BinaryOpKind::Le
            | BinaryOpKind::Ge
            | BinaryOpKind::And
            | BinaryOpKind::Or
            | BinaryOpKind::BitOr
            | BinaryOpKind::BitXor
            | BinaryOpKind::Shr
            | BinaryOpKind::Concat => return None,
        };
        (!fact.is_unknown()).then_some(fact)
    }
}

pub(crate) fn volatile_let_statements(program: &HirProgram) -> HashSet<NodeId> {
    let mut out = HashSet::new();
    for callable in &program.callables {
        collect_volatile_lets(&callable.body.statements, &mut out);
    }
    out
}

fn collect_volatile_lets(statements: &[HirStmt], out: &mut HashSet<NodeId>) {
    for statement in statements {
        match &statement.kind {
            HirStmtKind::Let { modifiers, .. }
                if modifiers.iter().any(|modifier| modifier.name == "vol") =>
            {
                out.insert(statement.id);
            }
            HirStmtKind::Guarded(_, body)
            | HirStmtKind::Block(body)
            | HirStmtKind::Foreach { body, .. }
            | HirStmtKind::SyncBlock(body)
            | HirStmtKind::Defer(body)
            | HirStmtKind::Mutex(body) => collect_volatile_lets(body, out),
            HirStmtKind::Match { arms, .. } => {
                for arm in arms {
                    collect_volatile_lets(&arm.body, out);
                }
            }
            _ => {}
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Truth {
    True,
    False,
    Unknown,
}

impl Truth {
    fn from_bool(value: bool) -> Self {
        if value { Self::True } else { Self::False }
    }

    fn not(self) -> Self {
        match self {
            Self::True => Self::False,
            Self::False => Self::True,
            Self::Unknown => Self::Unknown,
        }
    }

    fn and(self, other: Self) -> Self {
        match (self, other) {
            (Self::False, _) | (_, Self::False) => Self::False,
            (Self::True, Self::True) => Self::True,
            _ => Self::Unknown,
        }
    }

    fn or(self, other: Self) -> Self {
        match (self, other) {
            (Self::True, _) | (_, Self::True) => Self::True,
            (Self::False, Self::False) => Self::False,
            _ => Self::Unknown,
        }
    }
}

fn compare_intervals(op: BinaryOpKind, left: &Interval, right: &Interval) -> Truth {
    if left.is_empty() || right.is_empty() {
        return Truth::Unknown;
    }
    let relation = match op {
        BinaryOpKind::Lt => interval_lt(left, right),
        BinaryOpKind::Le => interval_le(left, right),
        BinaryOpKind::Gt => interval_gt(left, right),
        BinaryOpKind::Ge => interval_ge(left, right),
        BinaryOpKind::Eq => interval_eq(left, right),
        BinaryOpKind::Neq => interval_eq(left, right).not(),
        _ => return Truth::Unknown,
    };
    relation
}

fn interval_lt(left: &Interval, right: &Interval) -> Truth {
    match (left.upper, right.lower) {
        (Some(hi), Some(lo)) if hi < lo => return Truth::True,
        _ => {}
    }
    match (left.lower, right.upper) {
        (Some(lo), Some(hi)) if lo >= hi => Truth::False,
        _ => Truth::Unknown,
    }
}

fn interval_le(left: &Interval, right: &Interval) -> Truth {
    match (left.upper, right.lower) {
        (Some(hi), Some(lo)) if hi <= lo => return Truth::True,
        _ => {}
    }
    match (left.lower, right.upper) {
        (Some(lo), Some(hi)) if lo > hi => Truth::False,
        _ => Truth::Unknown,
    }
}

fn interval_gt(left: &Interval, right: &Interval) -> Truth {
    match (left.lower, right.upper) {
        (Some(lo), Some(hi)) if lo > hi => return Truth::True,
        _ => {}
    }
    match (left.upper, right.lower) {
        (Some(hi), Some(lo)) if hi <= lo => Truth::False,
        _ => Truth::Unknown,
    }
}

fn interval_ge(left: &Interval, right: &Interval) -> Truth {
    match (left.lower, right.upper) {
        (Some(lo), Some(hi)) if lo >= hi => return Truth::True,
        _ => {}
    }
    match (left.upper, right.lower) {
        (Some(hi), Some(lo)) if hi < lo => Truth::False,
        _ => Truth::Unknown,
    }
}

fn interval_eq(left: &Interval, right: &Interval) -> Truth {
    if left.is_fully_bounded() && right.is_fully_bounded() {
        if left.lower == right.lower && left.upper == right.upper && left.is_point().is_some() {
            return Truth::True;
        }
    }
    match (left.upper, right.lower, left.lower, right.upper) {
        (Some(left_hi), Some(right_lo), _, _) if left_hi < right_lo => Truth::False,
        (_, _, Some(left_lo), Some(right_hi)) if left_lo > right_hi => Truth::False,
        _ => Truth::Unknown,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hir::fact_layer::{FactContext, build_fact_layer};
    use crate::hir::lower_program;

    fn lower(src: &str) -> HirProgram {
        let tokens = crate::lexer::tokenize(src).expect("tokenize");
        let mut parser = crate::parser::Parser::new(tokens, src);
        let items = parser.parse_program().expect("parse");
        let mut program = lower_program(&items);
        let universe = crate::type_universe::TypeUniverse::new();
        let graph = crate::casting::graph::CastingGraph::new();
        crate::hir::typing::annotate_types(&mut program, &universe, &graph);
        program
    }

    fn guard_ids(program: &HirProgram) -> Vec<NodeId> {
        fn walk(statements: &[HirStmt], out: &mut Vec<NodeId>) {
            for statement in statements {
                match &statement.kind {
                    HirStmtKind::Guarded(_, body) => {
                        out.push(statement.id);
                        walk(body, out);
                    }
                    HirStmtKind::Block(body)
                    | HirStmtKind::Foreach { body, .. }
                    | HirStmtKind::SyncBlock(body)
                    | HirStmtKind::Defer(body)
                    | HirStmtKind::Mutex(body) => walk(body, out),
                    HirStmtKind::Match { arms, .. } => {
                        for arm in arms {
                            walk(&arm.body, out);
                        }
                    }
                    _ => {}
                }
            }
        }
        let mut out = Vec::new();
        for callable in &program.callables {
            walk(&callable.body.statements, &mut out);
        }
        out
    }

    fn plan(src: &str) -> (HirProgram, RangeGuardElisionPlan) {
        let program = lower(src);
        let layer = build_fact_layer(&program, FactContext::default());
        let plan = build_range_guard_elision_plan(&program, &layer);
        (program, plan)
    }

    #[test]
    fn provenance_guard_is_proven_false_after_constant_assignment() {
        let (program, plan) = plan(
            "export defn f() -> Int {\n\
                 let i: Int = 0;\n\
                 i = i + 2;\n\
                 when i < 0 || i >= 4 { trap; };\n\
                 term i;\n\
             };\n",
        );
        let ids = guard_ids(&program);
        assert_eq!(ids.len(), 1, "source guard stays in HIR");
        assert!(plan.is_elided(ids[0]), "proven bounds guard must be elided");
        assert_eq!(plan.elided_count(), 1);
        assert!(plan.inspected_guards() >= 1);
    }

    #[test]
    fn unproven_index_guard_stays_emitted() {
        let (program, plan) = plan(
            "export defn f(i: Int) -> Int {\n\
                 when i < 0 || i >= 4 { trap; };\n\
                 term i;\n\
             };\n",
        );
        let ids = guard_ids(&program);
        assert_eq!(ids.len(), 1);
        assert!(!plan.is_elided(ids[0]));
        assert_eq!(plan.elided_count(), 0);
        assert!(plan.inspected_guards() >= 1);
    }

    #[test]
    fn loop_carried_read_before_assignment_stays_emitted() {
        let (program, plan) = plan(
            "export defn f(x: Int) -> Int {\n\
                 let stable: Int = 1;\n\
                 let carried: Int = 0;\n\
                 foreach i in 0..2 {\n\
                     let fresh: Int = 7;\n\
                     when carried < 0 { trap; };\n\
                     when stable < 0 { trap; };\n\
                     when fresh < 0 { trap; };\n\
                     carried = x;\n\
                 };\n\
                 term carried;\n\
             };\n",
        );
        let ids = guard_ids(&program);
        assert_eq!(ids.len(), 3, "source guards stay in HIR");
        assert!(
            !plan.is_elided(ids[0]),
            "loop-carried read before assignment must not see the pre-header zero"
        );
        assert!(
            plan.is_elided(ids[1]),
            "stable outer local must keep its proven range"
        );
        assert!(
            plan.is_elided(ids[2]),
            "fresh body producer must keep its proven range"
        );
        assert_eq!(plan.elided_count(), 2);
        assert_eq!(plan.inspected_guards(), 3);
    }

    #[test]
    fn false_premise_keeps_reachable_bounds_guard() {
        let (program, plan) = plan(
            "export defn f() -> Int {\n\
                 let i: Int = 0;\n\
                 i = i + 4;\n\
                 when i < 0 || i >= 4 { trap; };\n\
                 term i;\n\
             };\n",
        );
        let ids = guard_ids(&program);
        assert_eq!(ids.len(), 1);
        assert!(!plan.is_elided(ids[0]));
        assert_eq!(plan.elided_count(), 0);
    }
}
