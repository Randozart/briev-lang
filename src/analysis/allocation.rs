// ── Alloc# Strategy Selection Analysis ───────────────────────────────────
// 2026-07-18: Pre-codegen DAG-based analysis. Builds a dataflow graph from
// the statement list, then traces forward from each Alloc# to detect escapes.
// Strategy assigned per scope + escape status + size constraints.
//
// Three pillars:
//   1. Draw predictable paths (DAG builder + dataflow edges)
//   2. Fold predictable paths (no-escape → stack/arena/inline)
//   3. Verify DAGs (provenance tracking confirms escape results)
//
// Output: HashMap<analysis_id, AllocStrategy>

use crate::ast::{Definition, Expr, OutputType, Statement, TopLevel, Type};
use crate::backend::llvm::AllocStrategy;
use std::collections::{HashMap, HashSet};

// ── Arena calling context ───────────────────────────────────────────────
//
// 2026-11-10 (plain Alloc#): a non-escaping Alloc# inside a helper called
// from a reactor transaction may use the per-tick arena even though the
// helper itself is not a transaction. Compute the transitive set of
// definitions reachable from any transaction; those definitions default to
// Arena (and are made stateful so the arena in %State is addressable).
fn scalarish_output(d: &Definition) -> bool {
    match &d.output_type {
        None => true,
        Some(OutputType::Single(ty)) => match ty {
            Type::Void | Type::Bits(_) => true,
            Type::Custom(n) => matches!(
                n.as_str(),
                "Int" | "Float" | "Float64" | "Bool" | "Char" | "Void"
            ),
            _ => false,
        },
        Some(_) => false,
    }
}

/// Conservative gate for the tick arena: a leaf helper whose calls are only
/// borrowed intrinsics/Alloc# and which returns a scalar/void. Anything that
/// can route storage through a library/aggregate (read_file's growing String,
/// List growth) stays Malloc until return-alias/destination facts are proven.
fn arena_leaf_safe(d: &Definition) -> bool {
    if !scalarish_output(d) {
        return false;
    }
    let calls = crate::analysis::call_graph::extract_called_functions(&d.body);
    calls
        .iter()
        .all(|c| c == "Alloc#" || is_borrowed_intrinsic(c) || c == "Free#")
        && !crate::analysis::call_graph::body_has_indirect_call(&d.body)
}

fn arena_reachable_defns(items: &[TopLevel]) -> HashSet<String> {
    let mut cg = crate::analysis::call_graph::CallGraph::new();
    cg.build_from_program(items);
    let mut txns: Vec<String> = vec![];
    for item in items {
        if let TopLevel::Transaction(t) = item {
            txns.push(t.name.clone());
        }
    }
    let mut seen: HashSet<String> = HashSet::new();
    let mut stack: Vec<String> = txns;
    while let Some(cur) = stack.pop() {
        if !seen.insert(cur.clone()) {
            continue;
        }
        let callees = cg
            .edges_from(&cur)
            .or_else(|| cg.defn_edges_from(&cur))
            .cloned()
            .unwrap_or_default();
        for c in callees {
            stack.push(c);
        }
    }
    seen.retain(|n| {
        !items
            .iter()
            .any(|i| matches!(i, TopLevel::Transaction(t) if &t.name == n))
    });
    seen
}

// ── Interprocedural parameter-escape summaries ──────────────────────────
//
// 2026-11-10 (memory decisions): the allocation DAG used to see no calls at
// all, so a pointer passed to a helper that stores it into state was still
// classified non-escaping (arena → dangling after the tick). Model calls
// explicitly: a call argument escapes iff the callee's corresponding
// parameter escapes. Summaries are body-derived and iterated to a least
// fixed point over the call graph; unknown/foreign callees stay conservative.
//
// Borrowing intrinsics read/write through the pointer without retaining it.
// Everything else unknown escapes.

#[derive(Clone)]
struct EscapeBody {
    params: Vec<String>,
    body: Vec<Statement>,
}

// ── Escape/free contradiction (W3′, 2026-12-10) ──────────────────────────
//
// The ownership scheduler derives which allocations escape (the DAG below
// records `Return`/`StateWrite`/retaining-call sinks). `Free#` is the disclosed
// escape from that scheduler. Where the hatch CONTRADICTS the derivation the
// program has a use-after-free, and the taxonomy's error arm applies
// (keyword-taxonomy.md §5). Plan: plans/2026-12-10-w3-escape-hatch-veto.md.

/// Why an allocation leaves its scope.
///
/// Only PROOFS are here. `Returned` and `StateWritten` are direct; a call
/// argument is included only when `summarize_retains` proved the callee retains
/// it. `summarize_escapes` cannot answer that question — it marks a position
/// `true` when the callee's RESULT may alias the argument, which is why using it
/// reported `fill_neg` (returns its buffer) and `tty_ioctl` (only writes into it)
/// as defects before the summaries were separated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EscapeKind {
    /// `term x;` / `tail x` — the value is the function's result.
    Returned,
    /// `state.field = x;` — the value outlives the call.
    StateWritten,
    /// Passed at a parameter position the callee PROVABLY retains.
    RetainedByCall(String),
}

impl EscapeKind {
    /// Human phrasing for the diagnostic, so the message states the proof.
    pub fn describe(&self) -> String {
        match self {
            EscapeKind::Returned => "is returned to the caller".to_string(),
            EscapeKind::StateWritten => "is stored into program state".to_string(),
            EscapeKind::RetainedByCall(callee) => {
                format!("is passed to `{callee}`, which retains it")
            }
        }
    }
}

/// An allocation that escapes AND is freed: a use-after-free.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FreeOfEscape {
    /// The function whose body frees an escaped value.
    pub function: String,
    /// The variable the `Free#` names (as the author wrote it).
    pub value: String,
    /// What the DAG proved about that value.
    pub escape: EscapeKind,
}

/// The variable a `Free#` argument names, through transparent wrappers only.
///
/// `Free#(buf as Ptr<Bit<8>>)` frees `buf`. `Free#(buf + 8)` frees a DERIVED
/// pointer rather than the allocation's base, so it is not reported: naming the
/// wrong value in a diagnostic is worse than staying silent.
fn free_target(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Identifier(n) => Some(n.clone()),
        Expr::Cast(i, _) | Expr::AddrOf(i) | Expr::Deref(i) => free_target(i),
        _ => None,
    }
}

fn is_borrowed_intrinsic(name: &str) -> bool {
    matches!(
        name,
        "Load#"
            | "Store#"
            | "Copy#"
            | "Fill#"
            | "Free#"
            | "CopyBytes#"
            | "Sqrt#"
            | "Sin#"
            | "Cos#"
            | "Fabs#"
            | "Ceil#"
            | "Floor#"
            | "Exp#"
            | "Pow#"
            | "Max#"
            | "Min#"
            | "Fma#"
            | "Popcount#"
            | "LeadingZeros#"
            | "TrailingZeros#"
    )
}

fn collect_escape_bodies(items: &[TopLevel]) -> HashMap<String, EscapeBody> {
    let mut out = HashMap::new();
    for item in items {
        match item {
            TopLevel::Definition(d) => {
                out.insert(
                    d.name.clone(),
                    EscapeBody {
                        params: d.parameters.iter().map(|(n, _)| n.clone()).collect(),
                        body: d.body.clone(),
                    },
                );
            }
            TopLevel::Transaction(t) => {
                out.insert(
                    t.name.clone(),
                    EscapeBody {
                        params: t.parameters.iter().map(|(n, _)| n.clone()).collect(),
                        body: t.body.clone(),
                    },
                );
            }
            TopLevel::Export(e) => {
                if let TopLevel::Definition(d) = e.inner.as_ref() {
                    out.insert(
                        d.name.clone(),
                        EscapeBody {
                            params: d.parameters.iter().map(|(n, _)| n.clone()).collect(),
                            body: d.body.clone(),
                        },
                    );
                }
            }
            _ => {}
        }
    }
    out
}

fn state_field_names(items: &[TopLevel]) -> HashSet<String> {
    let mut names = HashSet::new();
    for item in items {
        match item {
            TopLevel::StateDecl(s) => {
                names.insert(s.name.clone());
            }
            TopLevel::Statement(stmt) => {
                if let Statement::Let { name, .. } = stmt.as_ref() {
                    names.insert(name.clone());
                }
            }
            _ => {}
        }
    }
    names
}

fn add_alias(aliases: &mut HashMap<String, HashSet<usize>>, name: &str, bits: HashSet<usize>) {
    aliases.insert(name.to_string(), bits);
}

fn expr_alias_set(
    expr: &Expr,
    aliases: &HashMap<String, HashSet<usize>>,
    summaries: &HashMap<String, Vec<bool>>,
    state_fields: &HashSet<String>,
    escaped: &mut HashSet<usize>,
) -> HashSet<usize> {
    match expr {
        Expr::Identifier(n) => aliases.get(n).cloned().unwrap_or_default(),
        Expr::Cast(e, _)
        | Expr::Deref(e)
        | Expr::AddrOf(e)
        | Expr::Field(e, _)
        | Expr::UnaryOp(_, e) => expr_alias_set(e, aliases, summaries, state_fields, escaped),
        Expr::Index(e, i) => {
            let mut out = expr_alias_set(e, aliases, summaries, state_fields, escaped);
            out.extend(expr_alias_set(i, aliases, summaries, state_fields, escaped));
            out
        }
        Expr::Slice {
            array,
            start,
            end,
            stride,
        } => {
            let mut out = expr_alias_set(array, aliases, summaries, state_fields, escaped);
            for e in [start, end, stride].into_iter().flatten() {
                out.extend(expr_alias_set(e, aliases, summaries, state_fields, escaped));
            }
            out
        }
        Expr::BinaryOp(_, l, r) => {
            // 2026-11-13: keep ALIASING here. Pointer arithmetic (`q = p + 8`)
            // genuinely aliases p — the AST walker has no types to tell it
            // from String concat, and a wrong "non-aliasing" answer would let
            // a returned pointer-derived value be arena-freed
            // (analysis::allocation test pointer_aliases_still_escape...).
            // String helpers no longer need this to be false: freshness is
            // derived from body shape, not from escape summaries.
            let mut out = expr_alias_set(l, aliases, summaries, state_fields, escaped);
            out.extend(expr_alias_set(r, aliases, summaries, state_fields, escaped));
            out
        }
        Expr::Tuple(items) | Expr::List(items) => {
            let mut out = HashSet::new();
            for e in items {
                out.extend(expr_alias_set(e, aliases, summaries, state_fields, escaped));
            }
            out
        }
        Expr::StructLiteral { fields, specs, .. } => {
            let mut out = HashSet::new();
            for (_, e) in fields.iter().chain(specs.iter()) {
                out.extend(expr_alias_set(e, aliases, summaries, state_fields, escaped));
            }
            out
        }
        Expr::Call(name, args, _) => {
            note_call(name, args, aliases, summaries, state_fields, escaped);
            // A call result is not assumed to alias an argument unless the
            // callee returns it; the callee summary marks that argument and
            // the call site already escapes it.
            HashSet::new()
        }
        Expr::MethodCall(recv, _, args, _) => {
            // Unknown member: conservative escape of receiver and args.
            let recv_bits = expr_alias_set(recv, aliases, summaries, state_fields, escaped);
            escaped.extend(recv_bits);
            for a in args {
                let bits = expr_alias_set(a, aliases, summaries, state_fields, escaped);
                escaped.extend(bits);
            }
            HashSet::new()
        }
        Expr::If(cond, then, else_) => {
            let cond_bits = expr_alias_set(cond, aliases, summaries, state_fields, escaped);
            escaped.extend(cond_bits);
            let mut out = expr_alias_set(then, aliases, summaries, state_fields, escaped);
            if let Some(e) = else_ {
                out.extend(expr_alias_set(e, aliases, summaries, state_fields, escaped));
            }
            out
        }
        Expr::Match(scrut, arms) => {
            let scrut_bits = expr_alias_set(scrut, aliases, summaries, state_fields, escaped);
            escaped.extend(scrut_bits);
            let mut out = HashSet::new();
            for arm in arms {
                out.extend(expr_alias_set(
                    &arm.body,
                    aliases,
                    summaries,
                    state_fields,
                    escaped,
                ));
            }
            out
        }
        Expr::Block(stmts) => {
            let mut local = aliases.clone();
            for stmt in stmts {
                stmt_aliases(stmt, &mut local, summaries, state_fields, escaped);
            }
            HashSet::new()
        }
        Expr::Consume(e) | Expr::Await(e) | Expr::Within(e, _) => {
            expr_alias_set(e, aliases, summaries, state_fields, escaped)
        }
        Expr::Spawn { args, .. } => {
            let mut out = HashSet::new();
            for a in args {
                out.extend(expr_alias_set(a, aliases, summaries, state_fields, escaped));
            }
            out
        }
        _ => HashSet::new(),
    }
}

fn note_call(
    name: &str,
    args: &[Expr],
    aliases: &HashMap<String, HashSet<usize>>,
    summaries: &HashMap<String, Vec<bool>>,
    state_fields: &HashSet<String>,
    escaped: &mut HashSet<usize>,
) {
    if name == "Alloc#" || is_borrowed_intrinsic(name) || name == "Free#" {
        return;
    }
    match summaries.get(name) {
        Some(summary) => {
            for (i, arg) in args.iter().enumerate() {
                if summary.get(i).copied().unwrap_or(true) {
                    let bits = expr_alias_set(arg, aliases, summaries, state_fields, escaped);
                    escaped.extend(bits);
                }
            }
        }
        None => {
            // Unknown/foreign/intrinsic: no retention proof.
            for arg in args {
                let bits = expr_alias_set(arg, aliases, summaries, state_fields, escaped);
                escaped.extend(bits);
            }
        }
    }
}

/// Propagate parameter origins through `dest <- value`: inserting a value
/// into a container keeps its origins attached to a local destination, while
/// a state target or an untracked field/index immediately escapes them.
fn record_arrow_assign(
    stmt: &Statement,
    aliases: &mut HashMap<String, HashSet<usize>>,
    summaries: &HashMap<String, Vec<bool>>,
    state_fields: &HashSet<String>,
    escaped: &mut HashSet<usize>,
) {
    let Statement::ArrowAssign { target, value, .. } = stmt else {
        return;
    };
    let bits = expr_alias_set(value, aliases, summaries, state_fields, escaped);
    match target.as_deref() {
        Some(Expr::Identifier(n)) if state_fields.contains(n) => escaped.extend(bits),
        Some(Expr::Identifier(n)) => {
            let mut target_bits = aliases.get(n).cloned().unwrap_or_default();
            target_bits.extend(bits);
            add_alias(aliases, n, target_bits);
        }
        Some(other) => {
            let _ = expr_alias_set(other, aliases, summaries, state_fields, escaped);
            escaped.extend(bits);
        }
        None => escaped.extend(bits),
    }
}

fn stmt_aliases(
    stmt: &Statement,
    aliases: &mut HashMap<String, HashSet<usize>>,
    summaries: &HashMap<String, Vec<bool>>,
    state_fields: &HashSet<String>,
    escaped: &mut HashSet<usize>,
) {
    match stmt {
        Statement::Let {
            name,
            expr: Some(e),
            ..
        } => {
            let bits = expr_alias_set(e, aliases, summaries, state_fields, escaped);
            add_alias(aliases, name, bits);
        }
        Statement::Assign(lhs, rhs) => {
            let bits = expr_alias_set(rhs, aliases, summaries, state_fields, escaped);
            match lhs {
                Expr::Identifier(n) => {
                    if state_fields.contains(n) {
                        escaped.extend(bits);
                    } else {
                        add_alias(aliases, n, bits);
                    }
                }
                _ => escaped.extend(bits),
            }
        }
        Statement::ArrowAssign { .. } => {
            record_arrow_assign(stmt, aliases, summaries, state_fields, escaped);
        }
        Statement::Term(Some(e)) | Statement::EndProgram(Some(e)) | Statement::Tail(e) => {
            let bits = expr_alias_set(e, aliases, summaries, state_fields, escaped);
            escaped.extend(bits);
        }
        Statement::Expression(e) => {
            let _ = expr_alias_set(e, aliases, summaries, state_fields, escaped);
        }
        Statement::Guarded(cond, body) => {
            let _ = expr_alias_set(cond, aliases, summaries, state_fields, escaped);
            // Guards can fire repeatedly: two passes reach the small fixpoint.
            for _ in 0..2 {
                for s in body {
                    stmt_aliases(s, aliases, summaries, state_fields, escaped);
                }
            }
        }
        Statement::Block(body)
        | Statement::Defer(body)
        | Statement::SyncBlock(body)
        | Statement::Mutex(body) => {
            for s in body {
                stmt_aliases(s, aliases, summaries, state_fields, escaped);
            }
        }
        Statement::Foreach { list, body, .. } => {
            let _ = expr_alias_set(list, aliases, summaries, state_fields, escaped);
            // A loop body may run repeatedly; two passes match Guarded's
            // small fixpoint for loop-carried aliases.
            for _ in 0..2 {
                for s in body {
                    stmt_aliases(s, aliases, summaries, state_fields, escaped);
                }
            }
        }
        Statement::Match { expr, arms } => {
            let _ = expr_alias_set(expr, aliases, summaries, state_fields, escaped);
            for arm in arms {
                for s in &arm.body {
                    stmt_aliases(s, aliases, summaries, state_fields, escaped);
                }
            }
        }
        _ => {}
    }
}

/// Public wrapper for the memcheck CLI tier (crate-internal users call the
/// crate-private one directly).
pub fn summarize_escapes_pub(items: &[TopLevel]) -> HashMap<String, Vec<bool>> {
    summarize_escapes(items)
}

pub(crate) fn summarize_escapes(items: &[TopLevel]) -> HashMap<String, Vec<bool>> {
    let bodies = collect_escape_bodies(items);
    let state_fields = state_field_names(items);
    let mut summaries: HashMap<String, Vec<bool>> = bodies
        .iter()
        .map(|(name, b)| (name.clone(), vec![false; b.params.len()]))
        .collect();
    let mut changed = true;
    while changed {
        changed = false;
        for (name, body) in &bodies {
            let mut aliases: HashMap<String, HashSet<usize>> = HashMap::new();
            for (i, param) in body.params.iter().enumerate() {
                let mut bits = HashSet::new();
                bits.insert(i);
                aliases.insert(param.clone(), bits);
            }
            let mut escaped = HashSet::new();
            for stmt in &body.body {
                stmt_aliases(stmt, &mut aliases, &summaries, &state_fields, &mut escaped);
            }
            let mut next = vec![false; body.params.len()];
            for i in escaped {
                if i < next.len() {
                    next[i] = true;
                }
            }
            if summaries.get(name) != Some(&next) {
                summaries.insert(name.clone(), next);
                changed = true;
            }
        }
    }
    summaries
}

// ── Dataflow Graph ──────────────────────────────────────────────────────

type NodeId = usize;

enum DagNode {
    /// Alloc#(size) call with given analysis_id. Result stored in `producer`.
    Alloc { id: usize, producer: String },
    /// Variable assigned from an expression. `producer` gets value from `consumers`.
    Assign {
        target: String,
        source_vars: Vec<String>,
    },
    /// Function call — its arguments are consumed (may escape).
    Call { name: String, arg_vars: Vec<String> },
    /// Return/term — the returned variable escapes.
    Return { var: String },
    /// State field write — the written variable escapes.
    StateWrite { var: String },
}

struct DataflowGraph {
    nodes: Vec<DagNode>,
    /// node_id → set of alloc IDs that reach this node.
    node_reaching_allocs: Vec<HashSet<usize>>,
    /// variable name → node_id that produced it.
    producers: HashMap<String, NodeId>,
    /// variable name → node_ids that consume it.
    consumers: HashMap<String, Vec<NodeId>>,
    /// Alloc node indices for quick iteration.
    alloc_nodes: Vec<NodeId>,
    /// Per alloc_id: the size expression for Inline detection.
    alloc_sizes: HashMap<usize, Expr>,
}

impl DataflowGraph {
    fn new() -> Self {
        DataflowGraph {
            nodes: vec![],
            node_reaching_allocs: vec![],
            producers: HashMap::new(),
            consumers: HashMap::new(),
            alloc_nodes: vec![],
            alloc_sizes: HashMap::new(),
        }
    }

    /// Add a node that produces a result variable (Alloc, Assign).
    fn add_producer(&mut self, node: DagNode, result_var: &str) -> NodeId {
        let id = self.nodes.len();
        // 2026-11-10: link source variables to the producing assignment. The
        // old graph recorded `source_vars` but never added the consumer edge,
        // so an Alloc# result never reached its Return/Call sinks; transaction
        // allocations that escaped through a local stayed classified Arena.
        if let DagNode::Assign { source_vars, .. } = &node {
            for v in source_vars {
                self.consumers.entry(v.clone()).or_default().push(id);
            }
        }
        self.nodes.push(node);
        self.node_reaching_allocs.push(HashSet::new());
        self.producers.insert(result_var.to_string(), id);
        id
    }

    /// Add a node that consumes variables (Call, Return, StateWrite).
    fn add_consumer(&mut self, node: DagNode, input_vars: Vec<String>) -> NodeId {
        let id = self.nodes.len();
        for v in &input_vars {
            self.consumers.entry(v.clone()).or_default().push(id);
        }
        self.nodes.push(node);
        self.node_reaching_allocs.push(HashSet::new());
        id
    }

    /// Mark a variable as consumed (propagates alloc IDs through the graph).
    fn consume_var(&self, var: &str) -> HashSet<usize> {
        let mut ids = HashSet::new();
        // Alloc IDs from the producer
        if let Some(&prod) = self.producers.get(var) {
            ids.extend(&self.node_reaching_allocs[prod]);
        }
        ids
    }
}

// ── Builder ─────────────────────────────────────────────────────────────

struct DagBuilder<'a> {
    graph: DataflowGraph,
    /// Alloc IDs assigned during the walk.
    counter: &'a mut usize,
    /// Output: analysis_id → strategy per scope.
    result: &'a mut HashMap<usize, AllocStrategy>,
    in_txn: bool,
    in_bounded: bool,
    /// 2026-11-03: stamp `analysis_id` onto `Expr::Call(Alloc#, ..)` nodes.
    /// Exactly one pass may do this (the strategy pass whose map codegen reads);
    /// `analyze_arena_need` runs the same walk but must NOT re-stamp, or it
    /// overwrites codegen's ids with a different (per-function) counter and
    /// codegen looks up the wrong strategy.
    stamp_ids: bool,
    /// 2026-07-27: Track whether ANY Alloc# in this function uses Arena strategy.
    /// Set during walk_expr when default_strategy() returns Arena for an Alloc# call.
    /// Used by analyze_arena_need for transitive call-graph propagation.
    needs_arena: bool,
    /// 2026-11-10: per-callee parameter escape summary. A call argument
    /// escapes only at positions the callee can retain/return/store.
    call_escapes: &'a HashMap<String, Vec<bool>>,
    /// True when this defn is reachable from a transaction; non-escaping
    /// allocations may use the tick arena.
    arena_context: bool,
    /// Names of defns in arena context (looked up while walking items).
    arena_context_set: HashSet<String>,
}

impl<'a> DagBuilder<'a> {
    fn new(
        counter: &'a mut usize,
        result: &'a mut HashMap<usize, AllocStrategy>,
        in_txn: bool,
        in_bounded: bool,
        call_escapes: &'a HashMap<String, Vec<bool>>,
        arena_context: bool,
    ) -> Self {
        DagBuilder {
            graph: DataflowGraph::new(),
            counter,
            result,
            in_txn,
            in_bounded,
            stamp_ids: true,
            needs_arena: false,
            call_escapes,
            arena_context,
            arena_context_set: HashSet::new(),
        }
    }

    fn default_strategy(&self) -> AllocStrategy {
        if self.in_txn {
            AllocStrategy::Arena
        } else if self.in_bounded {
            AllocStrategy::Alloca
        } else {
            AllocStrategy::Malloc
        }
    }

    /// 2026-12-04 (#221): resolve an `Alloc#` call's effective strategy from
    /// its explicit second argument, if present, else the scope default.
    ///
    /// `Alloc#(size, Source)` names its allocation source: `Arena` selects the
    /// compiler bump arena; `Malloc`/`Alloca` request a libc/stack source, and
    /// any other identifier names a user function (which `emit_alloc`
    /// bookkeeps as `Malloc`). Only `Arena` may set `needs_arena`. A quoted
    /// config strategy is not statically resolvable here, so it falls back to
    /// the scope default (conservative for the arena).
    fn alloc_strategy_for(&self, args: &[Expr]) -> AllocStrategy {
        match args.get(1) {
            Some(Expr::Identifier(name)) => match name.as_str() {
                "Arena" => AllocStrategy::Arena,
                "Alloca" => AllocStrategy::Alloca,
                _ => AllocStrategy::Malloc,
            },
            _ => self.default_strategy(),
        }
    }

    /// Variables whose allocation the expression's value may alias. An
    /// identifier used only as a non-escaping call argument does not make the
    /// result alias it (`term read_at(p)` returns a scalar; `term pass(p)`
    /// returns p because pass's parameter escapes).
    /// 2026-11-11: use this same relation at assignments and call arguments,
    /// not syntactic identifier collection: `let n = Load#(p); term n` must
    /// agree with `term Load#(p)`. Calls are separately walked for escapes.
    fn return_alias_vars(&self, expr: &Expr) -> Vec<String> {
        match expr {
            Expr::Identifier(n) => vec![n.clone()],
            Expr::Cast(e, _)
            | Expr::Consume(e)
            | Expr::Await(e)
            | Expr::Deref(e)
            | Expr::AddrOf(e)
            | Expr::UnaryOp(_, e)
            | Expr::Field(e, _) => self.return_alias_vars(e),
            Expr::BinaryOp(_, l, r) => {
                // Conservative: pointer arithmetic aliases (see
                // expr_alias_set's 2026-11-13 note).
                let mut out = self.return_alias_vars(l);
                out.extend(self.return_alias_vars(r));
                out
            }
            Expr::Index(e, i) => {
                let mut out = self.return_alias_vars(e);
                out.extend(self.return_alias_vars(i));
                out
            }
            Expr::Tuple(es) | Expr::List(es) => {
                let mut out = vec![];
                for e in es {
                    out.extend(self.return_alias_vars(e));
                }
                out
            }
            Expr::StructLiteral { fields, specs, .. } => {
                let mut out = vec![];
                for (_, e) in fields.iter().chain(specs.iter()) {
                    out.extend(self.return_alias_vars(e));
                }
                out
            }
            Expr::If(cond, then, else_) => {
                let mut out = self.return_alias_vars(cond);
                out.extend(self.return_alias_vars(then));
                if let Some(e) = else_ {
                    out.extend(self.return_alias_vars(e));
                }
                out
            }
            Expr::Match(scrut, arms) => {
                let mut out = self.return_alias_vars(scrut);
                for arm in arms {
                    out.extend(self.return_alias_vars(&arm.body));
                }
                out
            }
            Expr::Call(name, args, _) => {
                if name == "Alloc#" || is_borrowed_intrinsic(name) || name == "Free#" {
                    return vec![];
                }
                let mut out = vec![];
                match self.call_escapes.get(name) {
                    Some(summary) => {
                        for (i, a) in args.iter().enumerate() {
                            if summary.get(i).copied().unwrap_or(true) {
                                out.extend(self.return_alias_vars(a));
                            }
                        }
                    }
                    None => {
                        for a in args {
                            out.extend(self.return_alias_vars(a));
                        }
                    }
                }
                out
            }
            Expr::MethodCall(recv, _, args, _) => {
                let mut out = self.return_alias_vars(recv);
                for a in args {
                    out.extend(self.return_alias_vars(a));
                }
                out
            }
            _ => vec![],
        }
    }

    /// Does this expression contain an `Alloc#`, possibly under a cast or
    /// other transparent wrapper? `let p: Int = Alloc#(n) as Int;` parses as
    /// Cast(Call(Alloc#)), so matching only the top-level Call missed the
    /// producer link entirely.
    fn expr_contains_alloc(expr: &Expr) -> bool {
        match expr {
            Expr::Call(name, _, _) => name == "Alloc#",
            Expr::Cast(e, _)
            | Expr::Consume(e)
            | Expr::Await(e)
            | Expr::Deref(e)
            | Expr::AddrOf(e)
            | Expr::UnaryOp(_, e)
            | Expr::Field(e, _) => Self::expr_contains_alloc(e),
            Expr::BinaryOp(_, l, r) => Self::expr_contains_alloc(l) || Self::expr_contains_alloc(r),
            Expr::Index(e, i) => Self::expr_contains_alloc(e) || Self::expr_contains_alloc(i),
            Expr::Tuple(es) | Expr::List(es) => es.iter().any(Self::expr_contains_alloc),
            Expr::StructLiteral { fields, specs, .. } => fields
                .iter()
                .chain(specs.iter())
                .any(|(_, e)| Self::expr_contains_alloc(e)),
            _ => false,
        }
    }

    /// Follow forward from a node through the consumer graph.
    /// Returns all nodes reachable via variable flow.
    fn forward_nodes(&self, from: NodeId) -> Vec<NodeId> {
        let mut visited = HashSet::new();
        let mut queue = vec![from];
        let mut result = vec![];
        while let Some(nid) = queue.pop() {
            if !visited.insert(nid) {
                continue;
            }
            result.push(nid);
            match &self.graph.nodes[nid] {
                DagNode::Alloc { producer, .. }
                | DagNode::Assign {
                    target: producer, ..
                } => {
                    if let Some(consumers) = self.graph.consumers.get(producer) {
                        for &c in consumers {
                            queue.push(c);
                        }
                    }
                }
                _ => {}
            }
        }
        result
    }

    fn analyze(&mut self, items: &mut [TopLevel]) {
        for item in items.iter_mut() {
            self.graph = DataflowGraph::new();
            match item {
                TopLevel::Transaction(txn) => {
                    self.in_txn = true;
                    self.in_bounded = !matches!(txn.contract.post_condition, Expr::Bool(true));
                    self.walk_stmts(&mut txn.body);
                    self.compute_reaching_allocs();
                }
                TopLevel::Definition(defn) => {
                    // Until return-alias/destination threading is complete, only
                    // scalar/void-returning helpers may use the tick arena.
                    // Aggregate/Result/String returns can carry the allocation
                    // out (read_file's growing buffer), and treating them as
                    // tick-local corrupts live pointers.
                    self.arena_context =
                        self.arena_context_set.contains(&defn.name) && arena_leaf_safe(defn);
                    self.in_txn = self.arena_context;
                    self.in_bounded = false;
                    self.walk_stmts(&mut defn.body);
                    self.compute_reaching_allocs();
                }
                // A node/cell owns transactions and definitions. Its body is
                // a transaction: plain Alloc# there must select the tick arena
                // so the runtime can hand a single arena block to helpers.
                TopLevel::Cell(cell) => {
                    for txn in cell.transactions.iter_mut() {
                        self.graph = DataflowGraph::new();
                        self.arena_context = false;
                        self.in_txn = true;
                        self.in_bounded = !matches!(txn.contract.post_condition, Expr::Bool(true));
                        self.walk_stmts(&mut txn.body);
                        self.compute_reaching_allocs();
                    }
                    for defn in cell.definitions.iter_mut() {
                        self.graph = DataflowGraph::new();
                        self.arena_context =
                            self.arena_context_set.contains(&defn.name) && arena_leaf_safe(defn);
                        self.in_txn = self.arena_context;
                        self.in_bounded = false;
                        self.walk_stmts(&mut defn.body);
                        self.compute_reaching_allocs();
                    }
                }
                _ => {}
            }
        }
    }

    /// After walking all statements for a txn/defn, propagate alloc IDs
    /// forward through the graph and mark escaped allocations.
    fn compute_reaching_allocs(&mut self) {
        // For each alloc node, follow forward to find all reachable nodes
        let alloc_ids: Vec<NodeId> = self.graph.alloc_nodes.clone();
        for &alloc_nid in &alloc_ids {
            let alloc_id = match &self.graph.nodes[alloc_nid] {
                DagNode::Alloc { id, .. } => *id,
                _ => continue,
            };
            let reachable = self.forward_nodes(alloc_nid);
            for &rnid in &reachable {
                self.graph.node_reaching_allocs[rnid].insert(alloc_id);
            }
        }
        // Mark escapes: any node that returns, writes state, or calls with an alloc arg
        for (nid, node) in self.graph.nodes.iter().enumerate() {
            let ids = &self.graph.node_reaching_allocs[nid];
            if ids.is_empty() {
                continue;
            }
            let is_escape = match node {
                DagNode::Return { .. } | DagNode::StateWrite { .. } => true,
                DagNode::Call { arg_vars, .. } => arg_vars
                    .iter()
                    .any(|v| self.graph.producers.contains_key(v)),
                _ => false,
            };
            if is_escape {
                for &id in ids {
                    self.result.insert(id, AllocStrategy::Malloc);
                }
            }
        }
    }

    fn walk_stmts(&mut self, stmts: &mut [Statement]) {
        for stmt in stmts.iter_mut() {
            match stmt {
                Statement::Let {
                    name,
                    expr: Some(e),
                    ..
                } => {
                    self.walk_expr(e);
                    let mut srcs = self.return_alias_vars(e);
                    let is_alloc = Self::expr_contains_alloc(e);
                    if is_alloc {
                        for &nid in &self.graph.alloc_nodes {
                            let DagNode::Alloc { id, producer } = &self.graph.nodes[nid] else {
                                continue;
                            };
                            if self.result.contains_key(id) {
                                srcs.push(producer.clone());
                            }
                        }
                    }
                    let node = DagNode::Assign {
                        target: name.clone(),
                        source_vars: srcs.clone(),
                    };
                    self.graph.add_producer(node, name);
                }
                Statement::Let {
                    name, expr: None, ..
                } => {
                    self.graph.producers.insert(name.clone(), usize::MAX);
                }
                Statement::Assign(lhs, rhs) => {
                    self.walk_expr(rhs);
                    let rhs_vars = self.return_alias_vars(rhs);
                    let lhs_expr: &Expr = lhs;
                    match lhs_expr {
                        Expr::Identifier(name) => {
                            let node = DagNode::Assign {
                                target: name.clone(),
                                source_vars: rhs_vars.clone(),
                            };
                            self.graph.add_producer(node, name);
                        }
                        Expr::Field(_, _) => {
                            // state.field = rhs — rhs variables escape
                            let node = DagNode::StateWrite {
                                var: rhs_vars.first().cloned().unwrap_or_default(),
                            };
                            self.graph.add_consumer(node, rhs_vars);
                        }
                        _ => {}
                    }
                }
                Statement::Term(Some(e)) | Statement::EndProgram(Some(e)) | Statement::Tail(e) => {
                    let vars = self.return_alias_vars(e);
                    self.graph.add_consumer(
                        DagNode::Return {
                            var: vars.first().cloned().unwrap_or_default(),
                        },
                        vars,
                    );
                    self.walk_expr(e);
                }
                Statement::Expression(e) => {
                    self.walk_expr(e);
                }
                Statement::Guarded(cond, body) => {
                    self.walk_expr(cond);
                    self.walk_stmts(body);
                }
                Statement::Block(body) => {
                    self.walk_stmts(body);
                }
                _ => {}
            }
        }
    }

    fn walk_expr(&mut self, expr: &mut Expr) {
        match expr {
            // 2026-09-28 (E3): the `[*]` selector is a leaf — nothing to walk.
            Expr::Wildcard => {}
            Expr::Consume(inner) | Expr::Await(inner) => {
                self.walk_expr(inner);
            }
            Expr::Call(name, args, id) if name == "Alloc#" => {
                let analysis_id = *self.counter;
                *self.counter += 1;
                if self.stamp_ids {
                    *id = Some(analysis_id);
                }
                if let Some(size_expr) = args.first() {
                    self.graph
                        .alloc_sizes
                        .insert(analysis_id, size_expr.clone());
                }
                let producer = format!("%alloc_{}", analysis_id);
                // 2026-12-04 (#221): an explicit source argument overrides the
                // scope default (the same precedence `emit_alloc` uses). Only
                // the `Arena` keyword needs the arena; `Malloc`/`Alloca` — and
                // any custom/config source — must not conservatively enable it,
                // or a program that only asked for libc allocation still got
                // the compiler arena injected.
                let strategy = self.alloc_strategy_for(args);
                if strategy == AllocStrategy::Arena {
                    self.needs_arena = true;
                }
                self.result.insert(analysis_id, strategy);
                let nid = self.graph.add_producer(
                    DagNode::Alloc {
                        id: analysis_id,
                        producer: producer.clone(),
                    },
                    &producer,
                );
                self.graph.alloc_nodes.push(nid);
                for a in args.iter_mut() {
                    self.walk_expr(a);
                }
            }
            // 2026-11-10: model calls explicitly. Only argument positions the
            // callee can retain (escape summary) force Malloc; a read/store
            // helper no longer turns every pointer argument into an escape.
            Expr::Call(name, args, _) => {
                for a in args.iter_mut() {
                    self.walk_expr(a);
                }
                let mut escaped_vars: Vec<String> = vec![];
                if name != "Alloc#" && !is_borrowed_intrinsic(name) && name != "Free#" {
                    match self.call_escapes.get(name) {
                        Some(summary) => {
                            for (i, a) in args.iter().enumerate() {
                                if summary.get(i).copied().unwrap_or(true) {
                                    escaped_vars.extend(self.return_alias_vars(a));
                                }
                            }
                        }
                        None => {
                            for a in args.iter() {
                                escaped_vars.extend(self.return_alias_vars(a));
                            }
                        }
                    }
                }
                if !escaped_vars.is_empty() {
                    let vars = escaped_vars.clone();
                    self.graph.add_consumer(
                        DagNode::Call {
                            name: name.clone(),
                            arg_vars: escaped_vars,
                        },
                        vars,
                    );
                }
            }
            Expr::BinaryOp(_, l, r) => {
                self.walk_expr(l);
                self.walk_expr(r);
            }
            Expr::UnaryOp(_, e) => self.walk_expr(e),
            Expr::Field(e, _) => self.walk_expr(e),
            Expr::Index(e, i) => {
                self.walk_expr(e);
                self.walk_expr(i);
            }
            Expr::Cast(e, _) | Expr::IsType(e, _) | Expr::Deref(e) | Expr::AddrOf(e) => {
                self.walk_expr(e)
            }
            Expr::Tuple(elems) | Expr::List(elems) => {
                for e in elems.iter_mut() {
                    self.walk_expr(e);
                }
            }
            Expr::If(cond, then, else_) => {
                self.walk_expr(cond);
                self.walk_expr(then);
                if let Some(e) = else_ {
                    self.walk_expr(e);
                }
            }
            Expr::Match(expr, arms) => {
                self.walk_expr(expr);
                for arm in arms.iter_mut() {
                    self.walk_expr(&mut arm.body);
                }
            }
            Expr::Block(stmts) => {
                self.walk_stmts(stmts);
            }
            Expr::Quoted(_)
            | Expr::TaggedQuotedLiteral(_, _)
            | Expr::Decimal(_)
            | Expr::TaggedLiteral(_, _)
            | Expr::Char(_)
            | Expr::Bool(_)
            | Expr::BeginProgram
            | Expr::Float(_)
            | Expr::Identifier(_)
            | Expr::Lambda(_, _)
            | Expr::Within(_, _)
            | Expr::DerivationBlock(_)
            | Expr::FormattingAnnotation(_)
            | Expr::StructLiteral { .. } => {}
            Expr::Field(recv, _) | Expr::Reflect(recv, _, _) => {
                self.walk_expr(recv);
            }
            Expr::MethodCall(recv, _, args, _) => {
                self.walk_expr(recv);
                for a in args {
                    self.walk_expr(a);
                }
            }
            Expr::PluginIntercept { args, .. } => {
                for a in args {
                    self.walk_expr(a);
                }
            }
            Expr::Exists(_) => {
                unreachable!("fn? only in stage eval")
            }
            Expr::Slice { .. } => {}
            Expr::Slice { .. } => {}
            Expr::Range { .. } => {}
            Expr::Spawn { args, .. } => {}
            Expr::UnitLiteral { .. } => {}
        }
    }
}

// ── Public Entry Point ──────────────────────────────────────────────────

/// 2026-07-18: Analyze all Alloc# call sites and determine optimal strategies.
/// Strategy selection (post-escape-analysis):
///   No escape, in txn/node → Arena
///   No escape, bounded scope → Alloca
///   Escape detected → Malloc
///
/// 2026-12-04 (#208): the former "No escape, fixed-size ≤8 → Inline" promotion
/// is removed. It emitted the constant `0` on the assumption that a folding
/// pass would rewrite accesses into a parent struct's field offset — no such
/// pass exists, so store/load through the handle segfaulted. A non-escaping
/// ≤8-byte alloc now takes the same Arena/Alloca path as every other size;
/// the Inline variant remains for config/Custom strategies, unreachable from
/// this pass.
pub fn analyze_alloc_strategies(items: &mut [TopLevel]) -> HashMap<usize, AllocStrategy> {
    let summaries = summarize_escapes(items);
    let arena_defns = arena_reachable_defns(items);
    let mut counter = 0usize;
    let mut result = HashMap::new();
    let mut builder = DagBuilder::new(&mut counter, &mut result, false, false, &summaries, false);
    builder.arena_context_set = arena_defns;
    builder.analyze(items);

    result
}

/// 2026-07-27: Compute which transactions/definitions need arena initialization.
/// Uses a per-function DAG walk to detect Arena-strategy Alloc# calls, then
/// propagates results transitively through the call graph via propagate_arena_need.
///
/// Returns a HashSet of function names that require arena init.
///
/// Propagation rule: if function A calls function B, and B needs arena,
/// then A also needs arena. Repeat until fixed point.
pub fn analyze_arena_need(items: &mut [TopLevel]) -> HashSet<String> {
    let mut cg = crate::analysis::call_graph::CallGraph::new();
    cg.build_from_program(items);

    let summaries = summarize_escapes(items);
    let arena_defns = arena_reachable_defns(items);
    let mut direct_needs: HashSet<String> = HashSet::new();
    for item in items.iter_mut() {
        let name = match item {
            TopLevel::Transaction(txn) => Some(txn.name.clone()),
            TopLevel::Definition(defn) => Some(defn.name.clone()),
            _ => None,
        };
        let Some(name) = name else { continue };

        let mut counter = 0usize;
        let mut result_map = HashMap::new();
        let mut builder = DagBuilder::new(
            &mut counter,
            &mut result_map,
            false,
            false,
            &summaries,
            false,
        );
        builder.arena_context_set = arena_defns.clone();
        // 2026-11-03: this pass only needs `needs_arena`; it must not overwrite
        // the ids stamped by analyze_alloc_strategies (codegen reads those).
        builder.stamp_ids = false;
        match item {
            TopLevel::Transaction(txn) => {
                builder.in_txn = true;
                builder.in_bounded = !matches!(txn.contract.post_condition, Expr::Bool(true));
                builder.walk_stmts(&mut txn.body);
            }
            TopLevel::Definition(defn) => {
                builder.arena_context = arena_defns.contains(&defn.name) && arena_leaf_safe(defn);
                builder.in_txn = builder.arena_context;
                builder.in_bounded = false;
                builder.walk_stmts(&mut defn.body);
            }
            TopLevel::Cell(cell) => {
                for txn in cell.transactions.iter_mut() {
                    builder.in_txn = true;
                    builder.in_bounded = !matches!(txn.contract.post_condition, Expr::Bool(true));
                    builder.walk_stmts(&mut txn.body);
                    if builder.needs_arena {
                        direct_needs.insert(txn.name.clone());
                    }
                }
                for defn in cell.definitions.iter_mut() {
                    builder.arena_context =
                        arena_defns.contains(&defn.name) && arena_leaf_safe(defn);
                    builder.in_txn = builder.arena_context;
                    builder.in_bounded = false;
                    builder.walk_stmts(&mut defn.body);
                    if builder.needs_arena {
                        direct_needs.insert(defn.name.clone());
                    }
                }
            }
            _ => {}
        }
        if builder.needs_arena {
            direct_needs.insert(name);
        }
    }

    // Propagate transitively through call graph
    crate::analysis::call_graph::propagate_arena_need(&direct_needs, &cg)
}

#[cfg(all(feature = "kani", feature = "kani_full"))]
mod kani_full_tests {
    use super::*;

    // 2026-11-11: pointer aliases must still force heap lifetime through
    // either local-binding form and either escape sink after scalar reads
    // stop propagating their input buffer's provenance.
    #[kani::proof]
    #[kani::unwind(64)]
    fn pointer_alias_escape_survives_value_flow() {
        let assign: bool = kani::any();
        let call: bool = kani::any();
        let mut counter = 0;
        let mut result = HashMap::new();
        let summaries = HashMap::new();
        let mut builder =
            DagBuilder::new(&mut counter, &mut result, true, false, &summaries, false);
        let binding = |name: &str, expr: Expr| Statement::Let {
            names: vec![],
            name: name.into(),
            ty: None,
            expr: Some(expr),
            modifiers: vec![],
        };
        let source = Expr::Cast(Box::new(Expr::Identifier("p".into())), Type::int());
        let alias = if assign {
            Statement::Assign(Expr::Identifier("q".into()), source)
        } else {
            binding("q", source)
        };
        let sink = if call {
            Statement::Expression(Expr::Call(
                "unknown".into(),
                vec![Expr::Identifier("q".into())],
                None,
            ))
        } else {
            Statement::Term(Some(Expr::Identifier("q".into())))
        };
        let mut body = vec![
            binding(
                "p",
                Expr::Call("Alloc#".into(), vec![Expr::Decimal(64)], None),
            ),
            alias,
            sink,
        ];
        builder.walk_stmts(&mut body);
        builder.compute_reaching_allocs();
        assert_eq!(builder.result.get(&0), Some(&AllocStrategy::Malloc));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ast::*;

    /// Helper: create a minimal defn with one Alloc# call and optional Term.
    fn make_defn(alloc_size: i64, term_var: Option<&str>) -> TopLevel {
        let alloc_expr = Expr::Call("Alloc#".into(), vec![Expr::Decimal(alloc_size)], None);
        let body = if let Some(var) = term_var {
            vec![
                Statement::Let {
                    names: vec![],
                    name: "buf".into(),
                    ty: None,
                    expr: Some(alloc_expr),
                    modifiers: vec![],
                },
                Statement::Term(Some(Expr::Identifier(var.into()))),
            ]
        } else {
            vec![
                Statement::Let {
                    names: vec![],
                    name: "buf".into(),
                    ty: None,
                    expr: Some(alloc_expr),
                    modifiers: vec![],
                },
                Statement::Term(None),
            ]
        };
        TopLevel::Definition(Definition {
            name: "f".into(),
            parameters: vec![],
            output_type: None,
            outputs: vec![],
            type_params: vec![],
            contract: Contract::new(Expr::Bool(true), Expr::Bool(true)),
            body,
            derivation: None,
            metadata: Default::default(),
            modifiers: vec![],
            annotations: vec![],
            variadic_param: None,
            span: None,
            doc: None,
        })
    }

    #[test]
    fn test_empty_items_no_strategies() {
        assert!(analyze_alloc_strategies(&mut []).is_empty());
    }

    /// 2026-12-04 (#208): a non-escaping Alloc# with a literal size ≤8 in a
    /// node body must take the Arena path, not Inline — the removed ≤8→Inline
    /// promotion emitted the constant 0 (null pointer) and segfaulted on the
    /// first Store#/Load#.
    #[test]
    fn small_alloc_in_node_is_arena_not_inline() {
        let src = r#"
node entry [beginprogram][true] { let p: Int = Alloc#(1) as Int; Store#(p, 7, 1); Print#(Load#(p, 1)); endprogram; };
"#;
        assert_eq!(strategies(src), vec![AllocStrategy::Arena]);
    }

    #[test]
    fn test_alloc_id_assigned_in_defn() {
        let mut defn = make_defn(8, None);
        if let TopLevel::Definition(d) = &mut defn {
            if let Statement::Let {
                expr: Some(Expr::Call(_, _, id)),
                ..
            } = &mut d.body[0]
            {
                assert!(id.is_none(), "ID should be None before analysis");
            }
        }
        let result = analyze_alloc_strategies(&mut [defn]);
        assert_eq!(result.len(), 1, "should have one strategy");
    }

    #[test]
    fn test_alloc_escaped_via_term() {
        let defn = make_defn(16, Some("buf"));
        let result = analyze_alloc_strategies(&mut [defn]);
        assert_eq!(result.len(), 1);
        for (_, s) in &result {
            assert_eq!(*s, AllocStrategy::Malloc, "returned via Term → Malloc");
        }
    }

    fn parse_program(src: &str) -> Vec<TopLevel> {
        let tokens = crate::lexer::tokenize(src).unwrap();
        let mut parser = crate::parser::Parser::new(tokens, src);
        parser.parse_program().unwrap()
    }

    fn strategies(src: &str) -> Vec<AllocStrategy> {
        let mut items = parse_program(src);
        let mut out: Vec<AllocStrategy> =
            analyze_alloc_strategies(&mut items).into_values().collect();
        out.sort_by_key(|s| format!("{s:?}"));
        out
    }

    #[test]
    fn non_escaping_helper_keeps_txn_alloc_in_arena() {
        let src = r#"
defn read_at(p: Int) -> Int { term Load#(p, 8); };
txn make(n: Int) [n > 0][n > 0] -> Int {
    let p: Int = Alloc#(n) as Int;
    Store#(p, 42, 8);
    term read_at(p);
};
node entry [beginprogram][true] { Print#(make(16)); endprogram; };
"#;
        assert_eq!(strategies(src), vec![AllocStrategy::Arena]);
    }

    #[test]
    fn helper_alloc_called_from_txn_uses_arena() {
        let src = r#"
defn helper(n: Int) -> Int {
    let p: Int = Alloc#(n) as Int;
    Store#(p, 42, 8);
    term Load#(p, 8);
};
txn make(n: Int) [n > 0][n > 0] -> Int { term helper(n); };
node entry [beginprogram][true] { Print#(make(16)); endprogram; };
"#;
        assert_eq!(strategies(src), vec![AllocStrategy::Arena]);
    }

    #[test]
    fn helper_alloc_called_from_node_uses_arena() {
        let src = r#"
defn helper(n: Int) -> Int {
    let p: Int = Alloc#(n) as Int;
    Store#(p, 42, 8);
    term Load#(p, 8);
};
node entry [beginprogram][true] { Print#(helper(16)); endprogram; };
"#;
        assert_eq!(strategies(src), vec![AllocStrategy::Arena]);
    }

    #[test]
    fn borrowed_read_results_do_not_escape_the_source_allocation() {
        // 2026-11-11: retain the same alias distinction through locals,
        // assignments, and call arguments as through a direct `term`.
        for result in [
            "let value: Int = Load#(p, 8); term value;",
            "let value: Int = 0; value = Load#(p, 8) + 1; term value;",
            "term pass(Load#(p, 8));",
            "let value: Int = read_at(p); term value;",
        ] {
            let src = format!(
                r#"
defn pass(value: Int) -> Int {{ term value; }};
defn read_at(p: Int) -> Int {{ term Load#(p, 8); }};
txn make(n: Int) [n > 0][n > 0] -> Int {{
    let p: Int = Alloc#(n) as Int;
    Store#(p, 42, 8);
    {result}
}};
"#
            );
            assert_eq!(strategies(&src), vec![AllocStrategy::Arena], "{result}");
        }
    }

    #[test]
    fn pointer_aliases_still_escape_through_locals_and_assignments() {
        for result in [
            "let q: Int = p; term q;",
            "let q: Int = 0; q = p + 8; term q;",
            "term pass(p);",
        ] {
            let src = format!(
                r#"
defn pass(value: Int) -> Int {{ term value; }};
txn make(n: Int) [n > 0][n > 0] -> Int {{
    let p: Int = Alloc#(n) as Int;
    {result}
}};
"#
            );
            assert_eq!(strategies(&src), vec![AllocStrategy::Malloc], "{result}");
        }
    }

    #[test]
    fn helper_that_returns_pointer_forces_malloc() {
        let src = r#"
defn pass(p: Int) -> Int { term p; };
txn make(n: Int) [n > 0][n > 0] -> Int {
    let p: Int = Alloc#(n) as Int;
    term pass(p);
};
node entry [beginprogram][true] { Print#(make(16)); endprogram; };
"#;
        assert_eq!(strategies(src), vec![AllocStrategy::Malloc]);
    }

    #[test]
    fn helper_that_stores_into_state_forces_malloc() {
        let src = r#"
let saved: Int = 0;
defn save(p: Int) { saved = p; term; };
txn make(n: Int) [n > 0][n > 0] -> Int {
    let p: Int = Alloc#(n) as Int;
    save(p);
    term 0;
};
node entry [beginprogram][true] { Print#(make(16)); endprogram; };
"#;
        assert_eq!(strategies(src), vec![AllocStrategy::Malloc]);
    }

    #[test]
    fn aliased_pointer_return_forces_malloc() {
        let src = r#"
defn pass(p: Int) -> Int { let q: Int = p; term q; };
txn make(n: Int) [n > 0][n > 0] -> Int {
    let p: Int = Alloc#(n) as Int;
    term pass(p);
};
node entry [beginprogram][true] { Print#(make(16)); endprogram; };
"#;
        assert_eq!(strategies(src), vec![AllocStrategy::Malloc]);
    }

    #[test]
    fn test_alloc_not_escaped_in_defn_is_malloc() {
        // In a defn (no arena, no bounded scope), default is Malloc
        // even without explicit escape. This is the conservative default.
        let defn = make_defn(16, None);
        let result = analyze_alloc_strategies(&mut [defn]);
        assert_eq!(result.len(), 1);
        for (_, s) in &result {
            assert_eq!(*s, AllocStrategy::Malloc, "defn default → Malloc");
        }
    }

    #[test]
    fn arrow_assign_propagates_parameter_origin_to_returned_container() {
        let items = parse_program(
            r#"
defn stash(s: Int) -> List<Int> {
    let xs: List<Int> = [];
    xs <- s;
    term xs;
};
"#,
        );
        let summaries = summarize_escapes(&items);
        assert_eq!(
            summaries.get("stash"),
            Some(&vec![true]),
            "a value inserted into a returned container must escape: {summaries:?}"
        );
    }

    #[test]
    fn foreach_body_contributes_to_escape_summary() {
        let items = parse_program(
            r#"
let sink: List<Int> = [];
defn put(s: Int, xs: List<Int>) -> Int {
    foreach x in xs { sink <- s; };
    term 0;
};
"#,
        );
        let summaries = summarize_escapes(&items);
        assert_eq!(
            summaries.get("put"),
            Some(&vec![true, false]),
            "a state store inside foreach must mark only the stored param: {summaries:?}"
        );
    }
}

#[cfg(test)]
mod arena_reachability_probe {
    use crate::analysis::allocation::{
        AllocStrategy, analyze_alloc_strategies, analyze_arena_need,
    };
    use crate::ast::TopLevel;

    /// Parse a source string into top-level items.
    fn items(src: &str) -> Vec<TopLevel> {
        let tokens = crate::lexer::tokenize(src).unwrap();
        let mut p = crate::parser::Parser::new(tokens, src);
        p.parse_program().unwrap()
    }

    /// 2026-11-16: characterise the "bump arena unreachable" report (BUGS.md).
    ///
    /// Diagnostics only — it prints what the two passes decide for each shape so
    /// the demotion can be located. Kept as `#[ignore]` until the decision
    /// (fix the selection or delete the path) is made.
    #[test]
    #[ignore = "diagnostic: run with --ignored to inspect arena selection"]
    fn probe_arena_selection_shapes() {
        let shapes: [(&str, &str); 4] = [
            (
                "literal size in a node",
                r#"node entry [beginprogram][true] { let p: Int = Alloc#(32) as Int; Store#(p, 7, 8); Print#(Load#(p, 8)); endprogram; };"#,
            ),
            (
                "runtime size, folded store/load",
                r#"node entry [beginprogram][true] { let n: Int = 32; let p: Int = Alloc#(n) as Int; Store#(p, 7, 8); Print#(Load#(p, 8)); endprogram; };"#,
            ),
            (
                "runtime size, pointer escaping to state",
                r#"let sink_ptr: Int = 0;
node entry [beginprogram][true] {
    let n: Int = 32;
    let p: Int = Alloc#(n) as Int;
    Store#(p, 7, 8);
    sink_ptr = p;
    Print#(Load#(p, 8));
    endprogram;
};"#,
            ),
            (
                "helper defn called from a node",
                r#"defn grab(n: Int) -> Int [n > 0][term >= 0] {
    let p: Int = Alloc#(n) as Int;
    Store#(p, 7, 8);
    term Load#(p, 8);
};
node entry [beginprogram][true] { Print#(grab(16)); endprogram; };"#,
            ),
        ];
        for (label, src) in shapes {
            let mut it = items(src);
            let strategies = analyze_alloc_strategies(&mut it);
            let mut arena_need = analyze_arena_need(&mut it);
            let strategies: Vec<String> = strategies.values().map(|s| format!("{s:?}")).collect();
            let mut needed: Vec<String> = arena_need.drain().collect();
            needed.sort();
            let saw_arena = strategies.iter().any(|s| s == "Arena");
            println!(
                "{label}: strategies={strategies:?} needs_arena={needed:?} saw_arena_strategy={saw_arena}"
            );
        }
        let _ = AllocStrategy::Arena;
    }

    /// 2026-12-04 (#221): an explicit `Alloc#(size, Malloc)` must NOT enable the
    /// arena, even inside a node where the scope default is Arena. Before the
    /// fix the walk ignored the source argument and set `needs_arena`, so a
    /// program that only asked for libc allocation still got the compiler arena
    /// (and its `%State` fields) injected.
    #[test]
    fn explicit_malloc_source_does_not_enable_arena() {
        let mut it = items(
            r#"node entry [beginprogram][true] {
                let p: Int = Alloc#(64, Malloc) as Int;
                Store#(p, 7, 8);
                Print#(Load#(p, 8));
                endprogram;
            };"#,
        );
        let needed = analyze_arena_need(&mut it);
        assert!(
            needed.is_empty(),
            "explicit Malloc source enabled the arena: {needed:?}"
        );
    }

    /// The companion: an explicit `Arena` still selects it (the override works
    /// in both directions, not by simply suppressing the arena).
    #[test]
    fn explicit_arena_source_enables_arena() {
        let mut it = items(
            r#"node entry [beginprogram][true] {
                let p: Int = Alloc#(64, Arena) as Int;
                Store#(p, 7, 8);
                Print#(Load#(p, 8));
                endprogram;
            };"#,
        );
        let needed = analyze_arena_need(&mut it);
        assert!(
            needed.contains("entry"),
            "explicit Arena source did not enable the arena: {needed:?}"
        );
    }
}

// ── W3′: the escape hatch must not contradict a derived fact (2026-12-10) ──

/// Every allocation a body frees and then lets escape: a use-after-free.
///
/// W3′ (`plans/2026-12-10-w3-escape-hatch-veto.md`). `Free#` is the disclosed
/// escape from the ownership scheduler; where it contradicts a derived fact the
/// program has a use-after-free and the taxonomy's error arm applies
/// (keyword-taxonomy.md §5).
///
/// **The check is deliberately local: one statement list at a time.** Three
/// false-positive classes surfaced while calibrating it against the stdlib, and
/// all three were flow-insensitivity:
///
/// 1. a callee that RETURNS its argument read as retaining it (`fill_neg`,
///    `tty_ioctl` — the summary cannot yet distinguish return from retention);
/// 2. a call's result assumed to denote its argument (`briev_bits_to_str`
///    copies out, and `int_to_str` correctly frees the scratch afterwards);
/// 3. a free inside one `when` branch paired with a `term` in another
///    (`tty_snapshot` frees on the error path and returns the buffer otherwise).
///
/// Requiring the free and the escape to sit in the SAME list rules out (3);
/// withholding call-derived aliases rules out (1) and (2). Every real site in
/// the stdlib is literally `Free#(buf); term owned;`, so nothing is lost.
pub fn free_of_escaping_allocs(items: &mut [TopLevel]) -> Vec<FreeOfEscape> {
    let state_fields = state_field_names(items);
    let retains = summarize_retains(items);
    let mut hits = Vec::new();
    for item in items.iter() {
        match item {
            TopLevel::Transaction(txn) => {
                scan_list(&txn.name, &txn.body, &state_fields, &retains, &mut hits)
            }
            TopLevel::Definition(defn) => {
                scan_list(&defn.name, &defn.body, &state_fields, &retains, &mut hits)
            }
            TopLevel::Cell(cell) => {
                for txn in &cell.transactions {
                    scan_list(&txn.name, &txn.body, &state_fields, &retains, &mut hits);
                }
                for defn in &cell.definitions {
                    scan_list(&defn.name, &defn.body, &state_fields, &retains, &mut hits);
                }
            }
            _ => {}
        }
    }
    hits
}

thread_local! {
    /// Aliases inherited by a nested list. Replace-based, so `scan_list` clears
    /// it on entry: a list only ever sees its immediate parent's bindings.
    static NESTED_SEED: std::cell::RefCell<HashMap<String, usize>> =
        std::cell::RefCell::new(HashMap::new());
}

/// State of one statement list's scan.
struct ScanState {
    /// value name -> allocation identity, for pure (non-call) assignments.
    alloc_of: HashMap<String, usize>,
    /// values named by a `Free#`, with the allocation they denote.
    freed: Vec<(String, usize)>,
    /// allocations proved RETURNED in this list.
    returned: Vec<usize>,
    /// allocations proved written into program state in this list.
    wrote_state: Vec<usize>,
    /// (allocation, callee) pairs proved retained by a call in this list.
    retained_by: Vec<(usize, String)>,
    next_id: usize,
}

/// Scan one statement list. Never crosses a branch boundary on purpose.
fn scan_list(
    function: &str,
    body: &[Statement],
    state_fields: &std::collections::HashSet<String>,
    retains: &HashMap<String, Vec<bool>>,
    hits: &mut Vec<FreeOfEscape>,
) {
    let mut st = ScanState {
        alloc_of: NESTED_SEED.with(|seed| seed.replace(HashMap::new())),
        freed: Vec::new(),
        returned: Vec::new(),
        wrote_state: Vec::new(),
        retained_by: Vec::new(),
        next_id: 0,
    };
    for stmt in body {
        scan_stmt(stmt, function, state_fields, retains, &mut st, hits);
    }
    emit_hits(function, &st, hits);
}

/// Join this list's frees against its escapes.
///
/// The join happens AFTER the list is walked: within one list the two may
/// appear in either order (`slot = buf; Free#(buf);` is the same defect as
/// `Free#(buf); slot = buf;`). Across lists they are never joined, which is
/// what keeps the check path-local.
fn emit_hits(function: &str, st: &ScanState, hits: &mut Vec<FreeOfEscape>) {
    for (value, id) in &st.freed {
        let escape = if st.wrote_state.contains(id) {
            EscapeKind::StateWritten
        } else if let Some((_, callee)) = st.retained_by.iter().find(|(rid, _)| rid == id) {
            EscapeKind::RetainedByCall(callee.clone())
        } else if st.returned.contains(id) {
            EscapeKind::Returned
        } else {
            continue;
        };
        hits.push(FreeOfEscape {
            function: function.to_string(),
            value: value.clone(),
            escape,
        });
    }
}

/// Classify one statement (kept separate so `scan_list` stays flat).
fn scan_stmt(
    stmt: &Statement,
    function: &str,
    state_fields: &std::collections::HashSet<String>,
    retains: &HashMap<String, Vec<bool>>,
    st: &mut ScanState,
    hits: &mut Vec<FreeOfEscape>,
) {
    note_retaining_calls(stmt, retains, st);
    match stmt {
        Statement::Let {
            name,
            expr: Some(e),
            ..
        } => bind(&mut st.alloc_of, name, e, &mut st.next_id),
        Statement::Assign(lhs, rhs) => scan_assign(lhs, rhs, state_fields, st),
        Statement::Term(Some(e)) | Statement::EndProgram(Some(e)) | Statement::Tail(e) => {
            st.returned.extend(ids_of(e, &st.alloc_of));
        }
        Statement::Expression(Expr::Call(name, args, _)) if name == "Free#" => {
            if let Some(target) = args.first().and_then(free_target) {
                if let Some(id) = st.alloc_of.get(&target).copied() {
                    st.freed.push((target, id));
                }
            }
        }
        // Nested lists are scanned as their own scope: the enclosing aliases are
        // visible (a clone, so bindings cannot leak back out), but the enclosing
        // FREED set is not. That is what keeps the check path-local —
        // `tty_snapshot` frees inside `when rc != 0` and returns `buf` outside
        // it, and the two are never compared.
        Statement::Guarded(_, body)
        | Statement::Block(body)
        | Statement::Defer(body)
        | Statement::SyncBlock(body)
        | Statement::Mutex(body) => scan_nested(function, body, state_fields, retains, st, hits),
        Statement::Foreach { body, .. } => {
            scan_nested(function, body, state_fields, retains, st, hits)
        }
        Statement::Match { arms, .. } => {
            for arm in arms {
                scan_nested(function, &arm.body, state_fields, retains, st, hits);
            }
        }
        _ => {}
    }
}

/// `name = rhs` (a local rebind) versus `state.field = rhs` (an escape).
fn scan_assign(
    lhs: &Expr,
    rhs: &Expr,
    state_fields: &std::collections::HashSet<String>,
    st: &mut ScanState,
) {
    // A top-level `let` field IS the program state, so assigning to it by name
    // escapes exactly like `obj.field = value`.
    let writes_state = match lhs {
        Expr::Field(..) => true,
        Expr::Identifier(name) => state_fields.contains(name),
        _ => false,
    };
    if writes_state {
        st.wrote_state.extend(ids_of(rhs, &st.alloc_of));
        return;
    }
    if let Expr::Identifier(name) = lhs {
        bind(&mut st.alloc_of, name, rhs, &mut st.next_id);
    }
}

/// Scan a nested statement list with the enclosing aliases as a seed.
fn scan_nested(
    function: &str,
    body: &[Statement],
    state_fields: &std::collections::HashSet<String>,
    retains: &HashMap<String, Vec<bool>>,
    st: &ScanState,
    hits: &mut Vec<FreeOfEscape>,
) {
    let saved = NESTED_SEED.with(|seed| seed.replace(st.alloc_of.clone()));
    scan_list(function, body, state_fields, retains, hits);
    NESTED_SEED.with(|seed| {
        seed.replace(saved);
    });
}

/// Record `name` as holding an allocation when `expr` derives from one without
/// passing through a call.
///
/// A call result is not evidence: `summarize_escapes` cannot yet distinguish
/// "returns its argument" from "retains it", so treating `let x = f(p)` as
/// `x == p` reports correct code — `int_to_str` frees a scratch buffer that
/// `briev_bits_to_str` has already copied out of.
fn bind(alloc_of: &mut HashMap<String, usize>, name: &str, expr: &Expr, next_id: &mut usize) {
    if matches!(expr, Expr::Call(..)) {
        alloc_of.remove(name);
        return;
    }
    if let Some(id) = ids_of(expr, alloc_of).into_iter().next() {
        alloc_of.insert(name.to_string(), id);
        return;
    }
    if contains_alloc(expr) {
        *next_id += 1;
        alloc_of.insert(name.to_string(), *next_id);
        return;
    }
    alloc_of.remove(name);
}

/// Allocation identities named by `expr`. A call's ARGUMENTS are not followed:
/// the value is not returned by being passed to a call.
fn ids_of(expr: &Expr, alloc_of: &HashMap<String, usize>) -> Vec<usize> {
    match expr {
        Expr::Identifier(n) => alloc_of.get(n).copied().into_iter().collect(),
        Expr::Cast(e, _)
        | Expr::Consume(e)
        | Expr::Await(e)
        | Expr::Deref(e)
        | Expr::AddrOf(e)
        | Expr::UnaryOp(_, e)
        | Expr::Field(e, _) => ids_of(e, alloc_of),
        Expr::BinaryOp(_, l, r) => {
            let mut out = ids_of(l, alloc_of);
            out.extend(ids_of(r, alloc_of));
            out
        }
        Expr::Index(e, i) => {
            let mut out = ids_of(e, alloc_of);
            out.extend(ids_of(i, alloc_of));
            out
        }
        Expr::Tuple(es) | Expr::List(es) => es.iter().flat_map(|e| ids_of(e, alloc_of)).collect(),
        _ => Vec::new(),
    }
}

/// Does this expression contain `Alloc#`, under transparent wrappers only?
fn contains_alloc(expr: &Expr) -> bool {
    match expr {
        Expr::Call(name, _, _) => name == "Alloc#",
        Expr::Cast(e, _)
        | Expr::Consume(e)
        | Expr::Await(e)
        | Expr::Deref(e)
        | Expr::AddrOf(e)
        | Expr::UnaryOp(_, e)
        | Expr::Field(e, _) => contains_alloc(e),
        Expr::BinaryOp(_, l, r) => contains_alloc(l) || contains_alloc(r),
        Expr::Index(e, i) => contains_alloc(e) || contains_alloc(i),
        Expr::Tuple(es) | Expr::List(es) => es.iter().any(contains_alloc),
        _ => false,
    }
}

// ── Retention proofs (W3′, invariant 2's deferred arm) ──────────────────

/// Per-callee, per-parameter: does the callee PROVABLY retain this argument?
///
/// This is deliberately not `summarize_escapes`. That summary marks a position
/// `true` when the callee's RESULT may alias the argument — a different claim,
/// which is why treating it as retention reported `fill_neg` (returns its buffer)
/// and `tty_ioctl` (only writes into it) as defects.
///
/// The polarity is proof-based, because it feeds a veto: a parameter is retained
/// only when the body PROVES it — a write into program state, or a pass to a
/// callee already proven to retain. A call to an unknown/foreign callee proves
/// nothing and therefore marks nothing.
pub(crate) fn summarize_retains(items: &[TopLevel]) -> HashMap<String, Vec<bool>> {
    let bodies = collect_escape_bodies(items);
    let state_fields = state_field_names(items);
    let mut retains: HashMap<String, Vec<bool>> = bodies
        .iter()
        .map(|(name, body)| (name.clone(), vec![false; body.params.len()]))
        .collect();
    let mut changed = true;
    while changed {
        changed = false;
        for (name, body) in &bodies {
            let next = retains_of_body(body, &retains, &state_fields);
            if retains.get(name) != Some(&next) {
                retains.insert(name.clone(), next);
                changed = true;
            }
        }
    }
    retains
}

/// One body's contribution: which parameters provably reach program state.
fn retains_of_body(
    body: &EscapeBody,
    retains: &HashMap<String, Vec<bool>>,
    state_fields: &HashSet<String>,
) -> Vec<bool> {
    let mut aliases: HashMap<String, HashSet<usize>> = HashMap::new();
    for (i, param) in body.params.iter().enumerate() {
        aliases.insert(param.clone(), HashSet::from([i]));
    }
    let mut retained: HashSet<usize> = HashSet::new();
    retain_stmts(
        &body.body,
        &mut aliases,
        retains,
        state_fields,
        &mut retained,
    );
    let mut next = vec![false; body.params.len()];
    for i in retained {
        if i < next.len() {
            next[i] = true;
        }
    }
    next
}

/// Mirror of `stmt_aliases`, with RETENTION as the only escape sink.
fn retain_stmts(
    stmts: &[Statement],
    aliases: &mut HashMap<String, HashSet<usize>>,
    retains: &HashMap<String, Vec<bool>>,
    state_fields: &HashSet<String>,
    retained: &mut HashSet<usize>,
) {
    for stmt in stmts {
        match stmt {
            Statement::Let {
                name,
                expr: Some(e),
                ..
            } => {
                let bits = retain_of_expr(e, aliases, retains, state_fields, retained);
                aliases.insert(name.clone(), bits);
            }
            Statement::Assign(lhs, rhs) => {
                let bits = retain_of_expr(rhs, aliases, retains, state_fields, retained);
                match lhs {
                    Expr::Identifier(n) if state_fields.contains(n) => {
                        retained.extend(bits);
                    }
                    Expr::Field(..) => retained.extend(bits),
                    Expr::Identifier(n) => {
                        aliases.insert(n.clone(), bits);
                    }
                    _ => {}
                }
            }
            Statement::ArrowAssign { target, value, .. } => {
                let bits = retain_of_expr(value, aliases, retains, state_fields, retained);
                match target.as_deref() {
                    Some(Expr::Identifier(n)) if state_fields.contains(n) => {
                        retained.extend(bits);
                    }
                    Some(Expr::Identifier(n)) => {
                        let mut target_bits = aliases.get(n).cloned().unwrap_or_default();
                        target_bits.extend(bits);
                        aliases.insert(n.clone(), target_bits);
                    }
                    Some(other) => {
                        let _ = retain_of_expr(other, aliases, retains, state_fields, retained);
                        retained.extend(bits);
                    }
                    None => retained.extend(bits),
                }
            }
            Statement::Guarded(cond, body) => {
                let _ = retain_of_expr(cond, aliases, retains, state_fields, retained);
                // Guards can re-fire: two passes reach the small fixpoint.
                for _ in 0..2 {
                    retain_stmts(body, aliases, retains, state_fields, retained);
                }
            }
            Statement::Block(body)
            | Statement::Defer(body)
            | Statement::SyncBlock(body)
            | Statement::Mutex(body) => {
                retain_stmts(body, aliases, retains, state_fields, retained);
            }
            Statement::Foreach { list, body, .. } => {
                let _ = retain_of_expr(list, aliases, retains, state_fields, retained);
                retain_stmts(body, aliases, retains, state_fields, retained);
            }
            Statement::Match { expr, arms } => {
                let _ = retain_of_expr(expr, aliases, retains, state_fields, retained);
                for arm in arms {
                    retain_stmts(&arm.body, aliases, retains, state_fields, retained);
                }
            }
            Statement::Expression(e)
            | Statement::Term(Some(e))
            | Statement::Tail(e)
            | Statement::EndProgram(Some(e)) => {
                // A RETURN is aliasing, not retention, so nothing is marked here;
                // `retain_of_expr` only records call positions proven to retain.
                let _ = retain_of_expr(e, aliases, retains, state_fields, retained);
            }
            _ => {}
        }
    }
}

/// Alias bits of `expr`, recording any argument passed at a PROVEN-retaining
/// parameter position. Unknown callees prove nothing and mark nothing.
fn retain_of_expr(
    expr: &Expr,
    aliases: &HashMap<String, HashSet<usize>>,
    retains: &HashMap<String, Vec<bool>>,
    state_fields: &HashSet<String>,
    retained: &mut HashSet<usize>,
) -> HashSet<usize> {
    match expr {
        Expr::Call(name, args, _) => {
            let Some(summary) = retains.get(name) else {
                return HashSet::new();
            };
            for (i, arg) in args.iter().enumerate() {
                if summary.get(i).copied().unwrap_or(false) {
                    let mut scratch = HashSet::new();
                    let bits = expr_alias_set(arg, aliases, retains, state_fields, &mut scratch);
                    retained.extend(bits.clone());
                    retained.extend(scratch);
                }
            }
            // A call result does not alias its arguments for retention purposes.
            HashSet::new()
        }
        Expr::Identifier(n) => aliases.get(n).cloned().unwrap_or_default(),
        Expr::Cast(e, _)
        | Expr::Deref(e)
        | Expr::AddrOf(e)
        | Expr::Field(e, _)
        | Expr::UnaryOp(_, e)
        | Expr::Consume(e)
        | Expr::Await(e) => retain_of_expr(e, aliases, retains, state_fields, retained),
        Expr::BinaryOp(_, l, r) | Expr::Index(l, r) => {
            let mut out = retain_of_expr(l, aliases, retains, state_fields, retained);
            out.extend(retain_of_expr(r, aliases, retains, state_fields, retained));
            out
        }
        Expr::Tuple(es) | Expr::List(es) => es
            .iter()
            .flat_map(|e| retain_of_expr(e, aliases, retains, state_fields, retained))
            .collect(),
        _ => HashSet::new(),
    }
}

/// Record allocations passed at a PROVEN-retaining parameter position.
///
/// Runs before the statement is classified so the fact exists even when the
/// call is a bare `f(buf);` statement.
fn note_retaining_calls(
    stmt: &Statement,
    retains: &HashMap<String, Vec<bool>>,
    st: &mut ScanState,
) {
    let mut exprs: Vec<&Expr> = Vec::new();
    match stmt {
        Statement::Let { expr: Some(e), .. } => exprs.push(e),
        Statement::Assign(lhs, rhs) => {
            exprs.push(lhs);
            exprs.push(rhs);
        }
        Statement::Expression(e)
        | Statement::Term(Some(e))
        | Statement::Tail(e)
        | Statement::EndProgram(Some(e)) => exprs.push(e),
        _ => {}
    }
    for expr in exprs {
        collect_retaining(expr, retains, st);
    }
}

/// Depth-first search for calls whose callee retains an argument.
fn collect_retaining(expr: &Expr, retains: &HashMap<String, Vec<bool>>, st: &mut ScanState) {
    match expr {
        Expr::Call(name, args, _) => {
            if let Some(summary) = retains.get(name) {
                for (i, arg) in args.iter().enumerate() {
                    if summary.get(i).copied().unwrap_or(false) {
                        for id in ids_of(arg, &st.alloc_of) {
                            st.retained_by.push((id, name.clone()));
                        }
                    }
                }
            }
            for arg in args {
                collect_retaining(arg, retains, st);
            }
        }
        Expr::Cast(e, _)
        | Expr::Deref(e)
        | Expr::AddrOf(e)
        | Expr::Field(e, _)
        | Expr::UnaryOp(_, e)
        | Expr::Consume(e)
        | Expr::Await(e) => collect_retaining(e, retains, st),
        Expr::BinaryOp(_, l, r) | Expr::Index(l, r) => {
            collect_retaining(l, retains, st);
            collect_retaining(r, retains, st);
        }
        Expr::Tuple(es) | Expr::List(es) => {
            for e in es {
                collect_retaining(e, retains, st);
            }
        }
        _ => {}
    }
}
