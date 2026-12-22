//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//
//! Solve a candidate overwrite iteration using the checked HIR and the
//! declarations already registered for the enclosing reclamation pass.
use super::{
    graph::{Callable, Graph, Node},
    walk,
};
use crate::analysis::reclamation::{
    Constraint, ReclamationPlan,
    overwrite_loop::{self, ITERATION, Observations, Output, Plan, Solved},
};
use crate::ast::{TopLevel, Type};
use crate::hir::{
    expr::{HirExprKind, HirLiteral},
    program::{HirCallable, HirCallableKind, HirProgram},
    stmt::HirStmtKind,
    to_ast,
};
use std::collections::BTreeSet;
use std::sync::Arc;

pub(super) fn analyze(
    program: &HirProgram,
    index: &Graph,
    items: &[TopLevel],
    plan: &ReclamationPlan,
) -> Plan {
    let mut loops = Plan::new();
    if !(plan.entry_region || plan.post_init_entry_region) {
        return loops;
    }
    for owner in program.callables.iter().filter(|c| entry(c)) {
        collect_owner(owner, program, items, index, &mut loops);
    }
    loops
}

fn collect_owner(
    owner: &HirCallable,
    program: &HirProgram,
    items: &[TopLevel],
    index: &Graph,
    loops: &mut Plan,
) {
    let statements = &owner.body.statements;
    let mut pairs = statements
        .windows(2)
        .enumerate()
        .filter(|(_, pair)| {
            matches!(pair[0].kind, HirStmtKind::Let { .. })
                && matches!(pair[1].kind, HirStmtKind::Foreach { .. })
        })
        .peekable();
    if pairs.peek().is_none() {
        return;
    }
    let Some((scope, post)) = witness(owner, program, items) else {
        return;
    };
    for (i, pair) in pairs {
        let Some(output) =
            overwrite_loop::candidate(&scope[i..i + 2], &scope[..i], &scope[i + 2..], &post)
        else {
            continue;
        };
        let HirStmtKind::Foreach { item, body, .. } = &pair[1].kind else {
            continue;
        };
        if independent(index, &output, item, body) {
            loops.insert((owner.name.clone(), i + 1), output);
        }
    }
}

fn entry(c: &HirCallable) -> bool {
    c.kind == HirCallableKind::Transaction
        && c.is_reactive
        && c.owner.is_none()
        && !c.exported
        && c.sync_domains.is_empty()
        && c.contract.as_ref().is_some_and(|contract| {
            matches!(
                contract.pre.kind,
                HirExprKind::Literal(HirLiteral::BeginProgram)
            )
        })
}

// 2026-12-22: discover sites on the checked HIR. Project into the shared
// safety predicate only for actual let/foreach pairs. The LLVM consumer
// still keys by name and position, so demand a unique source witness for
// the whole scope, including the postcondition. Retire on DefId emission.
fn witness(
    owner: &HirCallable,
    program: &HirProgram,
    items: &[TopLevel],
) -> Option<(Vec<crate::ast::Statement>, crate::ast::Expr)> {
    if program
        .callables
        .iter()
        .any(|other| other.name == owner.name && other.owner.is_none() && other.id != owner.id)
    {
        return None;
    }
    let mut matches = items.iter().filter_map(|item| match item {
        TopLevel::Transaction(txn) if txn.name == owner.name => Some(txn),
        _ => None,
    });
    let txn = matches.next()?;
    if matches.next().is_some()
        || !txn.is_reactive
        || txn.contract.pre_condition != crate::ast::Expr::BeginProgram
    {
        return None;
    }
    let body = to_ast::stmt_body(&owner.body.statements)?;
    let post = to_ast::expr(&owner.contract.as_ref()?.post)?;
    if body != txn.body || post != txn.contract.post_condition {
        return None;
    }
    Some((body, post))
}

fn independent(
    index: &Graph,
    out: &Output,
    item: &str,
    body: &[crate::hir::stmt::HirStmt],
) -> bool {
    let crate::ast::Statement::Foreach { body: source, .. } = &out.statement else {
        return false;
    };
    let mut locals = BTreeSet::from([out.receiver.clone(), item.into()]);
    if !overwrite_loop::local_body(source, &mut locals)
        || locals.iter().any(|name| index.globals.contains_key(name))
    {
        return false;
    }
    let mut g = index.clone();
    let receiver = g.root();
    let old = g.root();
    let counter = g.root();
    g.external_storage(counter);
    g.inexact_constants.insert(counter);
    let result = g.node();
    Arc::make_mut(&mut g.callables).insert(
        ITERATION.into(),
        Callable {
            params: vec![receiver, counter],
            result,
        },
    );
    let params = vec![
        (out.receiver.clone(), Type::Custom(out.ty.clone())),
        (item.into(), Type::int()),
    ];
    Arc::make_mut(&mut g.bodies).insert(ITERATION.into(), Arc::new((params, body.to_vec())));
    let seed = g.constraints.len();
    g.constraints
        .push(Constraint::FieldStore(receiver, out.field.clone(), old));
    g.loop_observations = Some(Observations::default());
    walk::build_owner(&mut g, ITERATION);
    let opaque = seed_helper_inputs(&mut g);
    g.solve();
    Solved {
        points: &g.points,
        memory: &g.memory,
        constraints: &g.constraints,
        observations: g.loop_observations.as_ref().unwrap(),
        globals: &g.globals,
        escaped: &g.escaped,
        allocation_owner: &g.allocation_owner,
        built: &g.built,
        unsupported: &g.unsupported,
        unmodeled_helpers: &g.unmodeled_helpers,
    }
    .proves(&opaque, [receiver, old, counter], &out.field, seed)
}

fn seed_helper_inputs(g: &mut Graph) -> BTreeSet<Node> {
    // Closed calls receive only actual argument edges. Implicit ABI helpers
    // have no such mapping and require disjoint external roots instead.
    for param in g
        .callables
        .iter()
        .filter(|(name, _)| name.as_str() != ITERATION)
        .flat_map(|(_, callable)| &callable.params)
    {
        g.points[*param].clear();
    }
    let mut opaque = BTreeSet::new();
    for param in g.loop_observations.as_ref().unwrap().opaque_params.clone() {
        let root = g.root();
        g.external_storage(root);
        g.points[param].insert(root);
        opaque.insert(root);
    }
    opaque
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changed_entry_contract_invalidates_the_overwrite_site() {
        let src = r#"
          obj Cell { payload: Ptr; };
          let shared: Ptr = Malloc#(8);
          defn replace(cell: Cell) -> Int {
              let fresh: Ptr = Malloc#(8); cell.payload = fresh; term 7;
          };
          node entry [beginprogram][true] {
              let c = Cell { payload: shared };
              foreach i in 0..5 { let status = replace(c); };
              endprogram 0;
          };
        "#;
        let tokens = crate::lexer::tokenize(src).unwrap();
        let items = crate::parser::Parser::new(tokens, src)
            .parse_program()
            .unwrap();
        let mut program = crate::hir::lower_program(&items);
        let plan = ReclamationPlan {
            post_init_entry_region: true,
            ..Default::default()
        };
        let sites = |program: &HirProgram| {
            super::super::Registered::new(program, &items, None).overwrite_loops(&plan)
        };
        assert_eq!(sites(&program).len(), 1);
        let mut duplicate = program
            .callables
            .iter()
            .find(|c| c.name == "entry")
            .unwrap()
            .clone();
        duplicate.id = crate::hir::ids::DefId(u32::MAX);
        program.callables.push(duplicate);
        assert!(sites(&program).is_empty());
        program.callables.pop();
        let entry = program
            .callables
            .iter_mut()
            .find(|c| c.name == "entry")
            .unwrap();
        entry.contract.as_mut().unwrap().pre.kind = HirExprKind::Literal(HirLiteral::Bool(true));
        assert!(sites(&program).is_empty());
    }
}
