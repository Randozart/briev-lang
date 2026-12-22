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
    program::{HirCallableKind, HirProgram},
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
    overwrite_loop::select(items, plan, |owner, position, output| {
        let mut candidates = program.callables.iter().filter(|c| {
            c.kind == HirCallableKind::Transaction
                && c.name == owner
                && c.is_reactive
                && c.owner.is_none()
                && !c.exported
                && c.sync_domains.is_empty()
        });
        let Some(callable) = candidates.next() else {
            return false;
        };
        if candidates.next().is_some() {
            return false;
        }
        let statements = &callable.body.statements;
        let Some(pair) = statements.get(position - 1..=position) else {
            return false;
        };
        // 2026-12-22: the backend can rewrite the enclosing loop. Require
        // the same pair here and again at emission, until both consume IDs.
        if to_ast::stmt(&pair[0]).as_ref() != Some(&output.declaration)
            || to_ast::stmt(&pair[1]).as_ref() != Some(&output.statement)
        {
            return false;
        }
        let HirStmtKind::Foreach { item, body, .. } = &pair[1].kind else {
            return false;
        };
        independent(index, output, item, body)
    })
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
