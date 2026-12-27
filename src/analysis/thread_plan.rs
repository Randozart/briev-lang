//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//
//! Thread plan — validate and materialize `on thread <N>` CPU-affinity pins.
//!
//! 2026-11-15 (thread-assignment plan): `on thread <N>` is an **ambiguity
//! keyword** (see `docs/architecture/keyword-taxonomy.md`). It selects WHERE a
//! reactive node fires — never WHETHER two nodes may fire together, which stays
//! `async` / `sync<group>` (Golden Rule 22). Unmarked nodes keep the reactor's
//! own equilibrium scheduling; the default is unchanged.
//!
//! Why a keyword here at all: the compiler cannot rank cores. Cache locality,
//! NUMA distance, and real-time isolation are properties of the deployment, not
//! of the program, so no defensible default exists beyond "let the reactor
//! decide". Declaring the pin is the author's intent, and speed is a
//! consequence, never the argument (the observability razor).
//!
//! This module owns the *soundness* half. Pinned nodes on different workers
//! really do execute at the same time, so the compiler must prove they do not
//! race: the write sets of two different-worker nodes must be disjoint and no
//! worker may read a field another worker writes. Anything less is a data race,
//! which this language refuses rather than tolerates.

// The counsel contract layer: inert identity attributes, checked by counsel-check.
use crate::analysis::resource_effects::{
    AccessOverlap, AccessRegion, ResourceEffects, ResourceMap,
};
use crate::ast::{Annotation, BinaryOpKind, Expr, Statement, TopLevel, UnaryOpKind};
use crate::proof_engine::{check_satisfiable, split_and};
use counsel::post;
use std::collections::{BTreeMap, BTreeSet};

/// The most workers a single program may pin. Keeps the emission bounded (a
/// per-worker reactor function and a runtime thread per worker) and far above
/// any real deployment's core count.
pub const MAX_THREADS: u32 = 63;

/// One callable's declared pin.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThreadPin {
    /// `on thread N` — the callable fires on worker N.
    Index(u32),
    /// `on thread any` — the author stated the reactor may choose. Recorded so
    /// the analysis can tell an explicit statement from silence.
    Any,
}

/// The frontend-computed thread plan. Empty (`worker_count == 0`) means the
/// program declared no pins and the reactor's single-threaded dispatch is used
/// unchanged.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ThreadPlan {
    /// Callable name → pinned worker index, for `Index` pins only. Emitted in
    /// name order so `.ll` output is deterministic.
    pub assignments: BTreeMap<String, u32>,
    /// Worker index → callable names on that worker, in name order.
    pub workers: BTreeMap<u32, Vec<String>>,
    /// Workers the program needs (`max(index) + 1`); 0 when nothing is pinned.
    pub worker_count: u32,
    /// Callables that wrote `on thread any` explicitly, in name order.
    pub explicit_any: Vec<String>,
    /// Guard indices for a native dispatch that samples before releasing workers.
    pub ordered_guards: BTreeMap<String, usize>,
}

impl ThreadPlan {
    /// Does any callable declare a pin? False → the backend emits the ordinary
    /// single-worker reactor.
    pub fn is_pinned(&self) -> bool {
        !self.assignments.is_empty()
    }

    /// The worker a callable fires on, `None` when it is unpinned.
    pub fn worker_of(&self, name: &str) -> Option<u32> {
        self.assignments.get(name).copied()
    }

    /// Resolve placement for native dispatch, including nodes with no fixed pin.
    pub fn effective_worker_of(&self, name: &str) -> u32 {
        self.worker_of(name).unwrap_or(0)
    }
}

/// The gate's verdict: the plan plus the diagnostics that justify it.
#[derive(Debug, Clone, Default)]
pub struct ThreadGate {
    pub plan: ThreadPlan,
    /// Soundness failures — the program is refused.
    pub errors: Vec<String>,
    /// Advisory findings — accepted, disclosed.
    pub warnings: Vec<String>,
}

/// One reactive callable and the worker that fires it.
struct WorkerNode<'a> {
    name: &'a str,
    pre: &'a Expr,
    is_async: bool,
    pin: u32,
}

/// Run the thread gate over a program. Returns the plan and its diagnostics.
///
/// `resources` is the interprocedural effect summary
/// (`analysis::resource_effects`): the gate reasons about what a node does
/// *through its callees*, not just what its own body spells out. Without it a
/// node that prints via a helper would look independent of another printing
/// node, because `stdout_fill` lives inside the stdlib print lane.
pub fn run_thread_gate(items: &[TopLevel], resources: &ResourceMap) -> ThreadGate {
    run_thread_gate_with(items, || resources)
}

/// Build effects after placement establishes a cross-worker pair. The supplier
/// must summarize the same items and include transitive effects and arena use.
pub fn run_thread_gate_with<R: std::borrow::Borrow<ResourceMap>>(
    items: &[TopLevel],
    build_resources: impl FnOnce() -> R,
) -> ThreadGate {
    let mut gate = ThreadGate::default();
    let mut pinned = Vec::new();
    let mut any_declared: Vec<String> = Vec::new();
    let txns: Vec<_> = items.iter().filter_map(thread_transaction).collect();
    for txn in &txns {
        record_pin(txn, &mut pinned, &mut any_declared, &mut gate);
    }
    finish_plan(&mut gate, pinned, any_declared);
    if gate.plan.worker_count > 1 {
        // 2026-12-16 (#270): default and explicit-any nodes run on worker
        // zero. Use the same placement as emission so removing a pin
        // cannot hide a live-state race.
        let nodes: Vec<_> = txns
            .into_iter()
            .filter(|txn| txn.is_reactive)
            .map(|txn| WorkerNode {
                name: &txn.name,
                pre: &txn.contract.pre_condition,
                is_async: txn.is_async,
                pin: gate.plan.effective_worker_of(&txn.name),
            })
            .collect();
        // The worker count is the largest pin plus one. AssemBLOCK and
        // sparse placements can leave the dispatch check with no pairs.
        if nodes
            .first()
            .is_some_and(|first| nodes.iter().any(|node| node.pin != first.pin))
        {
            check_dispatch(&mut gate, &nodes, items, build_resources().borrow());
        }
    }
    gate
}

fn check_dispatch(
    gate: &mut ThreadGate,
    nodes: &[WorkerNode<'_>],
    items: &[TopLevel],
    resources: &ResourceMap,
) {
    let ordinary = guard_inputs(items, false);
    let stable = stable_guard_inputs(items, resources, ordinary.clone());
    let live_errors = conflicting_pairs(nodes, resources, &stable, false);
    if live_errors.is_empty() {
        return;
    }

    // 2026-12-16 (#270): a mutable guard fact licenses exclusivity only
    // when every worker dispatches from the same pre-release evaluation.
    let sampled = guard_inputs(items, true);
    if !ordered_guards_supported(items)
        || !nodes
            .iter()
            .all(|node| stable_guard_fact(node.pre, &sampled))
    {
        gate.errors.extend(live_errors);
        return;
    }
    let ordered_errors = conflicting_pairs(nodes, resources, &sampled, true);
    if !ordered_errors.is_empty() {
        gate.errors.extend(ordered_errors);
        return;
    }
    if let Some(error) = local_guard_conflict(nodes, resources, &sampled) {
        gate.errors.push(error);
        return;
    }
    gate.plan.ordered_guards = nodes
        .iter()
        .filter(|node| !matches!(node.pre, Expr::Bool(true)))
        .enumerate()
        .map(|(index, node)| (node.name.to_owned(), index))
        .collect();
}

fn ordered_guards_supported(items: &[TopLevel]) -> bool {
    !items.iter().any(|item| match item {
        TopLevel::Trigger(_)
        | TopLevel::TriggerBinding { .. }
        | TopLevel::IsrHandler(_)
        | TopLevel::SyncGroup { .. } => true,
        _ => thread_transaction(item).is_some_and(|txn| {
            txn.is_reactive
                && (txn.contract.watchdog.is_some()
                    || txn
                        .modifiers
                        .iter()
                        .any(|modifier| modifier.name == "accel"))
        }),
    })
}

/// A later body may depend on the value that made its guard true. Guard
/// sampling alone cannot preserve that value across a preceding local body.
fn local_guard_conflict(
    nodes: &[WorkerNode<'_>],
    resources: &ResourceMap,
    sampled: &BTreeSet<String>,
) -> Option<String> {
    nodes.iter().enumerate().find_map(|(index, earlier)| {
        let effects = resources.of(earlier.name);
        nodes[index + 1..]
            .iter()
            .filter(|later| earlier.pin == later.pin)
            .filter(|later| !stable_guards_are_exclusive(earlier.pre, later.pre, sampled))
            .find_map(|later| {
                let conflict = guard_write_conflict(later.pre, &effects, resources)?;
                Some(local_guard_message(earlier, later, &conflict))
            })
    })
}

/// Reactive transactions in source order, including members of sync groups.
pub fn reactive_worker_nodes(items: &[TopLevel]) -> impl Iterator<Item = &crate::ast::Transaction> {
    items
        .iter()
        .filter_map(thread_transaction)
        .filter(|txn| txn.is_reactive)
}

/// A sync group carries the affinity declaration on its inner transaction.
fn thread_transaction(item: &TopLevel) -> Option<&crate::ast::Transaction> {
    let inner = match item {
        TopLevel::SyncGroup { item, .. } => item.as_ref(),
        item => item,
    };
    match inner {
        TopLevel::Transaction(txn) => Some(txn),
        _ => None,
    }
}

/// Record a transaction's pin, if it declared one.
fn record_pin<'a>(
    t: &'a crate::ast::Transaction,
    pinned: &mut Vec<(&'a str, u32)>,
    any_declared: &mut Vec<String>,
    gate: &mut ThreadGate,
) {
    let Some(pin) = read_pin(&t.modifiers) else {
        return;
    };
    let pin = match pin {
        ThreadPin::Any => {
            any_declared.push(t.name.clone());
            return;
        }
        ThreadPin::Index(n) => n,
    };
    if n_out_of_range(pin) {
        gate.errors.push(format!(
            "'{}' pins to worker {} but only workers 0..={} exist — pin to a \
             lower index or drop the pin to let the reactor schedule it",
            t.name, pin, MAX_THREADS
        ));
        return;
    }
    if !t.is_reactive {
        gate.warnings.push(format!(
            "'{}' is a txn, not a node — `on thread` only changes which worker \
             fires a reactive node, so the pin has no effect here",
            t.name
        ));
        return;
    }
    pinned.push((&t.name, pin));
}

/// Is the declared worker index outside the supported range?
///
/// 2026-12-08 (Counsel graduation): no contract here — the subset refuses
/// u32-vs-const ordering, so a `#[post]` would be an unadmitted skip.
fn n_out_of_range(pin: u32) -> bool {
    pin > MAX_THREADS
}

/// Read the `thread` annotation of a callable's modifier list.
fn read_pin(modifiers: &[Annotation]) -> Option<ThreadPin> {
    let annotation = modifiers.iter().find(|m| m.name == "thread")?;
    match &annotation.value {
        None => Some(ThreadPin::Any),
        Some(Expr::Decimal(n)) if *n >= 0 && *n <= u32::MAX as i64 => {
            Some(ThreadPin::Index(*n as u32))
        }
        Some(_) => None,
    }
}

/// Build the plan from the collected pins and run the cross-worker soundness
/// checks plus the advisory sweeps.
fn finish_plan(gate: &mut ThreadGate, pinned: Vec<(&str, u32)>, any_declared: Vec<String>) {
    let mut worker_count = 0;
    for (name, pin) in pinned {
        gate.plan.assignments.insert(name.to_string(), pin);
        gate.plan
            .workers
            .entry(pin)
            .or_default()
            .push(name.to_string());
        worker_count = worker_count.max(pin + 1);
    }
    gate.plan.worker_count = worker_count;
    gate.plan.explicit_any = sorted(any_declared);
    for names in gate.plan.workers.values_mut() {
        names.sort();
    }
    advise_single_worker(gate);
    advise_mixed_any(gate);
}

/// Sorted, de-duplicated copy of a name list.
fn sorted(mut names: Vec<String>) -> Vec<String> {
    names.sort();
    names.dedup();
    names
}

/// Prove that two nodes on different workers cannot interfere. Workers can
/// evaluate guards concurrently. Their bodies also need disjoint transitive
/// effects and at most one observable sink unless the guards exclude firing.
///
/// The pairwise shape is inherent, not incidental: soundness is a property of
/// every *pair* of workers, so no single-pass scan replaces the comparison. The
/// work happens at compile time. Pairs are produced in source order for
/// deterministic diagnostics.
fn conflicting_pairs(
    nodes: &[WorkerNode<'_>],
    resources: &ResourceMap,
    stable: &BTreeSet<String>,
    ordered: bool,
) -> Vec<String> {
    (0..nodes.len())
        .flat_map(|i| ((i + 1)..nodes.len()).map(move |j| (i, j)))
        .filter(|(i, j)| nodes[*i].pin != nodes[*j].pin)
        .filter_map(|(i, j)| {
            cross_worker_conflict(&nodes[i], &nodes[j], resources, stable, ordered)
        })
        .collect()
}

/// The pairwise cross-worker soundness question for two nodes on different
/// workers. `None` means safe; `Some` is the diagnostic for the first
/// interference found (body conflicts, then guard reads, then shared sinks).
fn cross_worker_conflict(
    a: &WorkerNode<'_>,
    b: &WorkerNode<'_>,
    resources: &ResourceMap,
    stable: &BTreeSet<String>,
    ordered: bool,
) -> Option<String> {
    let a_effects = resources.of(a.name);
    let b_effects = resources.of(b.name);
    let exclusive = stable_guards_are_exclusive(a.pre, b.pre, stable);
    if !exclusive
        && let Some(message) = concurrent_body_conflict(a, b, resources, &a_effects, &b_effects)
    {
        return Some(message);
    }
    // A sampler prevents the read race, but a body may still rely on its
    // precondition. Coactive writes cannot invalidate that fact.
    if !ordered || !exclusive {
        let conflict = guard_write_conflict(a.pre, &b_effects, resources)
            .map(|conflict| (a, b, conflict))
            .or_else(|| {
                guard_write_conflict(b.pre, &a_effects, resources).map(|conflict| (b, a, conflict))
            });
        if let Some((guard, writer, conflict)) = conflict {
            return Some(guard_race_message(guard, writer, &conflict));
        }
    }
    if exclusive {
        return None;
    }
    if a_effects.both_observe(&b_effects) {
        return Some(sink_message(a, b));
    }
    unclassified_message(a, b)
}

/// The body-level interference checks shared by every non-exclusive pair.
fn concurrent_body_conflict(
    a: &WorkerNode<'_>,
    b: &WorkerNode<'_>,
    resources: &ResourceMap,
    a_effects: &crate::analysis::resource_effects::ResourceEffects,
    b_effects: &crate::analysis::resource_effects::ResourceEffects,
) -> Option<String> {
    if a_effects.opaque_pointer_writes || b_effects.opaque_pointer_writes {
        return Some(opaque_pointer_message(a, b, a_effects, b_effects));
    }
    let shared = a_effects.races_with(b_effects)?;
    Some(shared_conflict_message(a, b, &shared, resources))
}

/// Render a body conflict. Proven range overlaps name each worker's range and
/// the exact intersection; the legacy whole-root wording remains for an
/// unproven/whole-root collision so existing conservative guidance is kept.
fn shared_conflict_message(
    a: &WorkerNode<'_>,
    b: &WorkerNode<'_>,
    shared: &crate::analysis::resource_effects::SharedAccess,
    resources: &ResourceMap,
) -> String {
    use crate::analysis::resource_effects::SharedAccess;
    match shared {
        SharedAccess::BothWrite(_) | SharedAccess::WriteReads(_) => race_message(
            a,
            b,
            shared.name(),
            shared.describe(),
            if resources.is_fixed_array(shared.name()) {
                "give each worker its own array and gather the results after the workers finish, \
                 give them disjoint ranges of the array, or move both nodes to one worker"
            } else {
                "give them disjoint state, or move both nodes to one worker"
            },
        ),
        SharedAccess::BothWriteRegion {
            root,
            left,
            right,
            overlap,
        } => format!(
            "'{}' (worker {}) writes {} and '{}' (worker {}) writes {} — the overlap is {}. \
             Workers run concurrently, so give each worker a disjoint range of '{}' (or its own \
             array and gather after completion), use an atomic operation, or move both nodes to one worker",
            a.name,
            a.pin,
            left.describe(),
            b.name,
            b.pin,
            right.describe(),
            overlap.describe(root),
            root
        ),
        SharedAccess::WriteReadsRegion {
            root,
            writer_is_self,
            writer,
            reader,
            overlap,
        } => {
            let (writer_node, reader_node) = if *writer_is_self { (a, b) } else { (b, a) };
            format!(
                "'{}' (worker {}) writes {} while '{}' (worker {}) reads {} — the overlap is {}. \
                 Workers run concurrently, so give each worker a disjoint range of '{}' (or keep the \
                 nodes on one worker)",
                writer_node.name,
                writer_node.pin,
                writer.describe(),
                reader_node.name,
                reader_node.pin,
                reader.describe(),
                overlap.describe(root),
                root
            )
        }
    }
}

struct GuardConflict {
    root: String,
    write: Option<AccessRegion>,
    read: Option<AccessRegion>,
    overlap: Option<AccessOverlap>,
}

impl GuardConflict {
    fn name(root: String) -> Self {
        Self {
            root,
            write: None,
            read: None,
            overlap: None,
        }
    }

    fn from_pair(write: &AccessRegion, read: &AccessRegion, overlap: AccessOverlap) -> Self {
        if write.is_range() && read.is_range() {
            return Self {
                root: write.root().to_string(),
                write: Some(write.clone()),
                read: Some(read.clone()),
                overlap: Some(overlap),
            };
        }
        Self::name(write.root().to_string())
    }

    fn ranges(&self) -> Option<(&AccessRegion, &AccessRegion, &AccessOverlap)> {
        Some((
            self.write.as_ref()?,
            self.read.as_ref()?,
            self.overlap.as_ref()?,
        ))
    }
}

fn guard_race_message(
    guard: &WorkerNode<'_>,
    writer: &WorkerNode<'_>,
    conflict: &GuardConflict,
) -> String {
    if let Some((write, read, overlap)) = conflict.ranges() {
        return format!(
            "'{}' (worker {}) reads {} in its guard while '{}' (worker {}) writes {} — the \
             overlap is {}. Move both nodes to the same worker or give the guard a range \
             that stays stable during dispatch",
            guard.name,
            guard.pin,
            read.describe(),
            writer.name,
            writer.pin,
            write.describe(),
            overlap.describe(&conflict.root)
        );
    }
    format!(
        "'{}' (worker {}) and '{}' (worker {}) access '{}' concurrently — one worker \
         reads it in a guard while the other can write it. Move both nodes to the \
         same worker or give the guards state that stays stable during dispatch",
        guard.name, guard.pin, writer.name, writer.pin, conflict.root
    )
}

fn local_guard_message(
    earlier: &WorkerNode<'_>,
    later: &WorkerNode<'_>,
    conflict: &GuardConflict,
) -> String {
    if let Some((write, read, overlap)) = conflict.ranges() {
        return format!(
            "'{}' writes {} before eligible node '{}' reads {} in its guard — the overlap is {}. \
             Give the nodes mutually exclusive guards or move the write to a later phase",
            earlier.name,
            write.describe(),
            later.name,
            read.describe(),
            overlap.describe(&conflict.root)
        );
    }
    format!(
        "'{}' can change '{}' before eligible node '{}' runs on worker {}. Give the nodes mutually exclusive guards or move the write to a later phase",
        earlier.name, conflict.root, later.name, earlier.pin
    )
}

/// A guard's array reads are compared with the other worker's proven write
/// regions when both sides are complete. Falls back to the old name-granular
/// check for a whole-root/unknown expression.
fn guard_write_conflict(
    pre: &Expr,
    effects: &ResourceEffects,
    resources: &ResourceMap,
) -> Option<GuardConflict> {
    let reads = effects
        .regions_complete
        .then(|| resources.guard_read_regions(pre))
        .flatten();
    let Some(reads) = reads else {
        return guard_read_conflict(pre, &effects.writes).map(GuardConflict::name);
    };
    reads.iter().find_map(|read| {
        effects.write_regions.iter().find_map(|write| {
            let overlap = write.overlap(read)?;
            Some(GuardConflict::from_pair(write, read, overlap))
        })
    })
}

/// A guard is read even when the node body does not fire.
fn guard_read_conflict(pre: &Expr, writes: &BTreeSet<String>) -> Option<String> {
    let mut shared = None;
    crate::ast::visit::walk_expr(pre, &mut |expr| {
        if let Expr::Identifier(name) = expr
            && shared.is_none()
            && writes.contains(name)
        {
            shared = Some(name.clone());
        }
    });
    shared
}

/// 2026-12-15 (#261): worker guards sample live state after release. Include
/// every reactive writer, including those on worker zero. Address-exposed
/// state can also change through an alias. Retire this restriction only when
/// dispatch evaluates eligibility against an ordered common snapshot.
fn stable_guard_inputs(
    items: &[TopLevel],
    resources: &ResourceMap,
    mut stable: BTreeSet<String>,
) -> BTreeSet<String> {
    let mut unstable = BTreeSet::new();
    for item in items {
        let inner = match item {
            TopLevel::SyncGroup { item, .. } => item.as_ref(),
            item => item,
        };
        match inner {
            TopLevel::Transaction(node) => {
                unstable.extend(resources.of(&node.name).writes);
                unstable.extend(crate::backend::collect_assigned_identifiers(&node.body));
            }
            TopLevel::Definition(defn) => {
                unstable.extend(resources.of(&defn.name).writes);
            }
            _ => {}
        }
    }
    stable.retain(|name| !unstable.contains(name));
    stable
}

/// Values the guard can sample without consulting an external writer.
pub(super) fn guard_inputs(items: &[TopLevel], scalar_only: bool) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    let mut exposed = BTreeSet::new();
    for item in items {
        match item {
            TopLevel::Statement(statement) => {
                if let Statement::Let {
                    name,
                    ty,
                    modifiers,
                    ..
                } = statement.as_ref()
                    && modifiers.is_empty()
                    && (!scalar_only || ty.as_ref().is_some_and(ordered_guard_type))
                {
                    names.insert(name.clone());
                }
            }
            TopLevel::Constant(constant) if !scalar_only || ordered_guard_type(&constant.ty) => {
                names.insert(constant.name.clone());
            }
            _ => {}
        }
        crate::ast::visit::walk_toplevel(item, &mut |expr| {
            mark_address_exposure(expr, &mut exposed);
        });
    }
    names.retain(|name| !exposed.contains(name));
    names
}

fn ordered_guard_type(ty: &crate::ast::Type) -> bool {
    *ty == crate::ast::Type::int() || *ty == crate::ast::Type::bool_()
}

fn mark_address_exposure(expr: &Expr, unstable: &mut BTreeSet<String>) {
    let Expr::AddrOf(target) = expr else { return };
    crate::ast::visit::walk_expr(target, &mut |part| {
        if let Expr::Identifier(name) = part {
            unstable.insert(name.clone());
        }
    });
}

fn stable_guards_are_exclusive(left: &Expr, right: &Expr, stable: &BTreeSet<String>) -> bool {
    if !plain_guard(left) || !plain_guard(right) {
        return false;
    }
    let left = split_and(left);
    let right = split_and(right);
    left.into_iter().any(|a| {
        stable_guard_fact(a, stable)
            && right.iter().any(|b| {
                stable_guard_fact(b, stable)
                    && (opposite_boolean_facts(a, b)
                        || super::concurrency_gate::comparisons_are_disjoint(a, b)
                        || (exact_guard_literals(a)
                            && exact_guard_literals(b)
                            && !check_satisfiable(a, b)))
            })
    })
}

/// The generic comparison fast path converts integer thresholds to f64.
/// Only feed it literals that retain their exact ordering for this proof.
fn exact_guard_literals(expr: &Expr) -> bool {
    let mut exact = true;
    crate::ast::visit::walk_expr(expr, &mut |part| {
        if let Expr::Decimal(value) = part {
            exact &= value.unsigned_abs() <= (1 << 53);
        }
    });
    exact
}

/// A separate conjunct may still run even when a contradiction keeps the
/// body from firing. Only use the shortcut for side-effect-free guard shapes.
fn plain_guard(expr: &Expr) -> bool {
    guard_expression_matches(expr, &|_| true)
}

/// Only facts that refer to plain stable values license body exclusivity.
/// Calls, pointer reads and hardware fields need separate effect proofs.
fn stable_guard_fact(expr: &Expr, stable: &BTreeSet<String>) -> bool {
    guard_expression_matches(expr, &|name| stable.contains(name))
}

fn guard_expression_matches(expr: &Expr, accepts_name: &impl Fn(&str) -> bool) -> bool {
    match expr {
        Expr::Identifier(name) => accepts_name(name),
        Expr::Bool(_) | Expr::Decimal(_) => true,
        Expr::UnaryOp(UnaryOpKind::Not, inner) => guard_expression_matches(inner, accepts_name),
        Expr::BinaryOp(
            BinaryOpKind::And
            | BinaryOpKind::Eq
            | BinaryOpKind::Lt
            | BinaryOpKind::Le
            | BinaryOpKind::Gt
            | BinaryOpKind::Ge,
            left,
            right,
        ) => {
            guard_expression_matches(left, accepts_name)
                && guard_expression_matches(right, accepts_name)
        }
        _ => false,
    }
}

fn opposite_boolean_facts(left: &Expr, right: &Expr) -> bool {
    match (left, right) {
        (Expr::Identifier(name), Expr::UnaryOp(UnaryOpKind::Not, other))
        | (Expr::UnaryOp(UnaryOpKind::Not, other), Expr::Identifier(name)) => {
            matches!(other.as_ref(), Expr::Identifier(other) if name == other)
        }
        _ => false,
    }
}

/// Both workers perform an observable sink. A `sync<group>` barrier joins
/// members, it does not sequence them, so the interleaving would still be
/// observable nondeterminism — the only sound fix is one worker.
fn sink_message(a: &WorkerNode<'_>, b: &WorkerNode<'_>) -> String {
    format!(
        "'{}' (worker {}) and '{}' (worker {}) both perform observable effects \
         (output, FFI, or a state write through a callee). Concurrent workers \
         cannot be ordered, so the interleaving would be visible. Move both \
         nodes to one worker to keep output deterministic",
        a.name, a.pin, b.name, b.pin
    )
}

/// Opaque pointer writes cannot be proved disjoint from another worker's
/// state. Name the offending node and its concrete fix rather than calling an
/// unrooted address "safe".
fn opaque_pointer_message(
    a: &WorkerNode<'_>,
    b: &WorkerNode<'_>,
    a_effects: &ResourceEffects,
    b_effects: &ResourceEffects,
) -> String {
    let (who, pin) = if a_effects.opaque_pointer_writes {
        (a.name, a.pin)
    } else {
        (b.name, b.pin)
    };
    format!(
        "'{}' (worker {}) writes through a pointer whose underlying state root is not statically known, so the thread gate cannot prove it disjoint from '{}' (worker {}). Pass a typed pointer or slice derived from a named state array (for example `&g_scratch`), or move both nodes to one worker",
        who,
        pin,
        if who == a.name { b.name } else { a.name },
        if who == a.name { b.pin } else { a.pin },
    )
}

/// A node on its own worker runs truly concurrently, so the pair needs `async`
/// on both (the explicit simultaneity declaration). The concurrency gate
/// already demands this; naming it here keeps the diagnostic at the pin.
fn unclassified_message(a: &WorkerNode<'_>, b: &WorkerNode<'_>) -> Option<String> {
    if a.is_async && b.is_async {
        return None;
    }
    Some(format!(
        "'{}' (worker {}) and '{}' (worker {}) can fire in the same tick; \
         declare 'async' on both so the simultaneous execution is explicit",
        a.name, a.pin, b.name, b.pin
    ))
}

/// The house-style race diagnostic with the concrete fix.
fn race_message(
    a: &WorkerNode<'_>,
    b: &WorkerNode<'_>,
    field: &str,
    what: &str,
    fix: &str,
) -> String {
    format!(
        "'{}' (worker {}) and '{}' (worker {}) both touch '{}' — {}. \
         Workers run concurrently, so {}",
        a.name, a.pin, b.name, b.pin, field, what, fix
    )
}

/// A pin that leaves the program on a single worker buys no parallelism — the
/// reactor already runs one worker. Disclose rather than reject: the pin may be
/// deliberate (future-proofing, a host that spawns more threads).
fn advise_single_worker(gate: &mut ThreadGate) {
    if gate.plan.worker_count <= 1 && gate.plan.is_pinned() {
        let names: Vec<&str> = gate.plan.assignments.keys().map(String::as_str).collect();
        gate.warnings.push(format!(
            "only worker 0 is used ({}) — the reactor already runs a single \
             worker, so these pins do not add parallelism; pin another node to \
             a different index to run them concurrently",
            names.join(", ")
        ));
    }
}

/// `on thread any` next to real pins is a statement about the node's freedom;
/// disclose that the compiler read it that way.
fn advise_mixed_any(gate: &mut ThreadGate) {
    if gate.plan.is_pinned() && !gate.plan.explicit_any.is_empty() {
        gate.warnings.push(format!(
            "'on thread any' on {} keeps the reactor's own scheduling while \
             other nodes are pinned — this build places them on worker 0",
            gate.plan.explicit_any.join(", ")
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Parse a source string into top-level items for gate tests.
    fn parse(src: &str) -> Vec<TopLevel> {
        let tokens = crate::lexer::tokenize(src).unwrap();
        let mut p = crate::parser::Parser::new(tokens, src);
        p.parse_program().unwrap()
    }

    /// Run the gate the way the compile pipeline does: parse, summarise the
    /// callables' resource effects, then gate. No arena users by default.
    fn gate_for(src: &str) -> ThreadGate {
        let items = parse(src);
        let resources = crate::analysis::resource_effects::analyze_resource_effects(
            &items,
            &std::collections::HashSet::new(),
        );
        run_thread_gate(&items, &resources)
    }

    /// Run the gate with an explicit arena-need set (for the shared-cursor row).
    fn gate_with_arena(src: &str, needing: &[&str]) -> ThreadGate {
        let items = parse(src);
        let needs: std::collections::HashSet<String> =
            needing.iter().map(|n| n.to_string()).collect();
        let resources = crate::analysis::resource_effects::analyze_resource_effects(&items, &needs);
        run_thread_gate(&items, &resources)
    }

    #[test]
    fn no_pins_yields_empty_plan() {
        let gate = gate_for("let a: Int = 0;\nnode n [a < 1][a == 1] { a = a + 1; term; };");
        assert!(!gate.plan.is_pinned());
        assert_eq!(gate.plan.worker_count, 0);
        assert!(gate.errors.is_empty());
        assert!(gate.warnings.is_empty());
    }

    #[test]
    fn sparse_and_same_worker_placements_need_no_resource_map() {
        let first = "async on thread 1 node a [true][true] { term; };";
        let second = "async on thread 1 node b [true][true] { term; };";
        for source in [first.to_string(), format!("{first} {second}")] {
            let items = parse(&source);
            let gate =
                run_thread_gate_with::<ResourceMap>(&items, || panic!("unused resource map"));
            assert_eq!(gate.plan.worker_count, 2);
            assert_eq!(gate.plan.effective_worker_of("a"), 1);
            assert!(gate.errors.is_empty(), "{:?}", gate.errors);
        }
    }

    #[test]
    fn distinct_effective_workers_request_resources_and_keep_overlap_diagnostics() {
        let items = parse(
            "let acc: Int[16];
             async node a [acc[0] == 0][acc[0] == 1] {
                 foreach i in 0..8 { acc[i] = 1; }; term; };
             async on thread 1 node b [acc[4] == 0][acc[4] == 2] {
                 foreach i in 4..12 { acc[i] = 2; }; term; };",
        );
        let resources = crate::analysis::resource_effects::analyze_resource_effects(
            &items,
            &std::collections::HashSet::new(),
        );
        let mut builds = 0;
        let gate = run_thread_gate_with(&items, || {
            builds += 1;
            &resources
        });
        assert_eq!(builds, 1);
        assert_eq!(gate.plan.effective_worker_of("a"), 0);
        assert_eq!(gate.plan.effective_worker_of("b"), 1);
        assert_eq!(gate.errors.len(), 1);
        assert!(gate.errors[0].contains("acc[4..8)"), "{:?}", gate.errors);
        assert_eq!(gate.errors, run_thread_gate(&items, &resources).errors);
    }

    #[test]
    fn two_workers_with_disjoint_state_plan_cleanly() {
        let gate = gate_for(
            "let a: Int = 0;\nlet b: Int = 0;\n\
             async on thread 0 node na [a < 1][a == 1] { a = a + 1; term; };\n\
             async on thread 1 node nb [b < 1][b == 1] { b = b + 1; term; };",
        );
        assert!(gate.errors.is_empty(), "errors: {:?}", gate.errors);
        assert_eq!(gate.plan.worker_count, 2);
        assert_eq!(gate.plan.worker_of("na"), Some(0));
        assert_eq!(gate.plan.worker_of("nb"), Some(1));
        assert_eq!(gate.plan.workers.get(&0), Some(&vec!["na".to_string()]));
        assert_eq!(gate.plan.workers.get(&1), Some(&vec!["nb".to_string()]));
    }

    #[test]
    fn cross_worker_shared_write_is_a_race() {
        let gate = gate_for(
            "let a: Int = 0;\n\
             async on thread 0 node na [a < 1][a == 1] { a = a + 1; term; };\n\
             async on thread 1 node nb [a < 2][a == 2] { a = a + 2; term; };",
        );
        assert_eq!(gate.errors.len(), 1, "errors: {:?}", gate.errors);
        assert!(
            gate.errors[0].contains("both write it"),
            "got: {}",
            gate.errors[0]
        );
    }

    #[test]
    fn sync_wrapped_workers_still_check_transitive_writes() {
        let run = |right: &str| {
            gate_for(&format!(
                "let a: Int = 0;\nlet b: Int = 0;\n\
                 defn bump() -> Int {{ a = 1; term 1; }};\n\
                 sync<work> async on thread 0 node left [true][true] {{ bump(); term; }};\n\
                 sync<work> async on thread 1 node right [true][true] {{ {right} = 2; term; }};"
            ))
        };
        let overlap = run("a");
        assert_eq!(overlap.errors.len(), 1, "{:?}", overlap.errors);
        assert!(
            overlap.errors[0].contains("both write it"),
            "{:?}",
            overlap.errors
        );
        let disjoint = run("b");
        assert_eq!(disjoint.plan.worker_count, 2);
        assert!(disjoint.errors.is_empty(), "{:?}", disjoint.errors);
    }

    #[test]
    fn sync_wrapped_workers_still_check_observable_calls() {
        let gate = gate_for(
            "sync<work> async on thread 0 node left [true][true] { Print#(1); term; };\n\
             sync<work> async on thread 1 node right [true][true] { Print#(2); term; };",
        );
        assert_eq!(gate.errors.len(), 1, "{:?}", gate.errors);
        assert!(gate.errors[0].contains("observable"), "{:?}", gate.errors);
    }

    #[test]
    fn default_and_any_worker_zero_are_checked_like_explicit_pins() {
        for placement in ["", "on thread any ", "on thread 0 "] {
            let gate = gate_for(&format!(
                "let phase: Int = 0;\n\
                 async {placement}node advance [phase == 0][phase == 1] {{ phase = 1; term; }};\n\
                 async on thread 1 node finish [phase < 2][phase == 2] {{ phase = 2; term; }};"
            ));
            assert_eq!(gate.plan.effective_worker_of("advance"), 0);
            assert_eq!(gate.errors.len(), 1, "{placement:?}: {:?}", gate.errors);
            assert!(gate.errors[0].contains("'advance' (worker 0)"));
            assert!(gate.errors[0].contains("'finish' (worker 1)"));
            assert!(gate.errors[0].contains("'phase'"));
        }
    }

    #[test]
    fn disjoint_foreach_ranges_of_one_array_are_accepted() {
        let gate = gate_for(
            "let acc: Int[16];\n\
             async on thread 0 node na [acc[0] == 0][acc[0] == 1] {\n\
                 foreach i in 0..8 { acc[i] = 1; }; term; };\n\
             async on thread 1 node nb [acc[8] == 0][acc[8] == 2] {\n\
                 foreach i in 8..16 { acc[i] = 2; }; term; };",
        );
        assert!(gate.errors.is_empty(), "{:?}", gate.errors);
    }

    #[test]
    fn overlapping_foreach_ranges_report_each_worker_range_and_overlap() {
        let gate = gate_for(
            "let acc: Int[16];\n\
             async on thread 0 node na [acc[0] == 0][acc[0] == 1] {\n\
                 foreach i in 0..8 { acc[i] = 1; }; term; };\n\
             async on thread 1 node nb [acc[4] == 0][acc[4] == 2] {\n\
                 foreach i in 4..12 { acc[i] = 2; }; term; };",
        );
        assert_eq!(gate.errors.len(), 1, "{:?}", gate.errors);
        let error = &gate.errors[0];
        assert!(error.contains("acc[0..8)"), "{error}");
        assert!(error.contains("acc[4..12)"), "{error}");
        assert!(error.contains("acc[4..8)"), "{error}");
        assert!(error.contains("overlap"), "{error}");
    }

    #[test]
    fn whole_or_non_affine_array_conflict_keeps_the_generic_workaround() {
        let gate = gate_for(
            "let acc: Int[16];\n\
             async on thread 0 node na [acc[0] == 0][acc[0] == 1] {\n\
                 foreach i in 0..8 { acc[i * i] = 1; }; term; };\n\
             async on thread 1 node nb [acc[8] == 0][acc[8] == 2] {\n\
                 foreach i in 8..16 { acc[i] = 2; }; term; };",
        );
        assert_eq!(gate.errors.len(), 1, "{:?}", gate.errors);
        let error = &gate.errors[0];
        assert!(error.contains("'acc'"), "{error}");
        assert!(
            error.contains("own array and gather the results"),
            "{error}"
        );
    }

    #[test]
    fn strided_disjoint_array_lanes_are_accepted() {
        let gate = gate_for(
            "let acc: Int[16];\n\
             async on thread 0 node na [acc[0] == 0][acc[0] == 1] {\n\
                 foreach i in 0..4 { acc[i * 4] = 1; }; term; };\n\
             async on thread 1 node nb [acc[1] == 0][acc[1] == 2] {\n\
                 foreach i in 0..4 { acc[i * 4 + 1] = 2; }; term; };",
        );
        assert!(gate.errors.is_empty(), "{:?}", gate.errors);
    }

    #[test]
    fn pointer_callees_propagate_disjoint_regions_across_workers() {
        let gate = gate_for(
            "let acc: Int[16];\n\
             defn fill(p: Ptr<Int>, base: Int, n: Int) {\n\
                 foreach r in 0..n { p[base + r] = 1; };\n\
             };\n\
             async on thread 0 node na [acc[0] == 0][acc[0] == 1] { fill(&acc[0], 0, 8); term; };\n\
             async on thread 1 node nb [acc[8] == 0][acc[8] == 2] { fill(&acc[8], 0, 8); term; };",
        );
        assert!(gate.errors.is_empty(), "{:?}", gate.errors);
    }

    #[test]
    fn disjoint_array_reads_are_allowed_and_overlapping_reads_are_rejected() {
        let source = |read_index: usize| {
            format!(
                "let acc: Int[16];\n\
                 let p0: Int = 0;\n\
                 let p1: Int = 0;\n\
                 async on thread 0 node w0 [p0 == 0][p0 == 1] {{\n\
                     foreach i in 0..8 {{ acc[i] = 1; }}; p0 = 1; term; }};\n\
                 async on thread 1 node w1 [p1 == 0][p1 == 1] {{\n\
                     let v: Int = acc[{read_index}]; p1 = 1; term; }};"
            )
        };
        let disjoint = gate_for(&source(8));
        assert!(disjoint.errors.is_empty(), "{:?}", disjoint.errors);
        let overlap = gate_for(&source(4));
        assert_eq!(overlap.errors.len(), 1, "{:?}", overlap.errors);
        let error = &overlap.errors[0];
        assert!(error.contains("reads"), "{error}");
        assert!(error.contains("acc[0..8)"), "{error}");
        assert!(error.contains("acc[4]"), "{error}");
    }

    #[test]
    fn guard_array_reads_are_compared_by_region() {
        let source = |guard_index: usize| {
            format!(
                "let acc: Int[16];\n\
                 let p0: Int = 0;\n\
                 let p1: Int = 0;\n\
                 async on thread 0 node w0 [p0 == 0][p0 == 1] {{\n\
                     foreach i in 0..8 {{ acc[i] = 1; }}; p0 = 1; term; }};\n\
                 async on thread 1 node w1 [acc[{guard_index}] == 0][p1 == 1] {{\n\
                     let v: Int = acc[8]; p1 = 1; term; }};"
            )
        };
        let disjoint = gate_for(&source(8));
        assert!(disjoint.errors.is_empty(), "{:?}", disjoint.errors);
        let overlap = gate_for(&source(4));
        assert_eq!(overlap.errors.len(), 1, "{:?}", overlap.errors);
        let error = &overlap.errors[0];
        assert!(error.contains("acc[0..8)"), "{error}");
        assert!(error.contains("acc[4]"), "{error}");
        assert!(error.contains("overlap"), "{error}");
    }

    #[test]
    fn overlapping_pointer_callee_regions_report_the_intersection() {
        let gate = gate_for(
            "let acc: Int[16];\n\
             defn fill(p: Ptr<Int>, base: Int, n: Int) {\n\
                 foreach r in 0..n { p[base + r] = 1; };\n\
             };\n\
             async on thread 0 node na [true][true] { fill(&acc[0], 0, 8); term; };\n\
             async on thread 1 node nb [true][true] { fill(&acc[4], 0, 8); term; };",
        );
        assert_eq!(gate.errors.len(), 1, "{:?}", gate.errors);
        let error = &gate.errors[0];
        assert!(error.contains("acc[0..8)"), "{error}");
        assert!(error.contains("acc[4..12)"), "{error}");
        assert!(error.contains("acc[4..8)"), "{error}");
    }

    #[test]
    fn cross_worker_read_of_other_write_is_a_race() {
        let gate = gate_for(
            "let a: Int = 0;\nlet b: Int = 0;\n\
             async on thread 0 node na [a < 1][a == 1] { a = a + 1; term; };\n\
             async on thread 1 node nb [b < 1][b == 1] { b = a; term; };",
        );
        assert_eq!(gate.errors.len(), 1, "errors: {:?}", gate.errors);
        assert!(
            gate.errors[0].contains("one writes what the other reads"),
            "got: {}",
            gate.errors[0]
        );
    }

    #[test]
    fn cross_worker_without_async_is_refused() {
        let gate = gate_for(
            "let a: Int = 0;\nlet b: Int = 0;\n\
             on thread 0 node na [a < 1][a == 1] { a = a + 1; term; };\n\
             on thread 1 node nb [b < 1][b == 1] { b = b + 1; term; };",
        );
        assert_eq!(gate.errors.len(), 1, "errors: {:?}", gate.errors);
        assert!(
            gate.errors[0].contains("declare 'async' on both"),
            "got: {}",
            gate.errors[0]
        );
    }

    #[test]
    fn exclusive_bodies_that_would_race_with_guard_reads_use_ordered_dispatch() {
        let gate = gate_for(
            "let mode: Int = 0;\nlet a: Int = 0;\n\
             async on thread 0 node na [mode == 0 && a < 1][a == 1] { a = a + 1; term; };\n\
             async on thread 1 node nb [mode == 1][a == 2] { a = a + 2; term; };",
        );
        assert!(gate.errors.is_empty(), "{:?}", gate.errors);
        assert_eq!(gate.plan.ordered_guards.len(), 2);
    }

    #[test]
    fn stable_conjuncts_can_exclude_shared_body_writes() {
        let gate = gate_for(
            "let mode: Int = 0; let a: Int = 0; let left: Bool = true; let right: Bool = true;\n\
             async on thread 0 node na [mode == 0 && left][a == 1] { a = 1; term; };\n\
             async on thread 1 node nb [right && mode == 1][a == 2] { a = 2; term; };",
        );
        assert!(gate.errors.is_empty(), "errors: {:?}", gate.errors);
        assert_eq!(gate.plan.worker_count, 2);
    }

    #[test]
    fn ordered_workers_can_use_changing_phase_to_exclude_each_other() {
        let gate = gate_for(
            "let phase: Int = 0; let shared: Int = 0;\n\
             async on thread 0 node na [phase == 0][phase == 1] { phase = 1; shared = 1; term; };\n\
             async on thread 1 node nb [phase == 1][shared == 2] { shared = 2; term; };",
        );
        assert!(gate.errors.is_empty(), "{:?}", gate.errors);
        assert_eq!(gate.plan.ordered_guards.get("na"), Some(&0));
        assert_eq!(gate.plan.ordered_guards.get("nb"), Some(&1));
    }

    #[test]
    fn workers_use_both_completion_epochs_before_publishing() {
        let source = r#"
let epoch: Int = 0;
let left_epoch: Int = -1;
let right_epoch: Int = -1;
let left: Int = 0;
let right: Int = 0;
async on thread 0 node work_left [epoch < 4 && left_epoch < epoch][left_epoch == epoch] {
    left = epoch + 1;
    left_epoch = epoch;
    term;
}
async on thread 1 node work_right [epoch < 4 && right_epoch < epoch][right_epoch == epoch] {
    right = (epoch + 1) * 41;
    right_epoch = epoch;
    term;
}
async on thread 0 node publish [epoch < 4 && left_epoch == epoch && right_epoch == epoch][true] {
    println!(left + right);
    epoch = epoch + 1;
    term;
}
"#;
        let gate = gate_for(source);
        assert!(gate.errors.is_empty(), "{:?}", gate.errors);
        assert_eq!(gate.plan.ordered_guards.len(), 3);

        let premature = gate_for(&source.replace(" && right_epoch == epoch", ""));
        assert!(!premature.errors.is_empty());
        assert!(premature.plan.ordered_guards.is_empty());
    }

    #[test]
    fn a_third_node_can_require_ordered_sampling() {
        let gate = gate_for(
            "let mode: Int = 0; let a: Int = 0;\n\
             async on thread 0 node na [mode == 0][a == 1] { a = 1; term; };\n\
             async on thread 1 node nb [mode == 1][a == 2] { a = 2; term; };\n\
             async node change [mode == 0][mode == 1] { mode = 1; term; };",
        );
        assert!(gate.errors.is_empty(), "{:?}", gate.errors);
        assert_eq!(gate.plan.ordered_guards.len(), 3);
    }

    #[test]
    fn an_unproven_guard_cannot_license_ordered_dispatch() {
        let gate = gate_for(
            "let phase: Int = 0;\n\
             defn ready() -> Bool { term true; };\n\
             async node advance [phase == 0 && ready()][phase == 1] { phase = 1; term; };\n\
             async on thread 1 node finish [phase == 1][phase == 2] { phase = 2; term; };",
        );
        assert!(!gate.errors.is_empty());
        assert!(gate.plan.ordered_guards.is_empty());
    }

    #[test]
    fn rounded_thresholds_cannot_prove_worker_exclusivity() {
        let gate = gate_for(
            "let phase: Int = 9007199254740993;\n\
             async node advance [phase > 9007199254740992][true] { phase = 0; term; };\n\
             async on thread 1 node finish [phase <= 9007199254740993][true] { phase = 1; term; };",
        );
        assert!(!gate.errors.is_empty());
        assert!(gate.plan.ordered_guards.is_empty());
    }

    #[test]
    fn single_worker_pin_is_advisory_not_an_error() {
        let gate =
            gate_for("let a: Int = 0;\non thread 0 node na [a < 1][a == 1] { a = a + 1; term; };");
        assert!(gate.errors.is_empty(), "errors: {:?}", gate.errors);
        assert!(
            gate.warnings
                .iter()
                .any(|w| w.contains("only worker 0 is used")),
            "warnings: {:?}",
            gate.warnings
        );
    }

    #[test]
    fn explicit_any_is_recorded_and_disclosed() {
        let gate = gate_for(
            "let a: Int = 0;\nlet b: Int = 0;\n\
             on thread any node na [a < 1][a == 1] { a = a + 1; term; };\n\
             on thread 1 node nb [b < 1][b == 1] { b = b + 1; term; };",
        );
        assert_eq!(gate.plan.explicit_any, vec!["na".to_string()]);
        assert!(
            gate.warnings
                .iter()
                .any(|w| w.contains("'on thread any' on na")),
            "warnings: {:?}",
            gate.warnings
        );
    }

    #[test]
    fn worker_index_above_maximum_is_refused() {
        let src = format!(
            "let a: Int = 0;\non thread {} node na [a < 1][a == 1] {{ a = a + 1; term; }};",
            MAX_THREADS + 1
        );
        let gate = gate_for(&src);
        assert_eq!(gate.errors.len(), 1, "errors: {:?}", gate.errors);
        assert!(
            gate.errors[0].contains("only workers 0..="),
            "got: {}",
            gate.errors[0]
        );
    }

    #[test]
    fn pin_on_plain_txn_is_advisory() {
        let gate =
            gate_for("let a: Int = 0;\non thread 0 txn t(a: Int) [a >= 0][a >= 0] { term; };");
        assert!(gate.errors.is_empty(), "errors: {:?}", gate.errors);
        assert!(
            gate.warnings
                .iter()
                .any(|w| w.contains("is a txn, not a node")),
            "warnings: {:?}",
            gate.warnings
        );
    }

    // ── 2026-11-16 (per-worker arena plan, Part D.1): interprocedural rows ──

    #[test]
    fn transitive_write_through_a_callee_is_a_cross_worker_race() {
        // Neither node body names `a` directly: the write lives in the defn.
        // Without the interprocedural summary this pair would look independent.
        let gate = gate_for(
            "let a: Int = 0;\n\
             defn bump() -> Int [true][term >= 0] { a = a + 1; term a; };\n\
             async on thread 0 node na [a < 1][a == 1] { let v: Int = bump(); term; };\n\
             async on thread 1 node nb [a < 3][a == 3] { let w: Int = bump(); term; };",
        );
        assert_eq!(gate.errors.len(), 1, "errors: {:?}", gate.errors);
        assert!(
            gate.errors[0].contains("'a'") && gate.errors[0].contains("both write it"),
            "got: {}",
            gate.errors[0]
        );
    }

    #[test]
    fn read_only_host_inputs_do_not_make_disjoint_workers_observable() {
        // 2026-12-20 (#326): `get_env_int` ends in the read-only `Environ#`
        // intrinsic. Before the signature check, every worker that read an
        // environment variable was classified as an observable sink, so even
        // provably disjoint per-worker globals were refused as an unordered
        // output pair.
        let gate = gate_for(
            "let a: Int = 0;\nlet b: Int = 0;\nlet p0: Int = 0;\nlet p1: Int = 0;\n\
             defn env_flag() -> Int { term Environ#(); };\n\
             async on thread 0 node na [p0 == 0][p0 == 1] { let v: Int = env_flag(); a = v; p0 = 1; term; };\n\
             async on thread 1 node nb [p1 == 0][p1 == 1] { let v: Int = env_flag(); b = v; p1 = 1; term; };",
        );
        assert!(gate.errors.is_empty(), "errors: {:?}", gate.errors);
    }

    #[test]
    fn read_only_host_inputs_do_not_hide_a_shared_global_write() {
        let gate = gate_for(
            "let shared: Int = 0;\nlet p0: Int = 0;\nlet p1: Int = 0;\n\
             defn env_flag() -> Int { term Environ#(); };\n\
             async on thread 0 node na [p0 == 0][p0 == 1] { let v: Int = env_flag(); shared = v; p0 = 1; term; };\n\
             async on thread 1 node nb [p1 == 0][p1 == 1] { let v: Int = env_flag(); shared = v + 1; p1 = 1; term; };",
        );
        assert_eq!(gate.errors.len(), 1, "errors: {:?}", gate.errors);
        assert!(
            gate.errors[0].contains("'shared'") && gate.errors[0].contains("both write it"),
            "got: {}",
            gate.errors[0]
        );
    }

    #[test]
    fn one_ffi_worker_with_disjoint_globals_and_env_reads_is_accepted() {
        // The issue-326 shape: worker 0 calls the foreign boundary while the
        // other worker writes its own buffer. Every worker also reads a
        // read-only host input (the old trigger for the false sink error).
        let gate = gate_for(
            "let a0: Int = 0;\nlet r1: Int = 0;\nlet p0: Int = 0;\nlet p1: Int = 0;\n\
             defn env_flag() -> Int { term Environ#(); };\n\
             async on thread 0 node bin0 [p0 == 0][p0 == 1] { let v: Int = env_flag(); a0 = host_prepare(v); p0 = 1; term; };\n\
             async on thread 1 node bin1 [p1 == 0][p1 == 1] { let v: Int = env_flag(); r1 = v; p1 = 1; term; };",
        );
        assert!(gate.errors.is_empty(), "errors: {:?}", gate.errors);
    }

    #[test]
    fn two_ffi_workers_remain_an_unordered_sink_pair() {
        let gate = gate_for(
            "let a: Int = 0;\nlet b: Int = 0;\nlet p0: Int = 0;\nlet p1: Int = 0;\n\
             async on thread 0 node na [p0 == 0][p0 == 1] { a = host_prepare(1); p0 = 1; term; };\n\
             async on thread 1 node nb [p1 == 0][p1 == 1] { b = host_prepare(2); p1 = 1; term; };",
        );
        assert_eq!(gate.errors.len(), 1, "errors: {:?}", gate.errors);
        assert!(
            gate.errors[0].contains("observable"),
            "got: {}",
            gate.errors[0]
        );
    }

    #[test]
    fn two_workers_both_printing_are_refused() {
        let gate = gate_for(
            "let a: Int = 0;\nlet b: Int = 0;\n\
             async on thread 0 node na [a < 1][a == 1] { Print#(a); term; };\n\
             async on thread 1 node nb [b < 1][b == 1] { Print#(b); term; };",
        );
        assert_eq!(gate.errors.len(), 1, "errors: {:?}", gate.errors);
        assert!(
            gate.errors[0].contains("both perform observable effects"),
            "got: {}",
            gate.errors[0]
        );
    }

    #[test]
    fn one_printing_worker_is_accepted() {
        // Only one worker produces output, so the order stays deterministic.
        let gate = gate_for(
            "let a: Int = 0;\nlet b: Int = 0;\n\
             async on thread 0 node na [a < 1][a == 1] { Print#(a); term; };\n\
             async on thread 1 node nb [b < 1][b == 1] { b = b + 1; term; };",
        );
        assert!(gate.errors.is_empty(), "errors: {:?}", gate.errors);
    }

    #[test]
    fn two_workers_both_allocating_are_accepted() {
        // 2026-11-16 (thread-lane E3): each worker bumps its own arena cursor,
        // so an allocating pair no longer shares a slot and the refusal row is
        // retired. The mechanical guard for the partition lives in
        // `emit_threaded_dispatch` (one triple per worker, debug-asserted).
        let gate = gate_with_arena(
            "let a: Int = 0;\nlet b: Int = 0;\n\
             async on thread 0 node na [a < 1][a == 1] { let p: Ptr = Alloc#(16) as Ptr; a = a + 1; term; };\n\
             async on thread 1 node nb [b < 1][b == 1] { let q: Ptr = Alloc#(16) as Ptr; b = b + 1; term; };",
            &["na", "nb"],
        );
        assert!(gate.errors.is_empty(), "errors: {:?}", gate.errors);
    }

    #[test]
    fn allocate_gate_row_is_silent_without_arena_need() {
        // The same shape, but the arena-need set is empty (the compile pipeline
        // only adds names it proved need the arena) — no refusal.
        let gate = gate_for(
            "let a: Int = 0;\nlet b: Int = 0;\n\
             async on thread 0 node na [a < 1][a == 1] { a = a + 1; term; };\n\
             async on thread 1 node nb [b < 1][b == 1] { b = b + 1; term; };",
        );
        assert!(gate.errors.is_empty(), "errors: {:?}", gate.errors);
    }
}
