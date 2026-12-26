//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//
//! Frontend licence analysis for the standalone `parallel` iteration keyword.
//!
//! `parallel` asserts that iteration order is unobservable. The LLVM backend
//! may therefore emit its loop-vectorization/reordering licences, but only
//! when the loop's write surface and callees are actually independent. This
//! pass computes that fact once in the frontend; the LLVM foreach emitter
//! consumes it instead of re-deriving dependencies in codegen.
//!
//! Conservative by construction: every unrecognised write, call, or control
//! flow disables the memory-parallel licence. The numeric `parallel -> approx`
//! licence on a float fold is independent of this proof and is emitted by
//! `FloatLicence` during loop-body emission.

use crate::analysis::accel::ProgramInfo;
use crate::analysis::resource_effects::{ResourceMap, analyze_base_resource_effects};
use crate::ast::visit::{walk_expr, walk_stmts};
use crate::ast::{Expr, Statement, TopLevel};
use crate::intrinsic_signatures::get_intrinsic_signature;
use std::collections::{BTreeSet, HashMap, HashSet};

/// Per-loop facts consumed by the LLVM foreach emitter.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ParallelLoopFacts {
    /// Proven safe to mark state/global memory accesses with one LLVM access
    /// group and attach `llvm.loop.parallel_accesses` to the loop.
    pub memory_parallel: bool,
}

/// Whole-program facts used by the parallel-loop proof. Owned so it can live
/// in `AnalysisResults` and be queried for cloned/specialised loop bodies.
#[derive(Debug, Clone, Default)]
pub struct ParallelLoopEnv {
    pub state_fields: HashSet<String>,
    pub state_arrays: HashSet<String>,
    pub consts: HashMap<String, Expr>,
    pub pure_callees: HashSet<String>,
    pub callee_reads: HashMap<String, BTreeSet<String>>,
}

/// Result of the parallel-loop analysis pass.
#[derive(Debug, Clone, Default)]
pub struct ParallelLoopAnalysis {
    pub env: ParallelLoopEnv,
    /// Keyed by the source `Statement::Foreach` identity. Cloned bodies (e.g.
    /// generic specialisations) fall back to `inspect_loop` with `env`.
    pub by_ast: HashMap<usize, ParallelLoopFacts>,
}

impl ParallelLoopAnalysis {
    pub fn facts_for(&self, stmt: &Statement) -> Option<ParallelLoopFacts> {
        let key = stmt as *const Statement as usize;
        self.by_ast.get(&key).copied()
    }
}

/// Analyze every `parallel` foreach in the program. Returns an empty analysis
/// without walking when no parallel loop is present.
pub fn analyze(items: &[TopLevel]) -> ParallelLoopAnalysis {
    if !items_have_parallel_loop(items) {
        return ParallelLoopAnalysis::default();
    }
    let program = ProgramInfo::build(items);
    let resources = analyze_base_resource_effects(items, &HashSet::new());
    let (bodies, ambiguous) = collect_callable_bodies(items);
    let pure_callees = compute_pure_callees(
        &bodies,
        &ambiguous,
        &program.state_fields,
        &program.array_types,
        &resources,
    );
    let callee_reads = bodies
        .keys()
        .map(|name| (name.clone(), resources.of(name).reads))
        .collect();
    let env = ParallelLoopEnv {
        state_fields: program.state_fields.clone(),
        state_arrays: program.array_types.keys().cloned().collect(),
        consts: program.consts.clone(),
        pure_callees,
        callee_reads,
    };
    let mut by_ast = HashMap::new();
    for item in items {
        visit_item(item, &env, &mut by_ast);
    }
    ParallelLoopAnalysis { env, by_ast }
}

/// Classify one loop. Used by `analyze` and as the fallback for cloned bodies.
pub fn inspect_loop(
    env: &ParallelLoopEnv,
    item: &str,
    list: &Expr,
    body: &[Statement],
) -> ParallelLoopFacts {
    if !is_range(list) || body_has_unsupported_control(body) {
        return ParallelLoopFacts::default();
    }
    let mut writes = Vec::new();
    if !collect_direct_writes(body, env, &mut writes) {
        return ParallelLoopFacts::default();
    }
    if !calls_are_parallel_readonly(body, env) {
        return ParallelLoopFacts::default();
    }
    let written_arrays: HashSet<String> = writes.iter().map(|(array, _)| array.clone()).collect();
    if arrays_have_read_write_overlap(body, &writes, &written_arrays) {
        return ParallelLoopFacts::default();
    }
    if callees_read_written_arrays(body, env, &written_arrays) {
        return ParallelLoopFacts::default();
    }
    if !writes_are_disjoint(env, item, list, body) {
        return ParallelLoopFacts::default();
    }
    ParallelLoopFacts {
        memory_parallel: true,
    }
}

/// True when `name` is an intrinsic that has no externally observable or
/// mutating effect. `Load#` is read-only even though it is an observability
/// root for DCE; the parallel proof has already revoked writes to state.
pub(crate) fn is_parallel_safe_intrinsic(name: &str) -> bool {
    if name.starts_with("Cast.") || name.starts_with("CastFrom.") || name.starts_with("CastTo.") {
        return true;
    }
    if matches!(name, "Load#" | "AtomicLoad#" | "AtomicLoadN#") {
        return true;
    }
    if matches!(
        name,
        "CallPtr#"
            | "TaskCall#"
            | "DlSym#"
            | "SysQuery#"
            | "TimeNow#"
            | "EnvGet#"
            | "Environ#"
            | "Argc#"
            | "Args#"
            | "Resize#"
            | "EnsureCap#"
            | "TrimCap#"
            | "ClearCancel#"
            | "CancelRequested#"
            | "ReadPhysReg#"
            | "WritePhysReg#"
    ) {
        return false;
    }
    get_intrinsic_signature(name).is_some_and(|sig| !sig.observable)
}

fn is_range(list: &Expr) -> bool {
    matches!(list, Expr::Range { .. })
}

fn range_bound(list: &Expr) -> Option<u64> {
    let Expr::Range {
        start,
        end,
        inclusive,
    } = list
    else {
        return None;
    };
    if *inclusive {
        return None;
    }
    let (Expr::Decimal(0), Expr::Decimal(n)) = (start.as_ref(), end.as_ref()) else {
        return None;
    };
    u64::try_from(*n).ok()
}

fn body_has_unsupported_control(body: &[Statement]) -> bool {
    body.iter().any(stmt_has_unsupported_control)
}

fn stmt_has_unsupported_control(stmt: &Statement) -> bool {
    match stmt {
        Statement::Break
        | Statement::Trap
        | Statement::Halt
        | Statement::Yield
        | Statement::EndProgram(_)
        | Statement::Rollback(_)
        | Statement::InlineAsm { .. }
        | Statement::Wait(_)
        | Statement::SyncBlock(_)
        | Statement::Defer(_)
        | Statement::Mutex(_)
        | Statement::TrgBinding { .. }
        | Statement::Open(_, _)
        | Statement::FreeHint(_)
        | Statement::KeepHint(_)
        | Statement::ArrowAssign { .. } => true,
        Statement::Guarded(_, body) | Statement::Block(body) => body_has_unsupported_control(body),
        Statement::Foreach { body, .. } => body_has_unsupported_control(body),
        Statement::Match { arms, .. } => arms
            .iter()
            .any(|arm| body_has_unsupported_control(&arm.body)),
        _ => false,
    }
}

fn collect_direct_writes(
    body: &[Statement],
    env: &ParallelLoopEnv,
    writes: &mut Vec<(String, Expr)>,
) -> bool {
    for stmt in body {
        if !collect_stmt_writes(stmt, env, writes) {
            return false;
        }
    }
    true
}

fn collect_stmt_writes(
    stmt: &Statement,
    env: &ParallelLoopEnv,
    writes: &mut Vec<(String, Expr)>,
) -> bool {
    match stmt {
        Statement::Assign(lhs, _) => collect_assign_write(lhs, env, writes),
        Statement::Guarded(_, body) | Statement::Block(body) => {
            collect_direct_writes(body, env, writes)
        }
        Statement::Foreach { body, .. } => collect_direct_writes(body, env, writes),
        Statement::Match { arms, .. } => arms
            .iter()
            .all(|arm| collect_direct_writes(&arm.body, env, writes)),
        Statement::InlineDefn(defn) => collect_direct_writes(&defn.body, env, writes),
        Statement::ArrowAssign { .. } => false,
        _ => true,
    }
}

fn collect_assign_write(
    lhs: &Expr,
    env: &ParallelLoopEnv,
    writes: &mut Vec<(String, Expr)>,
) -> bool {
    match lhs {
        // A bare identifier write may target an outer local (a loop-carried
        // accumulator) or state scalar. Treat it is unprovable; only direct
        // state-array element stores are admitted.
        Expr::Identifier(_) => false,
        Expr::Index(base, index) => {
            let Expr::Identifier(array) = base.as_ref() else {
                return false;
            };
            if !env.state_arrays.contains(array) {
                return false;
            }
            writes.push((array.clone(), index.as_ref().clone()));
            true
        }
        _ => false,
    }
}

fn calls_are_parallel_readonly(body: &[Statement], env: &ParallelLoopEnv) -> bool {
    let mut ok = true;
    walk_stmts(body, &mut |expr| {
        if !expr_is_parallel_readonly(expr, env) {
            ok = false;
        }
    });
    ok
}

fn expr_is_parallel_readonly(expr: &Expr, env: &ParallelLoopEnv) -> bool {
    match expr {
        Expr::Call(name, _, _) => {
            env.pure_callees.contains(name) || is_parallel_safe_intrinsic(name)
        }
        Expr::Spawn { .. }
        | Expr::MethodCall(..)
        | Expr::PluginIntercept { .. }
        | Expr::Consume(_)
        | Expr::Await(_) => false,
        _ => true,
    }
}

fn arrays_have_read_write_overlap(
    body: &[Statement],
    writes: &[(String, Expr)],
    written_arrays: &HashSet<String>,
) -> bool {
    let mut bad = false;
    walk_stmts(body, &mut |expr| {
        if let Expr::Index(base, index) = expr {
            if let Expr::Identifier(array) = base.as_ref() {
                if written_arrays.contains(array)
                    && !writes.iter().any(|(written, write_index)| {
                        written == array && write_index == index.as_ref()
                    })
                {
                    bad = true;
                }
            }
        }
    });
    bad
}

fn callees_read_written_arrays(
    body: &[Statement],
    env: &ParallelLoopEnv,
    written_arrays: &HashSet<String>,
) -> bool {
    if written_arrays.is_empty() {
        return false;
    }
    let mut bad = false;
    walk_stmts(body, &mut |expr| {
        let Expr::Call(name, _, _) = expr else {
            return;
        };
        if let Some(reads) = env.callee_reads.get(name) {
            if reads.iter().any(|read| written_arrays.contains(read)) {
                bad = true;
            }
        }
    });
    bad
}

fn writes_are_disjoint(env: &ParallelLoopEnv, item: &str, list: &Expr, body: &[Statement]) -> bool {
    let reasons = crate::analysis::gpu_write_proof::prove_write_disjointness(
        crate::analysis::gpu_write_proof::WriteProofRequest {
            body,
            work_var: item,
            bound: range_bound(list),
            consts: &env.consts,
            state_arrays: &env.state_arrays,
            precondition: None,
        },
    );
    reasons.is_empty()
}

fn items_have_parallel_loop(items: &[TopLevel]) -> bool {
    items.iter().any(|item| match item {
        TopLevel::Definition(d) => body_has_parallel_loop(&d.body),
        TopLevel::Transaction(t) => body_has_parallel_loop(&t.body),
        TopLevel::Export(e) => match e.inner.as_ref() {
            TopLevel::Definition(d) => body_has_parallel_loop(&d.body),
            TopLevel::Transaction(t) => body_has_parallel_loop(&t.body),
            _ => false,
        },
        TopLevel::SyncGroup { item, .. } => {
            items_have_parallel_loop(std::slice::from_ref(item.as_ref()))
        }
        TopLevel::Cell(cell) => {
            cell.transactions
                .iter()
                .any(|t| body_has_parallel_loop(&t.body))
                || cell
                    .definitions
                    .iter()
                    .any(|d| body_has_parallel_loop(&d.body))
        }
        TopLevel::Statement(stmt) => body_has_parallel_loop(std::slice::from_ref(stmt.as_ref())),
        _ => false,
    })
}

fn body_has_parallel_loop(body: &[Statement]) -> bool {
    body.iter().any(stmt_has_parallel_loop)
}

fn stmt_has_parallel_loop(stmt: &Statement) -> bool {
    match stmt {
        Statement::Foreach {
            modifiers, body, ..
        } => modifiers.iter().any(|m| m.name == "parallel") || body_has_parallel_loop(body),
        Statement::Guarded(_, body)
        | Statement::Block(body)
        | Statement::SyncBlock(body)
        | Statement::Defer(body)
        | Statement::Mutex(body) => body_has_parallel_loop(body),
        Statement::Match { arms, .. } => arms.iter().any(|arm| body_has_parallel_loop(&arm.body)),
        Statement::InlineDefn(defn) => body_has_parallel_loop(&defn.body),
        _ => false,
    }
}

fn visit_item(item: &TopLevel, env: &ParallelLoopEnv, out: &mut HashMap<usize, ParallelLoopFacts>) {
    match item {
        TopLevel::Definition(d) => visit_body(&d.body, env, out),
        TopLevel::Transaction(t) => visit_body(&t.body, env, out),
        TopLevel::Export(e) => visit_item(e.inner.as_ref(), env, out),
        TopLevel::SyncGroup { item, .. } => visit_item(item.as_ref(), env, out),
        TopLevel::Cell(cell) => {
            for txn in &cell.transactions {
                visit_body(&txn.body, env, out);
            }
            for defn in &cell.definitions {
                visit_body(&defn.body, env, out);
            }
        }
        TopLevel::Statement(stmt) => visit_stmt(stmt, env, out),
        _ => {}
    }
}

fn visit_body(
    body: &[Statement],
    env: &ParallelLoopEnv,
    out: &mut HashMap<usize, ParallelLoopFacts>,
) {
    for stmt in body {
        visit_stmt(stmt, env, out);
    }
}

fn visit_stmt(
    stmt: &Statement,
    env: &ParallelLoopEnv,
    out: &mut HashMap<usize, ParallelLoopFacts>,
) {
    if let Statement::Foreach {
        item,
        list,
        body,
        modifiers,
    } = stmt
    {
        if modifiers.iter().any(|m| m.name == "parallel") {
            let facts = inspect_loop(env, item, list, body);
            out.insert(stmt as *const Statement as usize, facts);
        }
        visit_body(body, env, out);
        return;
    }
    match stmt {
        Statement::Guarded(_, body)
        | Statement::Block(body)
        | Statement::SyncBlock(body)
        | Statement::Defer(body)
        | Statement::Mutex(body) => visit_body(body, env, out),
        Statement::Match { arms, .. } => {
            for arm in arms {
                visit_body(&arm.body, env, out);
            }
        }
        Statement::InlineDefn(defn) => visit_body(&defn.body, env, out),
        _ => {}
    }
}

type BodyMap<'a> = HashMap<String, &'a [Statement]>;

fn collect_callable_bodies(items: &[TopLevel]) -> (BodyMap<'_>, HashSet<String>) {
    let mut bodies = HashMap::new();
    let mut ambiguous = HashSet::new();
    for item in items {
        collect_item_bodies(item, &mut bodies, &mut ambiguous);
    }
    (bodies, ambiguous)
}

fn collect_item_bodies<'a>(
    item: &'a TopLevel,
    bodies: &mut BodyMap<'a>,
    ambiguous: &mut HashSet<String>,
) {
    match item {
        TopLevel::Definition(d) => insert_body(&d.name, &d.body, bodies, ambiguous),
        TopLevel::Transaction(t) => insert_body(&t.name, &t.body, bodies, ambiguous),
        TopLevel::Export(e) => collect_item_bodies(e.inner.as_ref(), bodies, ambiguous),
        TopLevel::SyncGroup { item, .. } => collect_item_bodies(item.as_ref(), bodies, ambiguous),
        TopLevel::Cell(cell) => {
            for txn in &cell.transactions {
                insert_body(&txn.name, &txn.body, bodies, ambiguous);
            }
            for defn in &cell.definitions {
                insert_body(&defn.name, &defn.body, bodies, ambiguous);
            }
        }
        _ => {}
    }
}

fn insert_body<'a>(
    name: &str,
    body: &'a [Statement],
    bodies: &mut BodyMap<'a>,
    ambiguous: &mut HashSet<String>,
) {
    if bodies.contains_key(name) {
        ambiguous.insert(name.to_string());
        return;
    }
    bodies.insert(name.to_string(), body);
}

fn compute_pure_callees(
    bodies: &BodyMap<'_>,
    ambiguous: &HashSet<String>,
    state_fields: &HashSet<String>,
    state_arrays: &HashMap<String, crate::ast::Type>,
    resources: &ResourceMap,
) -> HashSet<String> {
    let array_names: HashSet<String> = state_arrays.keys().cloned().collect();
    let ctx = PurityCtx {
        bodies,
        ambiguous,
        state_fields,
        state_arrays: &array_names,
        resources,
    };
    let mut memo: HashMap<String, bool> = HashMap::new();
    let mut visiting = HashSet::new();
    for name in bodies.keys() {
        callable_is_parallel_readonly(name, &ctx, &mut memo, &mut visiting);
    }
    memo.into_iter()
        .filter_map(|(name, is_pure)| is_pure.then_some(name))
        .collect()
}

struct PurityCtx<'a> {
    bodies: &'a BodyMap<'a>,
    ambiguous: &'a HashSet<String>,
    state_fields: &'a HashSet<String>,
    state_arrays: &'a HashSet<String>,
    resources: &'a ResourceMap,
}

fn callable_is_parallel_readonly(
    name: &str,
    ctx: &PurityCtx<'_>,
    memo: &mut HashMap<String, bool>,
    visiting: &mut HashSet<String>,
) -> bool {
    if let Some(known) = memo.get(name) {
        return *known;
    }
    if ctx.ambiguous.contains(name) || visiting.contains(name) {
        return false;
    }
    visiting.insert(name.to_string());
    let direct = !ctx.resources.of(name).observable
        && body_is_readonly(
            &ctx.bodies[name],
            ctx.state_fields,
            ctx.state_arrays,
            ctx.bodies,
        );
    let pure = direct
        && call_dependencies(&ctx.bodies[name]).iter().all(|dep| {
            !ctx.bodies.contains_key(dep) || callable_is_parallel_readonly(dep, ctx, memo, visiting)
        });
    visiting.remove(name);
    memo.insert(name.to_string(), pure);
    pure
}

fn call_dependencies(body: &[Statement]) -> HashSet<String> {
    let mut deps = HashSet::new();
    walk_stmts(body, &mut |expr| {
        if let Expr::Call(name, _, _) = expr {
            deps.insert(name.clone());
        }
    });
    deps
}

fn body_is_readonly(
    body: &[Statement],
    state_fields: &HashSet<String>,
    state_arrays: &HashSet<String>,
    bodies: &BodyMap<'_>,
) -> bool {
    let mut bad = false;
    walk_stmts(body, &mut |expr| {
        if !callee_expr_readonly(expr, bodies) {
            bad = true;
        }
    });
    if bad {
        return false;
    }
    body.iter()
        .all(|stmt| stmt_is_readonly(stmt, state_fields, state_arrays))
}

fn stmt_is_readonly(
    stmt: &Statement,
    state_fields: &HashSet<String>,
    state_arrays: &HashSet<String>,
) -> bool {
    match stmt {
        Statement::Assign(lhs, _) => !lhs_touches_state(lhs, state_fields, state_arrays),
        Statement::Let { expr, .. } => expr.as_ref().is_none_or(|_| true),
        Statement::Guarded(_, body) | Statement::Block(body) => body
            .iter()
            .all(|s| stmt_is_readonly(s, state_fields, state_arrays)),
        Statement::Foreach { body, .. } => body
            .iter()
            .all(|s| stmt_is_readonly(s, state_fields, state_arrays)),
        Statement::Match { arms, .. } => arms.iter().all(|arm| {
            arm.body
                .iter()
                .all(|s| stmt_is_readonly(s, state_fields, state_arrays))
        }),
        Statement::Term(_)
        | Statement::Tail(_)
        | Statement::Check(_)
        | Statement::Gate(_)
        | Statement::Expression(_)
        | Statement::Expect(_)
        | Statement::Break
        | Statement::MetadataAssignment(_, _) => true,
        _ => false,
    }
}

fn lhs_touches_state(
    lhs: &Expr,
    state_fields: &HashSet<String>,
    state_arrays: &HashSet<String>,
) -> bool {
    match lhs {
        Expr::Identifier(name) => state_fields.contains(name) || state_arrays.contains(name),
        // A callee's indexed/field store may go through a parameter that
        // aliases state; without a whole-call alias proof, treat it as
        // state-touching. Only plain local scalar writes are read-only.
        Expr::Index(..) | Expr::Field(..) | Expr::Deref(_) => true,
        _ => true,
    }
}

fn callee_expr_readonly(expr: &Expr, bodies: &BodyMap<'_>) -> bool {
    match expr {
        Expr::Call(name, _, _) => bodies.contains_key(name) || is_parallel_safe_intrinsic(name),
        Expr::Spawn { .. }
        | Expr::MethodCall(..)
        | Expr::PluginIntercept { .. }
        | Expr::Consume(_)
        | Expr::Await(_) => false,
        _ => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::Parser;

    fn parse(src: &str) -> Vec<TopLevel> {
        let tokens = crate::lexer::tokenize(src).unwrap();
        Parser::new(tokens, src).parse_program().unwrap()
    }

    fn first_parallel_loop(items: &[TopLevel]) -> &Statement {
        fn find<'a>(body: &'a [Statement]) -> Option<&'a Statement> {
            body.iter().find_map(|stmt| match stmt {
                Statement::Foreach { modifiers, .. }
                    if modifiers.iter().any(|m| m.name == "parallel") =>
                {
                    Some(stmt)
                }
                Statement::Guarded(_, body) | Statement::Block(body) => find(body),
                _ => None,
            })
        }
        for item in items {
            let found = match item {
                TopLevel::Transaction(t) => find(&t.body),
                TopLevel::Definition(d) => find(&d.body),
                TopLevel::Statement(s) => find(std::slice::from_ref(s.as_ref())),
                _ => None,
            };
            if let Some(stmt) = found {
                return stmt;
            }
        }
        panic!("no parallel loop in test program");
    }

    #[test]
    fn independent_array_map_is_memory_parallel() {
        let src = r#"
let a: Int[8];
let b: Int[8];
let sum: Int = 0;
node n [true][true] {
    parallel r in 0..8 { b[r] = a[r] + 1; };
    sum = 1;
    term;
};
"#;
        let items = parse(src);
        let analysis = analyze(&items);
        let stmt = first_parallel_loop(&items);
        let facts = analysis.facts_for(stmt).expect("parallel loop facts");
        assert!(facts.memory_parallel, "disjoint map must be licensed");
    }

    #[test]
    fn carried_accumulator_is_not_memory_parallel() {
        let src = r#"
let sum: Int = 0;
node n [true][true] {
    parallel r in 0..8 { sum = sum + r; };
    term;
};
"#;
        let items = parse(src);
        let analysis = analyze(&items);
        let stmt = first_parallel_loop(&items);
        let facts = analysis.facts_for(stmt).unwrap();
        assert!(
            !facts.memory_parallel,
            "a loop-carried scalar must not receive parallel_accesses"
        );
    }

    #[test]
    fn dependency_between_array_read_and_write_is_rejected() {
        let src = r#"
let a: Int[8];
let outb: Int[8];
node n [true][true] {
    parallel r in 0..8 { outb[r] = a[r] + outb[r + 1]; };
    term;
};
"#;
        let items = parse(src);
        let analysis = analyze(&items);
        let stmt = first_parallel_loop(&items);
        let facts = analysis.facts_for(stmt).unwrap();
        assert!(
            !facts.memory_parallel,
            "cross-iteration array read must not be licensed"
        );
    }

    #[test]
    fn pure_callee_is_allowed_but_effectful_callee_is_not() {
        let pure = r#"
let a: Int[8];
let b: Int[8];
let sum: Int = 0;
defn step(x: Int) -> Int { term x + 1; };
node n [true][true] {
    parallel r in 0..8 { b[r] = step(a[r]); };
    sum = 1;
    term;
};
"#;
        let items = parse(pure);
        let analysis = analyze(&items);
        let facts = analysis.facts_for(first_parallel_loop(&items)).unwrap();
        assert!(facts.memory_parallel, "pure read-only callee is allowed");

        let impure = r#"
let a: Int[8];
let b: Int[8];
let sum: Int = 0;
defn touch(x: Int) -> Int { sum = sum + 1; term x; };
node n [true][true] {
    parallel r in 0..8 { b[r] = touch(a[r]); };
    sum = 1;
    term;
};
"#;
        let items = parse(impure);
        let analysis = analyze(&items);
        let facts = analysis.facts_for(first_parallel_loop(&items)).unwrap();
        assert!(
            !facts.memory_parallel,
            "a callee that writes state must revoke the licence"
        );
    }
}
