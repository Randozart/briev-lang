//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//
//! Match bounds use the subject's comparison rules (SPEC §11.3.1).
use super::*;
use crate::proof_engine::callgate::{Verdict, prove_precondition};

pub(super) fn check(
    p: &Pattern,
    subject: &Expr,
    ty: &Type,
    ctx: &mut TypecheckContext,
) -> Result<(), TypeError> {
    match p {
        Pattern::Range(lo, hi) | Pattern::RangeInclusive(lo, hi) => {
            let subject_ty = ctx.canonical_alias(ty);
            for bound in [lo, hi] {
                check_bound((subject, &subject_ty), bound, ctx)?;
            }
        }
        Pattern::Multi(ps) => {
            for alt in ps {
                check(alt, subject, ty, ctx)?;
            }
        }
        Pattern::Tuple(ps) | Pattern::EnumVariant(_, ps) if ps.iter().any(has_range) => {
            return Err(TypeError::InvalidOperation {
                operation: "nested range patterns require a separate match on the extracted value"
                    .into(),
                type_name: ty.to_string(),
            });
        }
        _ => {}
    }
    Ok(())
}

fn has_range(p: &Pattern) -> bool {
    match p {
        Pattern::Range(..) | Pattern::RangeInclusive(..) => true,
        Pattern::Multi(ps) | Pattern::Tuple(ps) | Pattern::EnumVariant(_, ps) => {
            ps.iter().any(has_range)
        }
        _ => false,
    }
}

fn upper_op(p: &Pattern) -> BinaryOpKind {
    if matches!(p, Pattern::RangeInclusive(..)) {
        BinaryOpKind::Le
    } else {
        BinaryOpKind::Lt
    }
}

fn stable(e: &Expr, ctx: &TypecheckContext) -> bool {
    match e {
        Expr::Decimal(_) => true,
        Expr::Identifier(n) => {
            ctx.param_names.contains(n)
                && !ctx.local_shadows.contains(n)
                && ctx.bindings.get(n) == Some(&Type::int())
        }
        _ => false,
    }
}

// 2027-01-01: an unguarded interval with a proven lower test can only
// fall through by failing its upper test. Keep that fact local to this
// proof. Until resolved effect summaries replace this check, stop before
// any guard or operand that could invalidate entry facts.
pub(super) fn covers(subject: &Expr, arms: &[MatchArm], ctx: &TypecheckContext) -> bool {
    if !ctx.in_defn
        || !stable(subject, ctx)
        || !arms.first().is_some_and(|a| interval(a, ctx).is_some())
    {
        return false;
    }
    let mut facts = ctx.known_facts.clone();
    for arm in arms {
        let Some((lo, hi)) = interval(arm, ctx) else {
            break;
        };
        if !lower_holds(lo, subject, &facts) {
            continue;
        }
        let upper = binary(upper_op(&arm.pattern), subject.clone(), hi.clone());
        if matches!(prove_precondition(&upper, &facts), Verdict::Proven) {
            return true;
        }
        let miss = miss_op(&arm.pattern);
        facts.push(binary(miss, subject.clone(), hi.clone()));
    }
    false
}

fn lower_holds(lo: &Expr, subject: &Expr, facts: &[Expr]) -> bool {
    let lower = binary(BinaryOpKind::Ge, subject.clone(), lo.clone());
    let reverse = binary(BinaryOpKind::Le, lo.clone(), subject.clone());
    lo == subject
        || [lower, reverse]
            .iter()
            .any(|goal| matches!(prove_precondition(goal, facts), Verdict::Proven))
}

pub(super) fn for_bounds(pattern: &mut Pattern, f: &mut impl FnMut(&mut Expr)) {
    match pattern {
        Pattern::Range(lo, hi) | Pattern::RangeInclusive(lo, hi) => {
            f(lo);
            f(hi);
        }
        Pattern::Multi(ps) | Pattern::Tuple(ps) | Pattern::EnumVariant(_, ps) => {
            for p in ps {
                for_bounds(p, f);
            }
        }
        _ => {}
    }
}

fn interval<'a>(arm: &'a MatchArm, ctx: &TypecheckContext) -> Option<(&'a Expr, &'a Expr)> {
    let (Pattern::Range(lo, hi) | Pattern::RangeInclusive(lo, hi)) = &arm.pattern else {
        return None;
    };
    (arm.guard.is_none() && stable(lo, ctx) && stable(hi, ctx)).then_some((lo, hi))
}

fn miss_op(p: &Pattern) -> BinaryOpKind {
    if matches!(p, Pattern::Range(..)) {
        BinaryOpKind::Ge
    } else {
        BinaryOpKind::Gt
    }
}

fn ordered(ty: &Type, ctx: &TypecheckContext) -> bool {
    ["Int", "UInt", "Float"]
        .iter()
        .any(|cat| ctx.operand_implements_protocol(ty, cat))
        || matches!(ty, Type::IndexIn(..))
        || *ty == Type::int()
        || *ty == Type::float()
}

fn check_bound(
    subject: (&Expr, &Type),
    bound: &Expr,
    ctx: &mut TypecheckContext,
) -> Result<(), TypeError> {
    let inferred = infer_type_only(bound, ctx)?;
    let ty = ctx.canonical_alias(&inferred);
    if !ordered(subject.1, ctx) {
        return Err(TypeError::InvalidOperation {
            operation: "range pattern requires an ordered numeric value; use a literal or a guard"
                .into(),
            type_name: subject.1.to_string(),
        });
    }
    if !ordered(&ty, ctx) || (&ty != subject.1 && !binary_admission(subject, (bound, &ty), ctx)) {
        return Err(TypeError::TypeMismatch {
            expected: subject.1.to_string(),
            found: ty.to_string(),
            context: "range bound must support comparison with the subject; use a compatible bound"
                .into(),
        });
    }
    Ok(())
}
