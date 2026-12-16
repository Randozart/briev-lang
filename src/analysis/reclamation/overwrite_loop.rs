// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//! #232: prove an iteration can publish only by replacing one field of a
//! private receiver. The previous field is an independent symbolic input.
//! If its value is read, the next batch could contain a link to the old one.
use super::{AstAnalysis, Callable, Constraint, Graph, Node, ReclamationPlan, walk};
use crate::ast::{Expr, Statement, TopLevel, Type};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, Default)]
pub(super) struct Observations {
    pub(super) opaque_params: BTreeSet<Node>,
    pub(super) reads: Vec<Node>,
    pub(super) non_forwarded: Vec<Node>,
}

#[derive(Clone, Debug)]
pub(crate) struct Output {
    pub receiver: String,
    pub ty: String,
    pub field: String,
    // Check both statements at emission: other reactor lowerings can rewrite
    // the body or move loop bounds before the original receiver is bound.
    pub declaration: Statement,
    pub statement: Statement,
}

pub(crate) type Plan = BTreeMap<(String, usize), Output>;

pub(super) fn analyze(
    items: &[TopLevel],
    analysis: &AstAnalysis<'_>,
    plan: &ReclamationPlan,
) -> Plan {
    let mut loops = Plan::new();
    if !(plan.entry_region || plan.post_init_entry_region) {
        return loops;
    }
    for item in items {
        if let TopLevel::Transaction(txn) = item {
            if txn.is_reactive && txn.contract.pre_condition == Expr::BeginProgram {
                collect_loops(txn, analysis, &mut loops);
            }
        }
    }
    loops
}

fn collect_loops(txn: &crate::ast::Transaction, analysis: &AstAnalysis<'_>, loops: &mut Plan) {
    for (i, pair) in txn.body.windows(2).enumerate() {
        let Some(output) = candidate(
            pair,
            &txn.body[..i],
            &txn.body[i + 2..],
            &txn.contract.post_condition,
        ) else {
            continue;
        };
        if independent(analysis.index(), &output) {
            loops.insert((txn.name.clone(), i + 1), output);
        }
    }
}

fn simple_bound(expr: &Expr, receiver: &str) -> bool {
    match expr {
        Expr::Decimal(_) => true,
        Expr::Identifier(name) => name != receiver,
        _ => false,
    }
}

fn fresh_receiver(stmt: &Statement) -> Option<(&str, &str, &str)> {
    let Statement::Let {
        name,
        names,
        expr:
            Some(Expr::StructLiteral {
                type_name,
                fields,
                specs,
            }),
        modifiers,
        ..
    } = stmt
    else {
        return None;
    };
    let [(field, _)] = fields.as_slice() else {
        return None;
    };
    if names.len() > 1 || !modifiers.is_empty() || !specs.is_empty() {
        return None;
    }
    Some((name, type_name, field))
}

fn candidate(
    pair: &[Statement],
    before: &[Statement],
    after: &[Statement],
    post: &Expr,
) -> Option<Output> {
    let (name, type_name, field) = fresh_receiver(&pair[0])?;
    let Statement::Foreach {
        item, list, body, ..
    } = &pair[1]
    else {
        return None;
    };
    let Expr::Range { start, end, .. } = list.as_ref() else {
        return None;
    };
    if item == name || !simple_bound(start, name) || !simple_bound(end, name) {
        return None;
    }
    let mut locals = BTreeSet::from([item.clone()]);
    if !local_body(body, &mut locals) || locals.contains(name) || !simple_expressions(body) {
        return None;
    }
    // Fresh names cannot shadow a carrier or be observed after the loop. The
    // iteration graph treats every other free identifier as external storage.
    let mut post_visible = true;
    crate::ast::visit::walk_expr(post, &mut |expr| {
        post_visible &= visible_use(expr, name, &locals)
    });
    if !post_visible
        || !surrounding_scope(before, name, &locals)
        || !surrounding_scope(after, name, &locals)
    {
        return None;
    }
    Some(Output {
        receiver: name.to_string(),
        ty: type_name.to_string(),
        field: field.to_string(),
        declaration: pair[0].clone(),
        statement: pair[1].clone(),
    })
}

fn surrounding_scope(stmts: &[Statement], receiver: &str, locals: &BTreeSet<String>) -> bool {
    let mut clear = true;
    crate::ast::visit::walk_stmts(stmts, &mut |expr| {
        clear &= visible_use(expr, receiver, locals)
    });
    clear && visible_bindings(stmts, receiver, locals)
}

fn visible_use(expr: &Expr, receiver: &str, locals: &BTreeSet<String>) -> bool {
    match expr {
        Expr::Identifier(name) => !locals.contains(name),
        Expr::Block(body) => visible_bindings(body, receiver, locals),
        _ => true,
    }
}

fn visible_bindings(stmts: &[Statement], receiver: &str, locals: &BTreeSet<String>) -> bool {
    stmts.iter().all(|stmt| match stmt {
        Statement::Let { name, names, .. } => std::iter::once(name)
            .chain(names)
            .all(|n| n != receiver && !locals.contains(n)),
        Statement::Guarded(_, body) | Statement::Block(body) => {
            visible_bindings(body, receiver, locals)
        }
        Statement::FreeHint(n) | Statement::KeepHint(n) => !locals.contains(n),
        Statement::Expression(_)
        | Statement::EndProgram(_)
        | Statement::Assign(..)
        | Statement::Check(_) => true,
        _ => false,
    })
}

// A statement expression can itself contain a block, break, defer, or local
// binding. Only admit expression forms that cannot bypass the emitted latch.
fn simple_expressions(body: &[Statement]) -> bool {
    let mut simple = true;
    crate::ast::visit::walk_stmts(body, &mut |expr| {
        simple &= matches!(
            expr,
            Expr::Identifier(_)
                | Expr::Call(..)
                | Expr::MethodCall(..)
                | Expr::Field(..)
                | Expr::Index(..)
                | Expr::Decimal(_)
                | Expr::Bool(_)
                | Expr::Quoted(_)
                | Expr::Char(_)
                | Expr::Float(_)
                | Expr::BinaryOp(..)
                | Expr::UnaryOp(..)
                | Expr::Cast(..)
        );
    });
    simple
}

fn local_body(body: &[Statement], names: &mut BTreeSet<String>) -> bool {
    body.iter().all(|s| match s {
        Statement::Let {
            name,
            names: bindings,
            modifiers,
            ..
        } => bindings.len() <= 1 && modifiers.is_empty() && names.insert(name.clone()),
        Statement::Guarded(_, body) => local_body(body, names),
        Statement::Expression(_) | Statement::EndProgram(_) => true,
        _ => false,
    })
}

fn independent(index: &Graph, out: &Output) -> bool {
    let Statement::Foreach { item, body, .. } = &out.statement else {
        return false;
    };
    let mut g = index.clone();
    if g.globals.contains_key(&out.receiver) || g.globals.contains_key(item) {
        return false;
    }
    // A local bearing a module name could obscure a mutation of module state.
    let mut locals = BTreeSet::new();
    local_body(body, &mut locals);
    if locals.iter().any(|n| g.globals.contains_key(n)) {
        return false;
    }
    let receiver = g.root();
    let old = g.root();
    let counter = g.root();
    g.external_storage(counter);
    g.inexact_constants.insert(counter);
    build_body(&mut g, out, item, body, [receiver, old, counter]);
    let opaque = seed_helper_inputs(&mut g);
    g.solve();
    known_effects(&g)
        && write_only(&g, receiver, old, &out.field)
        && isolated_roots(&g, &opaque, receiver, old, counter)
}

const ITERATION: &str = "$overwrite.iteration";

fn build_body(g: &mut Graph, out: &Output, item: &str, body: &[Statement], roots: [Node; 3]) {
    let [receiver, old, counter] = roots;
    let result = g.node();
    let owner = ITERATION;
    g.callables.insert(
        owner.into(),
        Callable {
            params: vec![receiver, counter],
            result,
            ..Default::default()
        },
    );
    g.bodies.insert(
        owner.into(),
        std::sync::Arc::new((
            vec![
                (out.receiver.clone(), Type::Custom(out.ty.clone())),
                (item.to_string(), Type::int()),
            ],
            body.to_vec(),
        )),
    );
    // 2026-12-12: `named_memory` (a per-(root, field) set) is the pre-Stack-A
    // form of the current `memory[root].store_field`. Record the same fact
    // through the constraint that feeds it, so the overwrite-loop pass and the
    // reachability analysis see one mechanism rather than two.
    g.constraints
        .push(Constraint::FieldStore(receiver, out.field.clone(), old));
    g.loop_observations = Some(Observations::default());
    walk::build_owner(g, owner);
}

fn seed_helper_inputs(g: &mut Graph) -> BTreeSet<Node> {
    // Per-callable analysis seeds every formal with an abstract incoming
    // identity. Here the closed call graph has concrete argument edges; a
    // fabricated formal must not make an unknown store address look local.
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

fn write_only(g: &Graph, receiver: Node, old: Node, field: &str) -> bool {
    let observations = g.loop_observations.as_ref().unwrap();
    let has = |node: Node, root: Node| g.points[node].contains(&root);
    if observations.reads.iter().any(|n| has(*n, old))
        || observations.non_forwarded.iter().any(|n| has(*n, receiver))
    {
        return false;
    }
    isolated_field(g, receiver, field)
}

fn isolated_roots(
    g: &Graph,
    opaque: &BTreeSet<Node>,
    receiver: Node,
    old: Node,
    counter: Node,
) -> bool {
    let globals = g.globals.values().flat_map(|n| g.points[*n].iter());
    let escaped = g.reachable(globals.chain(g.escaped.iter().copied()).chain([counter]));
    let local = |n: &Node| {
        *n == old
            || *n == receiver
            || g.allocation_owner
                .get(n)
                .is_some_and(|o| g.built.contains(o))
    };
    // ABI-inserted helpers have no source argument mapping. Give each formal
    // independent external storage and reject publication into a different
    // formal or module root, including publication of newly allocated data.
    escaped.is_disjoint(opaque)
        && !escaped.iter().any(local)
        && opaque.iter().all(|root| {
            g.reachable([*root])
                .iter()
                .all(|n| !local(n) && (n == root || !opaque.contains(n)))
        })
}

fn known_effects(g: &Graph) -> bool {
    g.built.is_disjoint(&g.unsupported)
        && g.built.is_disjoint(&g.unmodeled_helpers)
        && g.constraints.iter().all(|effect| match effect {
            // A raw store to an unknown address, or a call out to the operating
            // system, cannot establish an isolated scratch heap.
            Constraint::Store(base, _)
            | Constraint::FieldStore(base, _, _)
            | Constraint::CopyMemory(_, base) => g.points[*base].len() != 0,
            // A borrowing syscall retains nothing; a conditional one that fails
            // its proof escapes its args, which this pass does not model.
            Constraint::Syscall(..) | Constraint::BorrowingSyscall { .. } => false,
            _ => true,
        })
}

fn isolated_field(g: &Graph, receiver: Node, field: &str) -> bool {
    let aliases = |node: Node| g.points[node].contains(&receiver);
    let mut written = false;
    for constraint in &g.constraints {
        let ok = match constraint {
            Constraint::FieldStore(base, f, v) => {
                if aliases(*base) {
                    if f != field {
                        return false;
                    }
                    written = true;
                }
                !aliases(*v)
            }
            Constraint::FieldLoad(base, f, _) => !aliases(*base) || f == field,
            Constraint::Store(base, v)
            | Constraint::CopyMemory(base, v)
            | Constraint::Bitwise(_, base, v, _) => !aliases(*base) && !aliases(*v),
            Constraint::Load(base, _) | Constraint::EscapeContents(base) => !aliases(*base),
            Constraint::Syscall(n, args) => !aliases(*n) && args.iter().all(|n| !aliases(*n)),
            Constraint::BorrowingSyscall { args, .. } => args.iter().all(|n| !aliases(*n)),
            Constraint::Copy(_, _) | Constraint::InteriorAddress(_, _) => true,
        };
        if !ok {
            return false;
        }
    }
    written
}

#[cfg(test)]
mod tests {
    use super::*;
    fn proven(action: &str, body: &str, after: &str) -> bool {
        let source = format!(
            r#"
            obj Cell {{ payload: Ptr; }};
            let shared: Ptr = Malloc#(8);
            defn replace(cell: Cell) [true][true] -> Int {{
                let fresh: Ptr = Malloc#(8); {action} term 7;
            }};
            node entry [beginprogram][true] {{
                let c = Cell {{ payload: shared }};
                foreach i in 0..5 {{ let status = replace(c); {body} }};
                {after} endprogram 0;
            }};
        "#
        );
        let tokens = crate::lexer::tokenize(&source).unwrap();
        let items = crate::parser::Parser::new(tokens, &source)
            .parse_program()
            .unwrap();
        let plan = ReclamationPlan {
            post_init_entry_region: true,
            ..Default::default()
        };
        let live = Default::default();
        let analysis = AstAnalysis::new(&items, &live, None);
        assert!(
            analysis
                .overwrite_loops(&ReclamationPlan::default())
                .is_empty()
        );
        assert!(analysis.index.get().is_none());
        !analysis.overwrite_loops(&plan).is_empty()
    }

    #[test]
    fn entry_without_a_candidate_skips_the_declaration_index() {
        let live = Default::default();
        let analysis = AstAnalysis::new(&[], &live, None);
        let entry = ReclamationPlan {
            entry_region: true,
            ..Default::default()
        };
        assert!(analysis.overwrite_loops(&entry).is_empty());
        assert!(analysis.index.get().is_none());
    }

    #[test]
    fn one_write_only_field_can_publish_a_fresh_batch() {
        assert!(proven("cell.payload = fresh;", "", ""));
    }

    #[test]
    fn aliases_external_effects_and_side_exits_refuse_the_loop() {
        for (action, body, after) in [
            (
                "let saved = cell.payload; Store#(fresh,saved,8); cell.payload = fresh;",
                "",
                "",
            ),
            ("shared = fresh; cell.payload = fresh;", "", ""),
            ("Free#(cell as Ptr); cell.payload = fresh;", "", ""),
            ("Store#(1234,fresh,8); cell.payload = fresh;", "", ""),
            ("unknown(cell); cell.payload = fresh;", "", ""),
            ("cell.payload = fresh;", "break;", ""),
            ("cell.payload = fresh;", "", "keep status;"),
        ] {
            assert!(!proven(action, body, after), "{action} / {body} / {after}");
        }
    }
}
