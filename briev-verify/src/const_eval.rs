// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//! Exact constant evaluation for the verifier's signed 64-bit word model.
//!
//! Contract bounds are routinely written as constant expressions (`1 << 52`,
//! `0x7FFFFF + 1`) instead of decimal literals. One shared fold keeps bound
//! extraction, symbolic evaluation and SMT encoding in agreement about their
//! value. It deliberately refuses operations whose value is not defined by the
//! verifier's source model: division/remainder by zero or `MIN / -1`, and
//! shift counts outside `0..64`.

use crate::ast::{BinaryOpKind as Op, Expr, UnaryOpKind};

/// Fold a fully constant word expression to the signed 64-bit value produced
/// by Briev's wrapping integer operations.
///
/// A non-constant or exceptional subtree returns `None`; callers stay on their
/// conservative undecidable path instead of inventing a value.
pub(crate) fn fold_expr(expr: &Expr) -> Option<i64> {
    match expr {
        Expr::Decimal(value) | Expr::TaggedLiteral(value, _) => Some(*value),
        Expr::UnaryOp(UnaryOpKind::Neg, inner) => fold_expr(inner).map(i64::wrapping_neg),
        Expr::BinaryOp(op, left, right) => fold_binary(*op, fold_expr(left)?, fold_expr(right)?),
        _ => None,
    }
}

/// Fold a binary word operation over exact signed 64-bit operands.
pub(crate) fn fold_binary(op: Op, left: i64, right: i64) -> Option<i64> {
    match op {
        Op::Add => Some(left.wrapping_add(right)),
        Op::Sub => Some(left.wrapping_sub(right)),
        Op::Mul => Some(left.wrapping_mul(right)),
        Op::Div => left.checked_div(right),
        Op::Mod => left.checked_rem(right),
        Op::Shl => shift_amount(right).and_then(|shift| left.checked_shl(shift)),
        Op::Shr => shift_amount(right).and_then(|shift| left.checked_shr(shift)),
        Op::BitAnd => Some(left & right),
        Op::BitOr => Some(left | right),
        Op::BitXor => Some(left ^ right),
        _ => None,
    }
}

/// The production `SymbolicValue::Binary` spelling of the same operators.
///
/// Symbolic values carry their operator as text; delegating here keeps literal
/// folding identical to AST constant folding rather than maintaining a second
/// semantics table.
pub(crate) fn fold_symbol(op: &str, left: i64, right: i64) -> Option<i64> {
    let op = match op {
        "+" => Op::Add,
        "-" => Op::Sub,
        "*" => Op::Mul,
        "/" => Op::Div,
        "%" => Op::Mod,
        "<<" => Op::Shl,
        ">>" => Op::Shr,
        "&" => Op::BitAnd,
        "|" => Op::BitOr,
        "^" => Op::BitXor,
        _ => return None,
    };
    fold_binary(op, left, right)
}

/// A shift count the verifier's source model defines.
///
/// The backend clamps a runtime count to the operand width and selects a total
/// result; the interpreter masks it. A constant out-of-range spelling is not
/// folded here because those layers disagree about that edge, so keeping the
/// obligation undecidable is the only sound choice.
fn shift_amount(value: i64) -> Option<u32> {
    let shift = u32::try_from(value).ok()?;
    (shift < 64).then_some(shift)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ast::{BinaryOpKind as Op, Expr};

    fn binop(left: Expr, op: Op, right: Expr) -> Expr {
        Expr::BinaryOp(op, Box::new(left), Box::new(right))
    }

    #[test]
    fn folds_constant_shift_bounds() {
        let expr = binop(Expr::Decimal(1), Op::Shl, Expr::Decimal(52));
        assert_eq!(fold_expr(&expr), Some(1_i64 << 52));
        assert_eq!(
            fold_expr(&Expr::UnaryOp(
                UnaryOpKind::Neg,
                Box::new(binop(
                    binop(Expr::Decimal(1), Op::Shl, Expr::Decimal(8)),
                    Op::Add,
                    Expr::Decimal(1),
                )),
            )),
            Some(-257)
        );
    }

    #[test]
    fn folds_wrapping_and_bitwise_constants() {
        assert_eq!(
            fold_expr(&binop(Expr::Decimal(i64::MAX), Op::Add, Expr::Decimal(1))),
            Some(i64::MIN)
        );
        let masked = binop(
            binop(Expr::Decimal(0x7F), Op::BitAnd, Expr::Decimal(0xFF)),
            Op::Shr,
            Expr::Decimal(4),
        );
        assert_eq!(fold_expr(&masked), Some(7));
    }

    #[test]
    fn refuses_exceptional_and_out_of_range_constants() {
        for expr in [
            binop(Expr::Decimal(1), Op::Shl, Expr::Decimal(64)),
            binop(Expr::Decimal(1), Op::Shl, Expr::Decimal(-1)),
            binop(Expr::Decimal(1), Op::Div, Expr::Decimal(0)),
            binop(Expr::Decimal(i64::MIN), Op::Div, Expr::Decimal(-1)),
            binop(Expr::Decimal(1), Op::Mod, Expr::Decimal(0)),
        ] {
            assert_eq!(fold_expr(&expr), None, "{expr}");
        }
    }
}
