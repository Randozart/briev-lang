// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//! PE-5 C2 focused tests — moved here so the ratchet excludes them.

#[cfg(test)]
mod tests {
    use crate::backend::llvm::LlvmBackend;
    use crate::backend::llvm::divrem::*;
    use crate::hir::range::RangeFact;
    use crate::hir::range::{Divisibility, Interval};

    fn range(lower: Option<i64>, upper: Option<i64>) -> RangeFact {
        RangeFact::from_interval(Interval::new(lower, upper))
    }

    #[test]
    fn point_fold_uses_checked_signed_semantics() {
        let fact = RangeFact::point(-7);
        assert_eq!(
            plan_divrem(MagnitudeOp::Rem, &fact, 4),
            Some(DivRemPlan::Constant(-3))
        );
        assert_eq!(
            plan_divrem(MagnitudeOp::Rem, &fact, -4),
            Some(DivRemPlan::Constant(-3))
        );
        assert_eq!(
            plan_divrem(MagnitudeOp::Div, &fact, 4),
            Some(DivRemPlan::Constant(-1))
        );
        assert_eq!(
            plan_divrem(MagnitudeOp::Div, &fact, -4),
            Some(DivRemPlan::Constant(1))
        );
        assert_eq!(
            plan_divrem(MagnitudeOp::Div, &RangeFact::point(i64::MIN), -1),
            None,
            "INT_MIN / -1 must not become a constant or a shift"
        );
    }

    #[test]
    fn nonnegative_power_of_two_uses_mask_and_shift() {
        let fact = range(Some(0), None);
        assert_eq!(
            plan_divrem(MagnitudeOp::Rem, &fact, 8),
            Some(DivRemPlan::Magnitude {
                op: MagnitudeOp::Rem,
                modulus: 8,
                shift: Some(3),
                sign: SignMode::NonNegative,
                negate_result: false,
            })
        );
        assert_eq!(
            plan_divrem(MagnitudeOp::Div, &fact, -8),
            Some(DivRemPlan::Magnitude {
                op: MagnitudeOp::Div,
                modulus: 8,
                shift: Some(3),
                sign: SignMode::NonNegative,
                negate_result: true,
            })
        );
    }

    #[test]
    fn bounded_negative_range_never_negates_int_min() {
        let safe = range(Some(-1000), Some(-1));
        assert!(matches!(
            plan_divrem(MagnitudeOp::Rem, &safe, 8),
            Some(DivRemPlan::Magnitude {
                sign: SignMode::NonPositiveExcludingMin,
                negate_result: true,
                ..
            })
        ));
        let unsafe_min = range(None, Some(-1));
        assert_eq!(plan_divrem(MagnitudeOp::Rem, &unsafe_min, 8), None);
        assert_eq!(plan_divrem(MagnitudeOp::Div, &unsafe_min, -8), None);
    }

    #[test]
    fn identity_and_divisibility_come_from_interval_and_congruence() {
        let inside = range(Some(-3), Some(3));
        assert_eq!(
            plan_divrem(MagnitudeOp::Rem, &inside, 4),
            Some(DivRemPlan::CopyLeft)
        );
        assert_eq!(
            plan_divrem(MagnitudeOp::Div, &inside, 4),
            Some(DivRemPlan::Constant(0))
        );

        let multiple = RangeFact {
            interval: Interval::UNBOUNDED,
            differences: Default::default(),
            divisibility: Divisibility::from_divisor(12),
        };
        assert_eq!(
            plan_divrem(MagnitudeOp::Rem, &multiple, 4),
            Some(DivRemPlan::Constant(0))
        );
        assert_eq!(plan_divrem(MagnitudeOp::Rem, &multiple, 8), None);
    }
}

#[cfg(test)]
mod backend_tests {
    use crate::backend::llvm::LlvmBackend;
    use crate::backend::llvm::divrem::*;
    use crate::backend::register_types::register_typedefs;
    use crate::hir::range::RangeFact;
    use crate::type_universe::TypeUniverse;

    fn parse(source: &str) -> Vec<crate::ast::TopLevel> {
        let tokens = crate::lexer::tokenize(source).expect("tokenize");
        let mut parser = crate::parser::Parser::new(tokens, source);
        parser.parse_program().expect("parse")
    }

    fn compile(source: &str) -> String {
        let mut items = parse(source);
        let mut universe = TypeUniverse::new();
        register_typedefs(&mut items, &mut universe, 64).expect("register types");
        LlvmBackend::new()
            .with_type_universe(universe)
            .with_force_emit_all(true)
            .generate(&items, None)
    }

    fn body<'a>(ir: &'a str, name: &str) -> &'a str {
        let marker = format!("@{name}(");
        let start = ir
            .find(&marker)
            .unwrap_or_else(|| panic!("missing @{name}:\n{ir}"));
        let start = ir[..start].rfind("define ").unwrap_or(start);
        let end = ir[start..]
            .find("\n}\n")
            .map(|offset| start + offset)
            .unwrap_or(ir.len());
        &ir[start..end]
    }

    #[test]
    fn nonnegative_contract_reduces_power_of_two_and_constant_divisors() {
        let ir = compile(
            "txn t(x: Int) [x >= 0] {\n\
             let a: Int = x % 8;\n\
             let b: Int = x / 8;\n\
             let c: Int = x % 7;\n\
             let d: Int = x / 7;\n\
             term a + b + c + d;\n\
             };\n",
        );
        let body = body(&ir, "t");
        assert!(body.contains("and i64"), "{body}");
        assert!(body.contains("lshr i64"), "{body}");
        assert!(body.contains("urem i64"), "{body}");
        assert!(body.contains("udiv i64"), "{body}");
        assert!(!body.contains("srem i64"), "{body}");
        assert!(!body.contains("sdiv i64"), "{body}");
    }

    #[test]
    fn nested_rewrites_keep_their_own_dividend_facts() {
        let ir = compile(
            "txn t(x: Int, y: Int) [x >= 0] {
                let a: Int = 1 + (x / 8);
                a = a + (x % 8);
                let b: Int = 1 + (y / 8);
                term a + b;
            };",
        );
        let body = body(&ir, "t");
        assert!(body.contains("lshr i64"), "{body}");
        assert!(body.contains("and i64"), "{body}");
        assert_eq!(body.matches("sdiv i64").count(), 1, "{body}");
        assert!(!body.contains("srem i64"), "{body}");
    }

    #[test]
    fn missing_contract_premise_keeps_signed_operations() {
        let ir = compile(
            "defn f(x: Int) -> Int {\n\
             let a: Int = x % 8;\n\
             let b: Int = x / 8;\n\
             term a + b;\n\
             };\n",
        );
        let body = body(&ir, "f");
        assert!(body.contains("srem i64"), "{body}");
        assert!(body.contains("sdiv i64"), "{body}");
        assert!(!body.contains("lshr i64"), "{body}");
        assert!(!body.contains("and i64"), "{body}");
    }

    #[test]
    fn bounded_negative_range_uses_safe_magnitude_negation() {
        let ir = compile(
            "txn t(x: Int) [x >= -1000 && x <= -1] {\n\
             let a: Int = x % 8;\n\
             let b: Int = x / 8;\n\
             let c: Int = x / -8;\n\
             term a + b + c;\n\
             };\n",
        );
        let body = body(&ir, "t");
        assert!(body.contains("and i64"), "{body}");
        assert!(body.contains("lshr i64"), "{body}");
        assert!(body.contains("sub i64 0,"), "{body}");
        assert!(!body.contains("srem i64"), "{body}");
        assert!(!body.contains("sdiv i64"), "{body}");
    }

    #[test]
    fn divisibility_fact_eliminates_remainder() {
        let ir = compile(
            "defn f(n: Int) -> Int {\n\
             let y: Int = n * 4;\n\
             let z: Int = y % 4;\n\
             term z;\n\
             };\n",
        );
        let body = body(&ir, "f");
        assert!(!body.contains("srem i64"), "{body}");
        assert!(body.contains("add i64 0, 0"), "{body}");
    }

    #[test]
    fn volatile_local_does_not_lend_its_range_to_division() {
        let ir = compile(
            "defn f() -> Int {\n\
             vol let x: Int = 8;\n\
             let q: Int = x / 4;\n\
             term q;\n\
             };\n",
        );
        let body = body(&ir, "f");
        assert!(body.contains("sdiv i64"), "{body}");
        assert!(!body.contains("lshr i64"), "{body}");
    }
}
