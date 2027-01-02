//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//
//! 2027-01-02 (#349). A tail call inherits the same result predicate only
//! after every base, entry and finite-order step is checked. Replace this
//! restricted rule when checked HIR supplies general recursive group proofs.
use super::*;
use crate::ast::{BinaryOpKind as Op, Definition};
use crate::domain::{ScalarModel, TypeResolver};

const WORD: ScalarModel = ScalarModel::SignedWord { bits: 64 };

pub(super) fn recursive(d: &Definition) -> bool {
    let mut found = false;
    crate::ast::visit::walk_stmts(&d.body, &mut |e| {
        found |= matches!(e, Expr::Call(name, ..) if name == &d.name);
    });
    found
}

fn returned(stmt: &Statement) -> Option<&Expr> {
    match stmt {
        Statement::Term(Some(e)) | Statement::Tail(e) => Some(e),
        _ => None,
    }
}

fn base(stmt: &Statement) -> Option<(&Expr, &Expr)> {
    let Statement::Guarded(test, body) = stmt else {
        return None;
    };
    let [ret] = body.as_slice() else { return None };
    Some((test, returned(ret)?))
}

struct Domain<'a> {
    words: HashSet<&'a str>,
    handles: HashSet<&'a str>,
}

impl<'a> Domain<'a> {
    fn new(d: &'a Definition, resolve: &TypeResolver<'_>) -> Option<Self> {
        let mut words = HashSet::new();
        let mut handles = HashSet::new();
        for (name, ty) in &d.parameters {
            match resolve(ty) {
                WORD => words.insert(name.as_str()),
                ScalarModel::OpaqueHandle => handles.insert(name.as_str()),
                _ => return None,
            };
        }
        (words.len() + handles.len() == d.parameters.len()
            && !words.contains("term")
            && !handles.contains("term"))
        .then_some(Self { words, handles })
    }

    fn pure(&self, e: &Expr) -> bool {
        match e {
            Expr::Identifier(n) => self.words.contains(n.as_str()),
            Expr::Bool(_) | Expr::Decimal(_) => true,
            Expr::Reflect(base, name, _) if name == "Length" => {
                matches!(&**base, Expr::Identifier(n) if self.handles.contains(n.as_str()))
            }
            Expr::BinaryOp(op, l, r)
                if Relation::from_ast(*op).is_some()
                    || matches!(op, Op::Add | Op::Sub | Op::And | Op::Or) =>
            {
                self.pure(l) && self.pure(r)
            }
            Expr::UnaryOp(crate::ast::UnaryOpKind::Neg | crate::ast::UnaryOpKind::Not, inner) => {
                self.pure(inner)
            }
            _ => false,
        }
    }

    fn step(&self, d: &Definition, args: &[Expr]) -> Option<Expr> {
        (args.len() == d.parameters.len()).then_some(())?;
        let mut progress = None;
        for ((name, _), arg) in d.parameters.iter().zip(args) {
            let old = Expr::Identifier(name.clone());
            if arg == &old {
                continue;
            }
            (progress.is_none() && self.words.contains(name.as_str())).then_some(())?;
            let Expr::BinaryOp(op, lhs, rhs) = arg else {
                return None;
            };
            (**lhs == old && matches!(**rhs, Expr::Decimal(n) if n > 0)).then_some(())?;
            let order = match op {
                Op::Add => Op::Gt,
                Op::Sub => Op::Lt,
                _ => return None,
            };
            progress = Some(binop(order, arg.clone(), old));
        }
        progress
    }
}

fn proves(facts: &[Expr], goal: &Expr) -> bool {
    use crate::smt;
    if !facts.iter().chain([goal]).all(smt::supported_boolean) {
        return false;
    }
    matches!(
        smt::prove_smt_formula(&smt::build_vc_query(facts, goal), 1000),
        smt::SmtResult::Unsat
    )
}

fn induct(d: &Definition, domain: &Domain<'_>) -> Option<()> {
    let (tail, bases) = d.body.split_last()?;
    let Expr::Call(name, args, _) = returned(tail)? else {
        return None;
    };
    (name == &d.name && !bases.is_empty()).then_some(())?;
    let progress = domain.step(d, args)?;
    let pre = &d.contract.pre_condition;
    let post = &d.contract.post_condition;
    let result = Domain {
        words: HashSet::from(["term"]),
        handles: HashSet::new(),
    };
    (result.pure(post) && mentions_ident(post, "term") && domain.pure(pre)).then_some(())?;
    let mut facts = vec![pre.clone()];
    for stmt in bases {
        let (guard, value) = base(stmt)?;
        (domain.pure(guard) && domain.pure(value)).then_some(())?;
        facts.push(guard.clone());
        let goal = replace_result(post, std::slice::from_ref(value));
        proves(&facts, &goal).then_some(())?;
        facts.pop();
        facts.push(negate(guard));
    }
    // Only the word changes. Substitution leaves all handle lengths intact.
    let params = d
        .parameters
        .iter()
        .map(|(n, _)| n.clone())
        .collect::<Vec<_>>();
    let next = substitute_params(pre, &params, args);
    proves(&facts, &binop(Op::And, next, progress)).then_some(())
}

// Replay a concrete leading return before looking at an opaque continuation.
// Only literal arithmetic on words is evaluated. Handles are never inspected.
fn condition(e: &Expr) -> Option<bool> {
    match e {
        Expr::Bool(b) => Some(*b),
        Expr::BinaryOp(op, l, r) => {
            Some(Relation::from_ast(*op)?.holds(constant_word(l)?, constant_word(r)?))
        }
        _ => None,
    }
}

fn witness(d: &Definition, domain: &Domain<'_>) -> Option<String> {
    let (guard, value) = base(d.body.first()?)?;
    let pre = &d.contract.pre_condition;
    if ![pre, guard, value].into_iter().all(|e| domain.pure(e)) {
        return None;
    }
    let params = d
        .parameters
        .iter()
        .map(|(n, _)| n.clone())
        .collect::<Vec<_>>();
    // Enumerate the sign boundary of up to six trailing words. Earlier
    // words stay zero. A failed search is never evidence for a proof.
    (0u64..1 << params.len().min(6)).find_map(|mask| {
        let args = params
            .iter()
            .enumerate()
            .map(|(i, n)| {
                if domain.handles.contains(n.as_str()) {
                    Expr::Quoted(vec![])
                } else {
                    let bit = params.len() - 1 - i;
                    Expr::Decimal(-i64::from(bit < 6 && mask & (1 << bit) != 0))
                }
            })
            .collect::<Vec<_>>();
        let apply = |e| substitute_params(e, &params, &args);
        (condition(&apply(pre))? && condition(&apply(guard))?).then_some(())?;
        let term = constant_word(&apply(value))?;
        let post = replace_result(&apply(&d.contract.post_condition), &[Expr::Decimal(term)]);
        let values = args
            .iter()
            .map(|e| match e {
                Expr::Quoted(_) => "\"\"".to_string(),
                _ => e.to_string(),
            })
            .collect::<Vec<_>>()
            .join(", ");
        (!condition(&post)?).then(|| {
            format!(
                "{}({values}) returns term = {term}, which contradicts the contract",
                d.name
            )
        })
    })
}

pub(super) fn check(
    item: &TopLevel,
    resolve: &TypeResolver<'_>,
    checked: Option<ScalarModel>,
) -> Option<VerifiedBody> {
    let TopLevel::Definition(d) = item else {
        return None;
    };
    if d.contract.watchdog.is_some() || d.contract.post_authority || !recursive(d) {
        return None;
    }
    (signature_models(item, resolve).0 == Some(WORD) && checked.is_none_or(|m| m == WORD))
        .then_some(())?;
    let domain = Domain::new(d, resolve)?;
    crate::smt::supported_boolean(&d.contract.post_condition).then_some(())?;
    if let Some(reason) = witness(d, &domain) {
        return Some(VerifiedBody::Violated(reason));
    }
    induct(d, &domain)?;
    Some(VerifiedBody::Proven)
}
