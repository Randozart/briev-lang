// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//! Supported terms carry an explicit sort; unsupported syntax has no encoding.
use crate::ast::{BinaryOpKind as Op, Expr, UnaryOpKind};
use crate::symbolic::Measure;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Sort {
    Boolean,
    Word,
}

#[derive(Clone, Copy, Default)]
pub(crate) struct BodySorts<'a> {
    pub(crate) term: Option<Sort>,
    pub(crate) bool_params: &'a [String],
}

impl<'a> BodySorts<'a> {
    pub(crate) fn sort(&self, name: &str) -> Sort {
        if name == "term" {
            return self.term.unwrap_or(Sort::Word);
        }
        if self.bool_params.iter().any(|param| param == name) {
            Sort::Boolean
        } else {
            Sort::Word
        }
    }
}

pub(super) struct Term {
    pub text: String,
    pub sort: Sort,
}

pub(super) fn encode(expr: &Expr) -> Option<Term> {
    encode_with_sorts(expr, BodySorts::default())
}

/// Encode with an explicit sort for `term` (2026-11-15 phase 1b).
///
/// `term_sort` is `Some(Sort::Boolean)` for Bool-typed defns so that
/// `Expr::Identifier("term")` encodes as `Sort::Boolean` and the SMT query
/// declares it as `Bool`. `None` keeps the word model (BitVec 64).
/// Parameter sorts are scoped to this body.
///
/// `sorts.term` follows the `term` contract above, while `sorts.bool_params`
/// classifies Bool input parameters as `Sort::Boolean` rather than words.
pub(super) fn encode_with_sorts(expr: &Expr, sorts: BodySorts<'_>) -> Option<Term> {
    // Fold a fully-constant word subtree first. Bounds like `1 << 24` are
    // idiomatic in contracts, but the SMT operator table deliberately carries
    // no shift signature; the shared constant evaluator keeps the exact
    // wrapping value in the word model instead of refusing the contract as
    // ill-sorted.
    if let Some(value) = crate::const_eval::fold_expr(expr) {
        return Some(Term {
            text: format!("#x{:016x}", value as u64),
            sort: Sort::Word,
        });
    }
    match expr {
        Expr::Bool(value) => Some(Term {
            text: if *value { "(= #b1 #b1)" } else { "(= #b0 #b1)" }.into(),
            sort: Sort::Boolean,
        }),
        Expr::Decimal(value) => Some(Term {
            text: format!("#x{:016x}", *value as u64),
            sort: Sort::Word,
        }),
        Expr::Identifier(name) => {
            let sort = sorts.sort(name);
            Some(Term {
                text: super::symbols::encode(name),
                sort,
            })
        }
        // A handle's stored length is a word symbol, matching the symbolic
        // evaluator's atom (phase 2b). Without it the encoder refuses
        // `term == CharCount#(s)` as ill-sorted, so a body that *is* its own
        // postcondition could never be checked.
        Expr::Reflect(base, target, _) if target == "Length" => length_term(base, Measure::Bytes),
        Expr::Call(name, args, _) if name == "CharCount#" && args.len() == 1 => {
            length_term(&args[0], Measure::Characters)
        }
        Expr::BinaryOp(op, left, right) => binary(
            *op,
            encode_with_sorts(left, sorts)?,
            encode_with_sorts(right, sorts)?,
        ),
        Expr::UnaryOp(UnaryOpKind::Not, inner) => {
            let inner = expect_with_sorts(inner, Sort::Boolean, sorts)?;
            Some(Term {
                text: format!("(not {inner})"),
                sort: Sort::Boolean,
            })
        }
        Expr::UnaryOp(UnaryOpKind::Neg, inner) => {
            let inner = expect_with_sorts(inner, Sort::Word, sorts)?;
            Some(Term {
                text: format!("(bvneg {inner})"),
                sort: Sort::Word,
            })
        }
        _ => None,
    }
}

/// The SMT symbol for a handle's stored length.
///
/// Keyed on the structural shape of the base, so two spellings of one handle
/// denote one symbol while different handles stay distinct. An unrenderable base
/// yields `None`, leaving the contract unencodable rather than guessing.
fn length_term(base: &Expr, measure: Measure) -> Option<Term> {
    let name = length_symbol_name(base, measure)?;
    Some(Term {
        text: super::symbols::encode(&name),
        sort: Sort::Word,
    })
}

/// Canonical unpaired name of the length symbol for `base`.
///
/// Deliberately the same helper the encoder uses: VC query construction must
/// declare *exactly* the symbols `encode` emits. A separate naming rule here
/// would produce an undeclared SMT constant and turn every length proof into
/// `unknown` rather than a result.
pub(crate) fn length_symbol_name(base: &Expr, measure: Measure) -> Option<String> {
    Some(measure.symbol(&shape_key(base)?))
}

/// A stable structural key for an expression, or `None` when it has no
/// canonical rendering here.
fn shape_key(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Identifier(name) => Some(name.clone()),
        Expr::Field(base, f) => Some(format!("{}.{}", shape_key(base)?, f)),
        Expr::Index(base, idx) => Some(format!("{}[{}]", shape_key(base)?, shape_key(idx)?)),
        _ => None,
    }
}

pub(super) fn expect(expr: &Expr, sort: Sort) -> Option<String> {
    expect_with_sorts(expr, sort, BodySorts::default())
}

/// Expect a term of the given sort using body-local identifier sorts.
pub(super) fn expect_with_sorts(expr: &Expr, sort: Sort, sorts: BodySorts<'_>) -> Option<String> {
    let term = encode_with_sorts(expr, sorts)?;
    (term.sort == sort).then_some(term.text)
}

/// The standalone word AST also models directly tracked fields as words.
/// This rank check does not grant them an SMT encoding or source type admission.
pub(super) fn postcondition_sort_with_sorts(expr: &Expr, sorts: BodySorts<'_>) -> Option<Sort> {
    // A fully-constant subtree has an exact word value, so it sorts as a word
    // even when its surface operator (a shift) has no SMT signature.
    if crate::const_eval::fold_expr(expr).is_some() {
        return Some(Sort::Word);
    }
    match expr {
        Expr::Field(base, _) if matches!(base.as_ref(), Expr::Identifier(_)) => Some(Sort::Word),
        Expr::BinaryOp(op, left, right) => binary_sort(
            *op,
            postcondition_sort_with_sorts(left, sorts)?,
            postcondition_sort_with_sorts(right, sorts)?,
        ),
        Expr::UnaryOp(UnaryOpKind::Not, inner) => {
            (postcondition_sort_with_sorts(inner, sorts)? == Sort::Boolean).then_some(Sort::Boolean)
        }
        Expr::UnaryOp(UnaryOpKind::Neg, inner) => {
            (postcondition_sort_with_sorts(inner, sorts)? == Sort::Word).then_some(Sort::Word)
        }
        other => encode_with_sorts(other, sorts).map(|term| term.sort),
    }
}

fn binary_sort(op: Op, left: Sort, right: Sort) -> Option<Sort> {
    if left != right {
        return None;
    }
    if matches!(op, Op::Eq | Op::Neq) {
        return Some(Sort::Boolean);
    }
    let (_, arguments, result) = signature(op)?;
    (left == arguments).then_some(result)
}

fn binary(op: Op, left: Term, right: Term) -> Option<Term> {
    let sort = binary_sort(op, left.sort, right.sort)?;
    if matches!(op, Op::Eq | Op::Neq) {
        return Some(equality(left, right, op == Op::Neq));
    }
    let (symbol, _, _) = signature(op)?;
    Some(Term {
        text: format!("({symbol} {} {})", left.text, right.text),
        sort,
    })
}

/// Equality supports either sort, while requiring both operands to agree.
fn equality(left: Term, right: Term, negated: bool) -> Term {
    let equal = format!("(= {} {})", left.text, right.text);
    Term {
        text: if negated {
            format!("(not {equal})")
        } else {
            equal
        },
        sort: Sort::Boolean,
    }
}

/// Operator spelling and rank are one table, shared by validation and emission.
fn signature(op: Op) -> Option<(&'static str, Sort, Sort)> {
    use Sort::{Boolean as B, Word as W};
    match op {
        Op::And => Some(("and", B, B)),
        Op::Or => Some(("or", B, B)),
        Op::Lt => Some(("bvslt", W, B)),
        Op::Le => Some(("bvsle", W, B)),
        Op::Gt => Some(("bvsgt", W, B)),
        Op::Ge => Some(("bvsge", W, B)),
        Op::Add => Some(("bvadd", W, W)),
        Op::Sub => Some(("bvsub", W, W)),
        Op::Mul => Some(("bvmul", W, W)),
        Op::Div => Some(("bvsdiv", W, W)),
        Op::Mod => Some(("bvsrem", W, W)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    #[test]
    fn bool_parameters_encode_as_boolean() {
        let params = params(&["flag"]);
        let sorts = BodySorts {
            term: None,
            bool_params: &params,
        };
        let flag = Expr::Identifier("flag".into());
        let term = encode_with_sorts(&flag, sorts).unwrap();
        assert_eq!(term.sort, Sort::Boolean);
        assert!(expect_with_sorts(&flag, Sort::Boolean, sorts).is_some());

        let other = Expr::Identifier("other".into());
        let word = encode_with_sorts(&other, sorts).unwrap();
        assert_eq!(word.sort, Sort::Word);
    }

    #[test]
    fn default_api_keeps_word_model() {
        let flag = Expr::Identifier("flag".into());
        let term = encode(&flag).unwrap();
        assert_eq!(term.sort, Sort::Word);
        assert!(expect(&flag, Sort::Boolean).is_none());
    }

    #[test]
    fn term_overrides_bool_parameter_classification() {
        let params = params(&["term"]);
        let default_term = BodySorts {
            term: None,
            bool_params: &params,
        };
        assert_eq!(default_term.sort("term"), Sort::Word);

        let word_term = BodySorts {
            term: Some(Sort::Word),
            bool_params: &params,
        };
        assert_eq!(word_term.sort("term"), Sort::Word);

        let bool_term = BodySorts {
            term: Some(Sort::Boolean),
            bool_params: &params,
        };
        assert_eq!(bool_term.sort("term"), Sort::Boolean);
    }

    #[test]
    fn postcondition_sort_preserves_field_handling() {
        let params = params(&["flag"]);
        let sorts = BodySorts {
            term: None,
            bool_params: &params,
        };
        let flag = Expr::Identifier("flag".into());
        assert_eq!(
            postcondition_sort_with_sorts(&flag, sorts),
            Some(Sort::Boolean)
        );

        let field = Expr::Field(Box::new(flag), "field".into());
        assert_eq!(
            postcondition_sort_with_sorts(&field, sorts),
            Some(Sort::Word)
        );
    }
}
