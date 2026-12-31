// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//! 2026-12-31 (#339): retain only paths independent of unsummarised calls.
//! `Halt` consumes a continuation without emitting a return obligation. This
//! projection is for refutation only: the caller keeps the original skip and
//! rechecks admission before walking it. Never use it to build summaries.
use super::{Expr, HashMap, Statement, Summary, modelled_intrinsic};
use crate::ast::{MatchArm, visit};

pub(super) fn independent_paths(
    body: &[Statement],
    sums: &HashMap<String, Summary>,
) -> Vec<Statement> {
    body.iter().map(|stmt| project(stmt, sums)).collect()
}

fn blocked(expr: &Expr, sums: &HashMap<String, Summary>) -> bool {
    let mut missing = false;
    visit::walk_expr(expr, &mut |node| {
        if let Expr::Call(name, args, _) = node {
            missing |= !modelled_intrinsic(name, args) && !sums.contains_key(name);
        }
    });
    missing
}

fn project(stmt: &Statement, sums: &HashMap<String, Summary>) -> Statement {
    match stmt {
        Statement::Guarded(cond, inner) => {
            if blocked(cond, sums) {
                return Statement::Halt;
            }
            Statement::Guarded(cond.clone(), independent_paths(inner, sums))
        }
        Statement::Expression(Expr::Match(scrutinee, arms)) => {
            if blocked(scrutinee, sums) {
                return Statement::Halt;
            }
            Statement::Expression(Expr::Match(
                scrutinee.clone(),
                arms.iter().map(|arm| project_arm(arm, sums)).collect(),
            ))
        }
        Statement::Assign(_, e)
        | Statement::Let { expr: Some(e), .. }
        | Statement::Term(Some(e))
        | Statement::EndProgram(Some(e))
        | Statement::Tail(e)
        | Statement::Gate(e)
        | Statement::Check(e)
        | Statement::Expression(e)
            if blocked(e, sums) =>
        {
            Statement::Halt
        }
        _ => stmt.clone(),
    }
}

fn project_arm(arm: &MatchArm, sums: &HashMap<String, Summary>) -> MatchArm {
    let mut result = arm.clone();
    if arm.guard.as_ref().is_some_and(|g| blocked(g, sums)) {
        // First match wins. Neither this arm nor any later arm is independent
        // of the unknown guard. Earlier arms still run in their original order.
        result.guard = Some(Expr::Bool(true));
        *result.body = Expr::Block(vec![Statement::Halt]);
    } else if let Expr::Block(body) = arm.body.as_ref() {
        *result.body = Expr::Block(independent_paths(body, sums));
    } else if blocked(&arm.body, sums) {
        *result.body = Expr::Block(vec![Statement::Halt]);
    }
    result
}
