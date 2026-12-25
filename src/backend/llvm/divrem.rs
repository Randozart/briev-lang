// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//! PE-5 C2: consume HIR range facts in integer division/remainder lowering.
//!
//! The proof query is intentionally narrow and total: it reads only facts
//! keyed by the exact HIR expression-use version, propagates them through the
//! public range lattice, and accepts a divisor only when the right operand is
//! a pure checked constant. Every rewrite is emitted after the ordinary
//! integer operand normalization, so the existing AST/fallback path is
//! untouched.

use super::{LlvmBackend, TypedRegister};
use crate::ast::{BinaryOpKind, Type};
use crate::hir::expr::{HirExpr, HirExprKind, HirLiteral};
use crate::hir::fact_layer::{FactId, FactStatus, ValueVersion};
use crate::hir::ids::NodeId;
use crate::hir::ownership::HirValueKey;
use crate::hir::range::{Interval, RangeFact};
use std::collections::BTreeSet;
use std::fmt::Write;

pub(crate) const CONSUMER_ID: &str = "llvm.div_rem.range";
const OBLIGATION: &str = "llvm.div_rem.range";
const ORIGIN: &str = "llvm.div_rem";

/// Proof carried by a consumed `sdiv`/`srem`/`sdiv` rewrite site. The range
/// comes from the HIR fact layer (identifier uses) or from the literal
/// lattice; either way the emitter re-verifies the target width before it
/// becomes a rewrite.
#[derive(Debug, Clone)]
pub(crate) struct DivRemProof {
    pub(super) range: RangeFact,
    pub(super) facts: BTreeSet<FactId>,
    pub(super) divisor: i64,
    pub(super) node: NodeId,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SignMode {
    NonNegative,
    NonPositiveExcludingMin,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MagnitudeOp {
    Div,
    Rem,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DivRemPlan {
    Constant(i64),
    CopyLeft,
    NegateLeft,
    Magnitude {
        op: MagnitudeOp,
        modulus: u64,
        shift: Option<u32>,
        sign: SignMode,
        negate_result: bool,
    },
}

impl LlvmBackend {
    /// PE-5 C2 proof query. Only the `Int` protocol pair qualifies; the
    /// divisor must be a pure constant, checked at the emit point, and the
    /// range must be proven (unknown or unknown-fact facts fail closed).
    pub(crate) fn hir_divrem_proof(
        &self,
        op: BinaryOpKind,
        left: &HirExpr,
        right: &HirExpr,
        node: NodeId,
    ) -> Option<DivRemProof> {
        if !matches!(op, BinaryOpKind::Div | BinaryOpKind::Mod) {
            return None;
        }
        let left_ty = left.ty.as_ref()?;
        let right_ty = right.ty.as_ref()?;
        if !self.is_protocol_member(left_ty, "Int") || !self.is_protocol_member(right_ty, "Int") {
            return None;
        }
        let expected_word = self.llvm_type(left_ty);
        if self.llvm_type(right_ty) != expected_word {
            return None;
        }
        let divisor = self.eval_hir_int_const(right)?;
        if divisor == 0 || divisor == i64::MIN {
            return None;
        }
        let Some((range, facts)) = self.hir_range_of_expr(left) else {
            crate::proof_census::record_missing_fact(
                crate::proof_census::SiteKind::DivRem,
                OBLIGATION,
                ORIGIN,
                &format!("node.{}", node.0),
                "no proven dividend range",
            );
            return None;
        };
        if range.is_unknown() {
            return None;
        }
        Some(DivRemProof {
            range,
            facts,
            divisor,
            node,
        })
    }

    /// Walk an expression's HIR lattice and return (range, consumed facts).
    /// Literals and unshadowed constants evaluate directly; identifier uses
    /// read the revision-bound fact layer; binary/unary cases propagate
    /// through the public range lattice with the same op set as the
    /// range-guard elision plan.
    fn hir_range_of_expr(&self, expr: &HirExpr) -> Option<(RangeFact, BTreeSet<FactId>)> {
        self.range_of_expr_and_facts(expr)
    }

    fn range_of_expr_and_facts(&self, expr: &HirExpr) -> Option<(RangeFact, BTreeSet<FactId>)> {
        match &expr.kind {
            HirExprKind::Literal(HirLiteral::Int(value)) => {
                Some((RangeFact::point(*value), BTreeSet::new()))
            }
            HirExprKind::Identifier(_) => Some(self.identifier_range_and_facts(expr.id)?),
            HirExprKind::Unary {
                op: crate::ast::UnaryOpKind::Neg,
                inner,
            } => {
                let (range, facts) = self.hir_range_of_expr(inner)?;
                let negated = range.neg();
                (!range.is_unknown()).then_some((negated, facts))
            }
            HirExprKind::Binary { op, left, right } => {
                let (lhs, mut facts) = self.hir_range_of_expr(left)?;
                let (rhs, right_facts) = self.hir_range_of_expr(right)?;
                facts.extend(right_facts);
                let range = combine_range(*op, &lhs, &rhs)?;
                Some((range, facts))
            }
            _ => None,
        }
    }

    fn identifier_range_and_facts(&self, node: NodeId) -> Option<(RangeFact, BTreeSet<FactId>)> {
        let version = self
            .hir_fact_layer
            .value_versions
            .expression_uses
            .get(&node)?;
        if !self.is_pure_scalar_version(version) {
            return None;
        }
        match self.hir_fact_layer.range(version) {
            FactStatus::Proven(record) => match record.value() {
                Some(range) => Some((range.clone(), BTreeSet::from([record.id.clone()]))),
                None => None,
            },
            _ => None,
        }
    }

    fn is_pure_scalar_version(&self, version: &ValueVersion) -> bool {
        match &version.value {
            HirValueKey::Global { .. } => false,
            HirValueKey::Let { statement, .. } => !self.volatile_let_statements.contains(statement),
            HirValueKey::Param { .. }
            | HirValueKey::ForeachItem { .. }
            | HirValueKey::PatternBinding { .. } => true,
        }
    }

    /// Resolve a pure checked constant divisor from HIR literals,
    /// unshadowed module constants, and checked pure arithmetic.
    pub(crate) fn eval_hir_int_const(&self, expr: &HirExpr) -> Option<i64> {
        match &expr.kind {
            HirExprKind::Literal(HirLiteral::Int(value)) => Some(*value),
            HirExprKind::Literal(HirLiteral::Char(ch)) => Some(*ch as i64),
            HirExprKind::Identifier(name) if !self.identifier_shadows_constant(name) => {
                self.ctx.const_values.get(name).copied()
            }
            HirExprKind::Unary {
                op: crate::ast::UnaryOpKind::Neg,
                inner,
            } => self.eval_hir_int_const(inner)?.checked_neg(),
            HirExprKind::Unary {
                op: crate::ast::UnaryOpKind::BitNot,
                inner,
            } => self.eval_hir_int_const(inner).map(|value| !value),
            HirExprKind::Binary { op, left, right } => {
                let left = self.eval_hir_int_const(left)?;
                let right = self.eval_hir_int_const(right)?;
                eval_const_binary(*op, left, right)
            }
            _ => None,
        }
    }

    fn identifier_shadows_constant(&self, name: &str) -> bool {
        self.get_local(name).is_some()
            || self.fun.last_val_temps.contains_key(name)
            || self.fun.phi_field_regs.contains_key(name)
            || self.fun.pending_phi_backedge.contains_key(name)
            || self.ctx.field_index_map.contains_key(name)
    }

    pub(crate) fn try_emit_divrem_range_rewrite(
        &mut self,
        out: &mut String,
        v: &str,
        kind: &BinaryOpKind,
        left: &TypedRegister,
        right: &TypedRegister,
        ret_ty: &Type,
        proof: &DivRemProof,
        indent: &str,
    ) -> Option<TypedRegister> {
        if !matches!(kind, BinaryOpKind::Div | BinaryOpKind::Mod) {
            return None;
        }
        let expected_word = self.llvm_type(&left.ty);
        if !self.is_protocol_member(&left.ty, "Int")
            || !self.is_protocol_member(&right.ty, "Int")
            || self.llvm_type(&right.ty) != expected_word
        {
            return None;
        }
        let left_width = self.value_width_or_target_width(out, &left.name);
        let right_width = self.value_width_or_target_width(out, &right.name);
        if left_width != expected_word || right_width != expected_word {
            return None;
        }
        let magnitude_op = match kind {
            BinaryOpKind::Div => MagnitudeOp::Div,
            BinaryOpKind::Mod => MagnitudeOp::Rem,
            _ => return None,
        };
        let plan = plan_divrem(magnitude_op, &proof.range, proof.divisor)?;
        if !self.consume_divrem_facts(&proof.facts, proof.node) {
            return None;
        }
        let name = emit_divrem_plan(self, out, v, &left.name, plan, indent, &left_width)?;
        Some(TypedRegister {
            name: name,
            ty: ret_ty.clone(),
        })
    }

    fn consume_divrem_facts(&mut self, facts: &BTreeSet<FactId>, node: NodeId) -> bool {
        if self.hir_consumer_registry.revision != self.hir_fact_layer.revision() {
            crate::proof_census::record_missing_fact(
                crate::proof_census::SiteKind::DivRem,
                OBLIGATION,
                ORIGIN,
                &format!("node.{}", node.0),
                "revision-mismatch",
            );
            return false;
        }
        let consumer = crate::hir::ConsumerId::new(CONSUMER_ID);
        for fact in facts {
            match self.hir_fact_layer.consume(
                &mut self.hir_consumer_registry,
                &consumer,
                fact,
                OBLIGATION,
            ) {
                crate::hir::fact_layer::ConsumeOutcome::Consumed => {
                    crate::proof_census::record_consumed(
                        crate::proof_census::SiteKind::DivRem,
                        OBLIGATION,
                        ORIGIN,
                        &format!("node.{}", node.0),
                        &format!("{}", fact),
                        CONSUMER_ID,
                    );
                }
                _ => {
                    crate::proof_census::record_missing_fact(
                        crate::proof_census::SiteKind::DivRem,
                        OBLIGATION,
                        ORIGIN,
                        &format!("node.{}", node.0),
                        "stale/defeated/unregistered fact",
                    );
                    return false;
                }
            }
        }
        // Zero consumed facts is fine: the proof comes from the lattice on
        // pure literals, which is unrecorded by design.
        true
    }
}

pub(crate) fn eval_const_binary(op: BinaryOpKind, left: i64, right: i64) -> Option<i64> {
    match op {
        BinaryOpKind::Add => left.checked_add(right),
        BinaryOpKind::Sub => left.checked_sub(right),
        BinaryOpKind::Mul => left.checked_mul(right),
        BinaryOpKind::Div if right != 0 => left.checked_div(right),
        BinaryOpKind::Mod => {
            if right == 0 {
                return None;
            }
            left.checked_rem(right)
        }
        BinaryOpKind::BitAnd => Some(left & right),
        BinaryOpKind::BitOr => Some(left | right),
        BinaryOpKind::BitXor => Some(left ^ right),
        BinaryOpKind::Shl => {
            let shift = u32::try_from(right).ok()?;
            if shift >= 64 {
                return None;
            }
            Some(left.wrapping_shl(shift))
        }
        BinaryOpKind::Shr => {
            let shift = u32::try_from(right).ok()?;
            if shift >= 64 {
                return None;
            }
            Some(left >> shift)
        }
        _ => None,
    }
}

pub(crate) fn combine_range(
    op: BinaryOpKind,
    lhs: &RangeFact,
    rhs: &RangeFact,
) -> Option<RangeFact> {
    let fact = match op {
        BinaryOpKind::Add => lhs.add(rhs),
        BinaryOpKind::Sub => lhs.sub(rhs),
        BinaryOpKind::Mul => lhs.mul(&rhs),
        BinaryOpKind::Div => lhs.div_const(rhs.point_value()?),
        BinaryOpKind::Mod => lhs.rem_const(rhs.point_value()?),
        BinaryOpKind::BitAnd => lhs.bitand_const(rhs.point_value()?),
        BinaryOpKind::Shl => u32::try_from(rhs.point_value()?)
            .ok()
            .map(|shift| lhs.shl_const(shift))?,
        _ => return None,
    };
    (!fact.is_unknown()).then_some(fact)
}

pub(crate) fn prove_nonnegative(range: &RangeFact) -> bool {
    range.interval.lower.is_some_and(|lower| lower >= 0) && !range.interval.is_empty()
}

pub(crate) fn excludes_i64_min(range: &RangeFact) -> bool {
    range.interval.lower.is_some_and(|lower| lower > i64::MIN) && !range.interval.is_empty()
}

pub(crate) fn inside_modulus(range: &RangeFact, modulus: u64) -> bool {
    let (Some(lower), Some(upper)) = (range.interval.lower, range.interval.upper) else {
        return false;
    };
    let modulus = modulus as i128;
    (lower as i128) > -(modulus as i128) && (upper as i128) < modulus
}

pub(crate) fn plan_divrem(op: MagnitudeOp, range: &RangeFact, divisor: i64) -> Option<DivRemPlan> {
    if divisor == 0 || divisor == i64::MIN {
        return None;
    }
    let modulus = divisor.unsigned_abs();
    // Exact point fold — signed semantics, checked.
    if let Some(value) = range.point_value() {
        let folded = match op {
            MagnitudeOp::Rem => value.checked_rem(divisor),
            MagnitudeOp::Div => value.checked_div(divisor),
        };
        if let Some(folded) = folded {
            return Some(DivRemPlan::Constant(folded));
        }
    }
    // Divisibility-zero remainder: the dividend is a multiple of |d|.
    if op == MagnitudeOp::Rem {
        if let Some(divisibility) = range.divisibility {
            if divisibility.is_divisible() && divisibility.divisor % modulus == 0 {
                return Some(DivRemPlan::Constant(0));
            }
        }
    }
    // Identity — the interval lies strictly inside (-|d|, |d|).
    if inside_modulus(range, modulus) {
        return Some(match op {
            MagnitudeOp::Rem => DivRemPlan::CopyLeft,
            MagnitudeOp::Div => DivRemPlan::Constant(0),
        });
    }
    // `/ -1` / `% -1`.
    if excludes_i64_min(range) {
        if divisor == -1 {
            return Some(match op {
                MagnitudeOp::Div => DivRemPlan::NegateLeft,
                MagnitudeOp::Rem => DivRemPlan::Constant(0),
            });
        }
    }
    // Proven nonnegative — magic-word / magnitude path with sign-safe lowering.
    if prove_nonnegative(range) {
        if modulus.is_power_of_two() {
            let shift = modulus.trailing_zeros();
            return Some(DivRemPlan::Magnitude {
                op,
                modulus,
                shift: Some(shift),
                sign: SignMode::NonNegative,
                negate_result: op == MagnitudeOp::Div && divisor < 0,
            });
        }
        return Some(DivRemPlan::Magnitude {
            op,
            modulus,
            shift: None,
            sign: SignMode::NonNegative,
            negate_result: op == MagnitudeOp::Div && divisor < 0,
        });
    }
    // Proven nonpositive (excluding i64::MIN) — non-positive magnitude path.
    if excludes_i64_min(range)
        && range.interval.upper.is_some_and(|upper| upper <= 0)
        && range.interval.lower.is_none_or(|lower| lower <= 0)
    {
        return Some(DivRemPlan::Magnitude {
            op,
            modulus,
            shift: modulus.is_power_of_two().then(|| modulus.trailing_zeros()),
            sign: SignMode::NonPositiveExcludingMin,
            negate_result: op == MagnitudeOp::Rem || (op == MagnitudeOp::Div && divisor > 0),
        });
    }
    None
}

pub(crate) fn emit_divrem_plan(
    backend: &mut LlvmBackend,
    out: &mut String,
    v: &str,
    left: &str,
    plan: DivRemPlan,
    indent: &str,
    word: &str,
) -> Option<String> {
    match plan {
        DivRemPlan::Constant(value) => {
            writeln!(out, "{indent}{v} = add {word} 0, {value}").ok();
            Some(v.to_string())
        }
        DivRemPlan::CopyLeft => Some(left.to_string()),
        DivRemPlan::NegateLeft => {
            emit_sub_zero(out, indent, v, left, word);
            Some(v.to_string())
        }
        DivRemPlan::Magnitude {
            op,
            modulus,
            shift,
            sign,
            negate_result,
        } => {
            let magnitude = if sign == SignMode::NonNegative {
                left.to_string()
            } else {
                let temp = backend.fun.gen_reg();
                emit_sub_zero(out, indent, &temp, left, word);
                temp
            };
            if negate_result {
                let reduced = backend
                    .emit_magnitude_op(out, None, op, modulus, shift, &magnitude, indent, word);
                emit_sub_zero(out, indent, v, &reduced, word);
            } else {
                backend.emit_magnitude_op(
                    out,
                    Some(v),
                    op,
                    modulus,
                    shift,
                    &magnitude,
                    indent,
                    word,
                );
            }
            Some(v.to_string())
        }
    }
}

impl LlvmBackend {
    fn emit_magnitude_op(
        &mut self,
        out: &mut String,
        dst: Option<&str>,
        op: MagnitudeOp,
        modulus: u64,
        shift: Option<u32>,
        input: &str,
        indent: &str,
        word: &str,
    ) -> String {
        let dst = dst
            .map(str::to_string)
            .unwrap_or_else(|| self.fun.gen_reg());
        match (op, shift) {
            (MagnitudeOp::Div, Some(shift)) => {
                writeln!(out, "{indent}{dst} = lshr {word} {input}, {shift}").ok();
            }
            (MagnitudeOp::Div, None) => {
                writeln!(out, "{indent}{dst} = udiv {word} {input}, {modulus}").ok();
            }
            (MagnitudeOp::Rem, Some(shift)) => {
                let mask = modulus.saturating_sub(1);
                writeln!(out, "{indent}{dst} = and {word} {input}, {mask}").ok();
                let _ = shift;
            }
            (MagnitudeOp::Rem, None) => {
                writeln!(out, "{indent}{dst} = urem {word} {input}, {modulus}").ok();
            }
        }
        dst
    }
}

fn emit_sub_zero(out: &mut String, indent: &str, dst: &str, src: &str, word: &str) {
    writeln!(out, "{indent}{dst} = sub {word} 0, {src}").ok();
}
