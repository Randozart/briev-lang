//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//
//! 2027-01-02 (#348): exact observations on successful immutable text
//! construction. No address, allocation or mutable buffer fact escapes.
//! Replace this bridge when the verifier consumes HIR sequence facts directly.
use super::*;
use crate::casting::graph::LaneKind;

// Bound cumulative materialization, including repeated doubling through aliases.
pub(super) const DEPTH: usize = 64;
pub(super) const BUDGET: usize = 1 << 20;

pub(super) fn candidate(projections: &Projections<'_>, value: &HirExpr) -> bool {
    matches!(
        &value.kind,
        E::Binary {
            op: BinaryOpKind::Eq | BinaryOpKind::Neq,
            left, ..
        } if left.ty.as_ref().is_some_and(|ty| projections.string_type(ty))
    ) || matches!(&value.kind, E::Call {callee,..} if callee == "Load#")
}

impl<'a> MeasureFlow<'a, '_> {
    fn reserve_text(&mut self, size: usize) -> Option<()> {
        self.text_budget = self.text_budget.checked_sub(size)?;
        Some(())
    }

    pub(super) fn retain_text(&mut self, s: &str) -> Option<Rc<str>> {
        self.reserve_text(s.len())?;
        Some(Rc::from(s))
    }

    fn text(&mut self, ty: &'a Type, expr: &'a HirExpr, depth: usize) -> Option<Rc<str>> {
        let Extent::Text(text) = self.derive(ty, expr, depth)?.extent else {
            return None;
        };
        Some(text)
    }

    pub(super) fn text_value(
        &mut self,
        ty: &'a Type,
        expr: &'a HirExpr,
        depth: usize,
    ) -> Option<Rc<str>> {
        match &expr.kind {
            E::Literal(HirLiteral::Bytes(bytes)) => {
                self.retain_text(std::str::from_utf8(bytes).ok()?)
            }
            E::Binary {
                op: BinaryOpKind::Add | BinaryOpKind::Concat,
                left,
                right,
            } => {
                let left = self.text(ty, left, depth)?;
                let right = self.text(ty, right, depth)?;
                let size = left.len().checked_add(right.len())?;
                self.reserve_text(size)?;
                let mut joined = String::with_capacity(size);
                joined.push_str(&left);
                joined.push_str(&right);
                Some(Rc::from(joined))
            }
            _ => None,
        }
    }

    pub(super) fn content(&mut self, value: &'a HirExpr) -> Option<Expr> {
        (self.projections.model.resolve(&Type::int()) == (ScalarModel::SignedWord { bits: 64 }))
            .then_some(())?;
        match &value.kind {
            E::Binary {
                op: op @ (BinaryOpKind::Eq | BinaryOpKind::Neq),
                left,
                right,
            } if value.ty.as_ref() == Some(&Type::bool_()) => {
                let ty = left.ty.as_ref()?;
                self.projections.string_type(ty).then_some(())?;
                let same = self.text(ty, left, DEPTH)? == self.text(ty, right, DEPTH)?;
                Some(Expr::Bool(same == (*op == BinaryOpKind::Eq)))
            }
            E::Call { callee, args, .. }
                if callee == "Load#" && value.ty.as_ref() == Some(&Type::int()) =>
            {
                let [address, width] = args.as_slice() else {
                    return None;
                };
                (self.offset(Some(width), 0)? == 1).then_some(())?;
                let (base, index) = self.byte_address(address)?;
                let bytes = self.text(base.ty.as_ref()?, base, DEPTH)?;
                Some(Expr::Decimal(i64::from(*bytes.as_bytes().get(index)?)))
            }
            _ => None,
        }
    }

    fn byte_address(&self, address: &'a HirExpr) -> Option<(&'a HirExpr, usize)> {
        let (base, offset) = match &address.kind {
            E::Binary {
                op: BinaryOpKind::Add,
                left,
                right,
            } if address.ty.as_ref() == Some(&Type::int()) => {
                (left.as_ref(), self.offset(Some(right), 0)?)
            }
            _ => (address, 0),
        };
        let ptr = match &base.kind {
            E::Cast {
                inner,
                to,
                via: Some(path),
            } if to == &Type::int()
                && base.ty.as_ref() == Some(to)
                && path.len() == 1
                && path[0].lane == LaneKind::Bitcast =>
            {
                inner.as_ref()
            }
            _ if offset == 0 => base,
            _ => return None,
        };
        let E::Call { callee, args, .. } = &ptr.kind else {
            return None;
        };
        let [source] = args.as_slice() else {
            return None;
        };
        (callee == "StringData#"
            && matches!(ptr.ty.as_ref(), Some(Type::Ptr(t)) if matches!(t.as_ref(), Type::Bits(8)))
            && self.projections.string_type(source.ty.as_ref()?))
        .then_some((source, offset))
    }
}
