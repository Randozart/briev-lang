// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//! R (2026-11-11): reclamation analysis over typed HIR — first slice.
//!
//! The full port translates the AST `Graph`/solver in
//! `analysis::reclamation` behind a parity gate. This module starts with the
//! closed-initializer predicate the entry-region decision reads. HIR now
//! drives reclamation by default, with AST parity and opt-out controls.

use super::ids::{DefId, NodeId};
use super::program::HirProgram;
use crate::analysis::reclamation::frame::{
    FrameAllocation, FrameInheritanceEvidence, FrameSummary, is_inlined_member_target,
};
use crate::analysis::reclamation::owner_jobs::RootFacts;
use crate::analysis::reclamation::{
    GLOBAL_INIT_OWNER, GlobalInitializerAnalysis, initializer_type_is_scalar,
};

mod call_graph;
mod eligibility;
mod graph;
mod overwrite;
mod walk;
mod worklist;

/// True when every top-level initializer is a closed (literal/absent) value:
/// no state declaration and no non-literal top-level `let` initializer.
///
/// AST parity (`analysis::reclamation::walk::closed_initializers`): StateDecl
/// is closed=false; a top-level `let` is closed only for Int/Float/Bool/Char
/// literal or absent initializers; all other item kinds are closed=true.
pub fn closed_initializers(program: &HirProgram) -> bool {
    program.globals.iter().all(|global| {
        if global.is_state_decl {
            return false;
        }
        match &global.expr {
            None => true,
            Some(expr) => matches!(
                expr.kind,
                super::expr::HirExprKind::Literal(
                    super::expr::HirLiteral::Int(_)
                        | super::expr::HirLiteral::Float(_)
                        | super::expr::HirLiteral::Bool(_)
                        | super::expr::HirLiteral::Char(_)
                )
            ),
        }
    })
}

/// AST parity: a member uses an implicit receiver when its body mentions
/// `self` or any declaring-type slot name.
fn uses_implicit_receiver(callable: &super::program::HirCallable, field_names: &[String]) -> bool {
    let mut implicit = false;
    crate::hir::expr_walk::walk_stmts(&callable.body.statements, &mut |e| {
        if let super::expr::HirExprKind::Identifier(name) = &e.kind {
            implicit |= name == "self" || field_names.iter().any(|f| f == name);
        }
    });
    implicit
}

/// 2026-11-12: HIR parity dump. Mirrors the AST helper: register, then build
/// each body owner in a fresh clone, rendering ordered constraints with node
/// identities canonicalised by first appearance, plus sorted call edges.
#[cfg(test)]
pub(crate) fn constraints_for_test(
    program: &HirProgram,
    universe: Option<&crate::type_universe::TypeUniverse>,
    casts: Option<&crate::casting::graph::CastingGraph>,
) -> std::collections::BTreeMap<String, Vec<String>> {
    let mut index = graph::Graph::default();
    if let Some(universe) = universe {
        index.universe = std::sync::Arc::new(universe.clone());
    }
    if let Some(casts) = casts {
        index.casts = std::sync::Arc::new(casts.clone());
    }
    walk::register(&mut index, program);
    if std::env::var_os("BRIEV_DIAG_RECLAMATION").is_some() {
        eprintln!(
            "reclamation HIR declared user operators: {:?}",
            index.user_operators
        );
    }
    dump_constraints(&index)
}

#[cfg(test)]
fn dump_constraints(index: &graph::Graph) -> std::collections::BTreeMap<String, Vec<String>> {
    let owners: Vec<_> = index.bodies.keys().cloned().collect();
    let mut dumped = std::collections::BTreeMap::new();
    for owner in &owners {
        if !index.callables.contains_key(owner) {
            continue;
        }
        let mut graph = index.clone();
        graph
            .inexact_constants
            .extend(graph.callables[owner].params.iter().copied());
        walk::build_owner(&mut graph, owner);
        dumped.insert(
            owner.clone(),
            crate::analysis::reclamation::render_constraints_for_test(&graph.constraints),
        );
    }
    let mut calls_graph = index.clone();
    for owner in &owners {
        if !index.callables.contains_key(owner) {
            continue;
        }
        calls_graph
            .inexact_constants
            .extend(calls_graph.callables[owner].params.iter().copied());
        walk::build_owner(&mut calls_graph, owner);
    }
    for name in calls_graph.callables.keys() {
        let calls = calls_graph
            .calls
            .get(name)
            .into_iter()
            .flatten()
            .cloned()
            .collect();
        dumped.insert(format!("calls:{name}"), calls);
    }
    dumped
}

type OwnerFacts = RootFacts<(
    call_graph::RootDependencies,
    std::collections::BTreeSet<String>,
)>;

/// Typed region-frame fact produced by the HIR reclamation solver.
///
/// The canonical key is `(owner DefId, allocation NodeId)`; `empty_names`
/// and the name-indexed consumer below are only the adapter for LLVM function
/// names. A callable's allocation set lists every site that can adopt into
/// its active frame, including direct sites, transparent callees, and
/// transfer-region results re-homed to it. Absence from `known` (or membership
/// in `unknown`) means the fact was not proven and keeps the conservative
/// frame.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RegionFrameFacts {
    allocations: std::collections::BTreeMap<DefId, std::collections::BTreeSet<NodeId>>,
    known: std::collections::BTreeSet<DefId>,
    unknown: std::collections::BTreeSet<DefId>,
    empty_names: std::collections::BTreeSet<String>,
}

impl RegionFrameFacts {
    /// Allocation sites proven to adopt into `owner`'s active frame. `None`
    /// means the fact is unknown or the owner was never reached; `Some(empty)`
    /// is a proven-empty frame.
    pub fn allocations_for_callable(
        &self,
        owner: DefId,
    ) -> Option<&std::collections::BTreeSet<NodeId>> {
        if self.unknown.contains(&owner) || !self.known.contains(&owner) {
            return None;
        }
        Some(
            self.allocations
                .get(&owner)
                .expect("known frame owner must carry an allocation set"),
        )
    }

    /// Backend adapter: true only when the final plan proves no allocation can
    /// adopt into this emitted function's frame.
    pub fn is_proven_empty(&self, name: &str) -> bool {
        self.empty_names.contains(name)
    }
}

/// Frontend placement decisions consumed by LLVM tuple materialization.
/// Keys are `(producer owner, HIR expression id)`; only allocations proven
/// unreachable from every frame-exit/external root appear in the set.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TuplePlacementPlan {
    frame_safe: std::collections::BTreeMap<String, std::collections::BTreeSet<u32>>,
    frame_safe_owners: std::collections::BTreeSet<String>,
}

impl TuplePlacementPlan {
    pub(crate) fn is_frame_safe(&self, owner: &str, expression: crate::hir::ids::NodeId) -> bool {
        self.frame_safe
            .get(owner)
            .is_some_and(|expressions| expressions.contains(&expression.0))
            || self.is_owner_frame_safe(owner)
    }

    /// Owner-wide fallback for AST emitters that do not carry a HIR
    /// expression id, and for re-id'd HIR specializations. True only when
    /// every tuple allocation proven for every specialization of this owner
    /// is frame-safe.
    pub(crate) fn is_owner_frame_safe(&self, owner: &str) -> bool {
        self.frame_safe_owners.contains(owner)
            || owner
                .split_once('$')
                .is_some_and(|(base, _)| self.frame_safe_owners.contains(base))
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.frame_safe
            .values()
            .map(std::collections::BTreeSet::len)
            .sum()
    }
}

#[derive(Default)]
struct PlacementAccumulator {
    frame_safe: std::collections::BTreeMap<String, std::collections::BTreeSet<u32>>,
    owners_with_tuples: std::collections::BTreeSet<String>,
    unsafe_owners: std::collections::BTreeSet<String>,
}

impl PlacementAccumulator {
    fn absorb(
        &mut self,
        (safe, owners, unsafe_owners): (
            std::collections::BTreeSet<(String, u32)>,
            std::collections::BTreeSet<String>,
            std::collections::BTreeSet<String>,
        ),
    ) {
        for (owner, expression) in safe {
            self.frame_safe.entry(owner).or_default().insert(expression);
        }
        self.owners_with_tuples.extend(owners);
        self.unsafe_owners.extend(unsafe_owners);
    }

    fn finish(self) -> TuplePlacementPlan {
        // Collapse generic specializations to their base owner: the AST inliner
        // knows `HashMap::insert`, not `HashMap::insert$Int$Int`. One unsafe
        // specialization keeps the whole base owner heap-backed.
        let base = |owners: &std::collections::BTreeSet<String>| {
            owners
                .iter()
                .map(|owner| {
                    owner
                        .split_once('$')
                        .map_or(owner.as_str(), |(base, _)| base)
                        .to_string()
                })
                .collect::<std::collections::BTreeSet<_>>()
        };
        let base_owners = base(&self.owners_with_tuples);
        let base_unsafe = base(&self.unsafe_owners);
        TuplePlacementPlan {
            frame_safe: self.frame_safe,
            frame_safe_owners: base_owners.difference(&base_unsafe).cloned().collect(),
        }
    }
}

// 2026-12-22: isolate parallel owner costs without synchronizing workers.
// Sum elapsed intervals in owner order. They can overlap across threads,
// so only compare them with other worker totals, never with wall time.
#[derive(Default)]
struct OwnerTiming {
    work: crate::compiler_work::Work,
    clone: u128,
    build: u128,
    solve: u128,
    plan: u128,
    reduce: u128,
}

fn lap(clock: &mut Option<std::time::Instant>) -> u128 {
    let Some(last) = clock else { return 0 };
    let now = std::time::Instant::now();
    let elapsed = (now - *last).as_nanos();
    *last = now;
    elapsed
}

impl OwnerTiming {
    fn add(&mut self, other: Self) {
        self.work.add_owner(other.work);
        self.clone += other.clone;
        self.build += other.build;
        self.solve += other.solve;
        self.plan += other.plan;
        self.reduce += other.reduce;
    }

    fn report(self, roots: usize) {
        self.work.report_owners();
        eprintln!(
            "owner_timings roots={roots} clone={}us build={}us solve={}us plan={}us reduce={}us",
            self.clone / 1000,
            self.build / 1000,
            self.solve / 1000,
            self.plan / 1000,
            self.reduce / 1000
        );
    }
}

fn frame_summary(graph: &graph::Graph) -> FrameSummary {
    let mut summary = FrameSummary::default();
    let method_targets = graph
        .methods
        .values()
        .flatten()
        .cloned()
        .collect::<std::collections::BTreeSet<_>>();
    for name in &graph.built {
        summary.owners.insert(name.clone());
        collect_direct_frame_allocations(graph, name, &mut summary);
        collect_frame_calls(graph, name, &method_targets, &mut summary);
        collect_returned_frame_allocations(graph, name, &mut summary);
    }
    summary
}

fn collect_direct_frame_allocations(graph: &graph::Graph, name: &str, summary: &mut FrameSummary) {
    let mut direct = std::collections::BTreeSet::new();
    for node in graph.owner_allocations.get(name).into_iter().flatten() {
        if graph.image_nodes.contains(node) {
            continue;
        }
        match graph.allocation_sites.get(node) {
            Some(site) => {
                direct.insert(FrameAllocation::new(name, site.0));
            }
            None => {
                summary.unresolved.insert(name.to_string());
            }
        }
    }
    if !direct.is_empty() {
        summary.direct.insert(name.to_string(), direct);
    }
}

fn collect_frame_calls(
    graph: &graph::Graph,
    name: &str,
    method_targets: &std::collections::BTreeSet<String>,
    summary: &mut FrameSummary,
) {
    let Some(callees) = graph.frame_calls.get(name) else {
        return;
    };
    let mut direct = std::collections::BTreeSet::new();
    let mut inlined = std::collections::BTreeSet::new();
    for callee in callees {
        if is_inlined_member_target(callee, method_targets) {
            inlined.insert(callee.clone());
        } else {
            direct.insert(callee.clone());
        }
    }
    if !direct.is_empty() {
        summary.calls.insert(name.to_string(), direct);
    }
    if !inlined.is_empty() {
        summary.inline_calls.insert(name.to_string(), inlined);
    }
}

fn collect_returned_frame_allocations(
    graph: &graph::Graph,
    name: &str,
    summary: &mut FrameSummary,
) {
    let Some(callable) = graph.callables.get(name) else {
        return;
    };
    let reached = graph.reachable(graph.points[callable.result].iter());
    let mut returned = std::collections::BTreeSet::new();
    for node in &reached {
        if graph.image_nodes.contains(node) {
            continue;
        }
        let Some(owner) = graph.allocation_owner.get(node) else {
            continue;
        };
        match graph.allocation_sites.get(node) {
            Some(site) => {
                returned.insert(FrameAllocation::new(owner, site.0));
            }
            None => {
                summary.unresolved.insert(name.to_string());
            }
        }
    }
    if !returned.is_empty() {
        summary.returned.insert(name.to_string(), returned);
    }
}

fn solve_owner(
    index: &graph::Graph,
    owner: &str,
    timed: bool,
) -> (
    OwnerFacts,
    crate::analysis::reclamation::ReclamationPlan,
    (
        std::collections::BTreeSet<(String, u32)>,
        std::collections::BTreeSet<String>,
        std::collections::BTreeSet<String>,
    ),
    FrameSummary,
    std::collections::BTreeMap<String, DefId>,
    OwnerTiming,
) {
    let mut clock = timed.then(std::time::Instant::now);
    let work = timed.then(crate::compiler_work::Scope::start);
    let mut graph = index.clone();
    // 2026-12-27: only the ordered frame reducer consumes these IDs.
    // The declaration index supplies the common prefix. Record only new
    // specializations, whose names are absent from the callable registry.
    graph.owner_ids = Default::default();
    let clone = lap(&mut clock);
    graph
        .inexact_constants
        .extend(graph.callables[owner].params.iter().copied());
    graph.seed_incoming_storage(owner);
    walk::build_owner(&mut graph, owner);
    let build = lap(&mut clock);
    graph.solve();
    let solve = lap(&mut clock);
    let calls = call_graph::RootCalls::new(&graph);
    let tuple_placement = graph.tuple_placement_facts();
    let mut plan = graph.plan(&calls);
    // 2026-12-22: registration is append-only within a solve. A specialization
    // can add names that no sibling sees. Keep only the delta for the reducer.
    if graph.callables.len() != index.callables.len() {
        plan.known.extend(
            graph
                .callables
                .keys()
                .filter(|name| !index.callables.contains_key(*name))
                .cloned(),
        );
    }
    if std::env::var_os("BRIEV_DRIFT_DIR").is_some() {
        eprintln!(
            "ABSORB owner={owner} barriers={:?} escape={:?} unsupported={:?} publishers={:?}",
            plan.barriers, plan.escape_barriers, graph.unsupported, graph.incoming_store_owners
        );
    }
    let frame_summary = frame_summary(&graph);
    // 2026-12-14 (#236, #250): carry only the resolved components
    // and built names to the ordered reducer. Keep IDs root-local
    // until the reducer interns components across independent roots.
    let dependencies = (calls.dependencies(), graph.built);
    let owner_ids = std::sync::Arc::unwrap_or_clone(graph.owner_ids);
    debug_assert!(
        owner_ids
            .keys()
            .all(|key| !index.owner_ids.contains_key(key))
    );
    let facts = RootFacts {
        allocating: graph
            .owner_allocations
            .into_keys()
            .filter(|name| !index.owner_allocations.contains_key(name))
            .collect(),
        dependencies,
        default_encoding_targets: graph.default_encoding_targets,
        publish_exports: graph.publish_exports,
        publish_uncovered: graph.publish_uncovered,
    };
    let plan_time = lap(&mut clock);
    (
        facts,
        plan,
        tuple_placement,
        frame_summary,
        owner_ids,
        OwnerTiming {
            work: work.map(|scope| scope.counts()).unwrap_or_default(),
            clone,
            build,
            solve,
            plan: plan_time,
            reduce: 0,
        },
    )
}

/// HIR mirror of `analysis::reclamation::analyze`: register, build each body
/// owner on a fresh graph clone, solve, absorb into one plan.
pub fn analyze(
    program: &HirProgram,
    items: &[crate::ast::TopLevel],
    universe: Option<&crate::type_universe::TypeUniverse>,
) -> crate::analysis::reclamation::ReclamationPlan {
    let index = declaration_index(program, items, universe);
    solve_registered(program, &index)
}

use crate::analysis::reclamation::{ReclamationPlan, overwrite_loop};

/// Keep the declaration index tied to its source revision until release insertion.
pub(crate) struct Registered<'a> {
    index: graph::Graph,
    program: &'a HirProgram,
    items: &'a [crate::ast::TopLevel],
}

impl<'a> Registered<'a> {
    pub(crate) fn new(
        program: &'a HirProgram,
        items: &'a [crate::ast::TopLevel],
        universe: Option<&crate::type_universe::TypeUniverse>,
    ) -> Self {
        Self {
            index: declaration_index(program, items, universe),
            program,
            items,
        }
    }

    pub(crate) fn solve(&self) -> ReclamationPlan {
        solve_registered(self.program, &self.index)
    }

    pub(crate) fn solve_with_placements(&self) -> (ReclamationPlan, TuplePlacementPlan) {
        solve_registered_with_placements(self.program, &self.index)
    }

    pub(crate) fn solve_with_plans(
        &self,
    ) -> (ReclamationPlan, TuplePlacementPlan, RegionFrameFacts) {
        solve_registered_with_plans(self.program, &self.index)
    }

    pub(crate) fn overwrite_loops(&self, plan: &ReclamationPlan) -> overwrite_loop::Plan {
        overwrite::analyze(self.program, &self.index, self.items, plan)
    }
}

fn declaration_index(
    program: &HirProgram,
    items: &[crate::ast::TopLevel],
    universe: Option<&crate::type_universe::TypeUniverse>,
) -> graph::Graph {
    let mut index = graph::Graph::default();
    if let Some(universe) = universe {
        index.universe = std::sync::Arc::new(universe.clone());
    }
    // 2026-11-12 (drift fix): register protocol defs into the casting graph —
    // the AST analyze does this, and without it CStr→String cast lanes are
    // invisible (find_path returns None), causing spurious barriers.
    for item in items {
        if let crate::ast::TopLevel::ProtocolDef(protocol) = item {
            std::sync::Arc::make_mut(&mut index.casts).register_protocol_def(protocol);
        }
    }
    // 2026-12-05 (#223): mirror of the AST iteration-region prerequisite.
    *std::sync::Arc::make_mut(&mut index.self_tail) =
        crate::hir::tail_recursion::build_tail_recursion_plan(program)
            .defns
            .into_iter()
            .filter(|(_, class)| {
                *class == crate::analysis::tail_recursion::TailRecursionClass::TailRecursive
            })
            .map(|(name, _)| name)
            .collect();
    walk::register(&mut index, program);
    index
}

fn solve_registered(program: &HirProgram, index: &graph::Graph) -> ReclamationPlan {
    solve_registered_with_placements(program, index).0
}

fn solve_registered_with_placements(
    program: &HirProgram,
    index: &graph::Graph,
) -> (ReclamationPlan, TuplePlacementPlan) {
    let (plan, placements, _) = solve_registered_with_plans(program, index);
    (plan, placements)
}

fn solve_registered_with_plans(
    program: &HirProgram,
    index: &graph::Graph,
) -> (ReclamationPlan, TuplePlacementPlan, RegionFrameFacts) {
    let initializer = initializer_privacy(index);
    let owners: Vec<_> = index.bodies.keys().cloned().collect();
    let mut result = crate::analysis::reclamation::ReclamationPlan::default();
    let mut placement = PlacementAccumulator::default();
    let mut accumulator = Accumulator::default();
    let mut frames = FrameSummary::default();
    let mut frame_owner_ids = std::collections::BTreeMap::new();
    // 2026-12-22: each root starts with the same declarations, so copying
    // them into every partial plan made the ordered merge quadratic. Preserve
    // the empty union when there are no roots. Revisit if roots can unregister
    // an indexed callable instead of only adding specializations.
    if !owners.is_empty() {
        frame_owner_ids.clone_from(index.owner_ids.as_ref());
        result.known.extend(index.callables.keys().cloned());
        // Registered return images contribute to every root. Seed their
        // owners once, retaining the zero-root case and specialization delta.
        accumulator
            .allocating
            .extend(index.owner_allocations.keys().cloned());
    }
    let timed =
        std::env::var_os("BRIEV_PHASE_TIMINGS").as_deref() == Some(std::ffi::OsStr::new("1"));
    let mut total = OwnerTiming::default();
    crate::analysis::reclamation::owner_jobs::for_each_ordered(
        &owners,
        |owner| solve_owner(index, owner, timed),
        |owner, (facts, plan, tuple_facts, frame_facts, owner_ids, mut timing)| {
            let mut clock = timed.then(std::time::Instant::now);
            placement.absorb(tuple_facts);
            frames.absorb(frame_facts);
            frame_owner_ids.extend(owner_ids);
            accumulator.absorb(owner, facts, plan, &mut result);
            if timed {
                timing.reduce = lap(&mut clock);
                total.add(timing);
            }
        },
    );
    if timed {
        total.report(owners.len());
    }
    let placement = placement.finish();
    accumulator.reclassify_safe_publishers(&mut result);
    // 2026-12-06 (escape partitioning): mirror of the AST publisher demotion.
    result.barriers.retain(|name| {
        !(accumulator.publish_exports.contains_key(name)
            && !accumulator.publish_uncovered.contains(name)
            && accumulator.publish_only.contains(name)
            && !accumulator.escape_barriers.contains(name))
    });
    result.publish_exports = std::mem::take(&mut accumulator.publish_exports);
    // 2026-12-04 (escape-partitioned ownership): mirror of the AST union — a
    // callable proven a transfer region in its own root is never a barrier.
    result
        .barriers
        .retain(|name| !accumulator.own_transfer.contains(name));
    result
        .regions
        .retain(|owner| !result.barriers.contains(owner));
    result.closed_regions = std::mem::take(&mut accumulator.closed_regions);
    result
        .closed_regions
        .retain(|owner| result.regions.contains(owner));
    // 2026-12-05 (#223): mirror of the AST iteration fact union.
    result.iteration_regions = std::mem::take(&mut accumulator.iteration_regions);
    result
        .iteration_regions
        .retain(|owner| result.regions.contains(owner));
    result.initializer_reclamation_private = initializer.reclaimable;
    result.ownership_errors = initializer.errors;
    let settlement = FrameSettlement {
        entry_nodes: &index.entry_nodes,
        closed_initializer: closed_initializers(program),
    };
    let evidence = settle_frame_plan(settlement, &mut result, accumulator, &frames);
    let frame_facts = region_frame_facts(&evidence, &frame_owner_ids, &result);
    (result, placement, frame_facts)
}

struct FrameSettlement<'a> {
    entry_nodes: &'a std::collections::BTreeSet<String>,
    closed_initializer: bool,
}

fn settle_frame_plan(
    settlement: FrameSettlement<'_>,
    result: &mut ReclamationPlan,
    accumulator: Accumulator,
    frames: &FrameSummary,
) -> FrameInheritanceEvidence {
    result.classify_entry(
        settlement.entry_nodes,
        || settlement.closed_initializer,
        result.initializer_reclamation_private,
    );
    let evidence = crate::analysis::reclamation::settle_frame_inheritance(
        result,
        frames,
        settlement.entry_nodes,
    );
    result
        .regions
        .retain(|owner| !settlement.entry_nodes.contains(owner));
    result
        .closed_regions
        .retain(|owner| result.regions.contains(owner));
    result
        .transfer_returns
        .retain(|owner| result.regions.contains(owner));
    result
        .iteration_regions
        .retain(|owner| result.regions.contains(owner));
    result
        .frame_elided
        .retain(|owner| owner == "main" || result.regions.contains(owner));
    accumulator.finish_mutating(result);
    crate::analysis::reclamation::assert_plan_soundness(result);
    evidence
}

fn region_frame_facts(
    evidence: &FrameInheritanceEvidence,
    owner_ids: &std::collections::BTreeMap<String, DefId>,
    plan: &ReclamationPlan,
) -> RegionFrameFacts {
    let mut facts = RegionFrameFacts {
        empty_names: plan.frame_elided.clone(),
        ..RegionFrameFacts::default()
    };
    for name in &evidence.known_owners {
        if evidence.proven_empty(name) && !plan.barriers.contains(name) {
            facts.empty_names.insert(name.clone());
        }
    }
    for name in &evidence.known_owners {
        let owner = owner_ids.get(name).copied().or_else(|| {
            name.split_once('$')
                .and_then(|(base, _)| owner_ids.get(base).copied())
        });
        let Some(owner) = owner else {
            continue;
        };
        facts.known.insert(owner);
        if evidence.unresolved.contains(name) {
            facts.unknown.insert(owner);
        }
        let sites = evidence
            .inheriting
            .get(name)
            .into_iter()
            .flatten()
            .map(|site| NodeId(site.site))
            .collect::<std::collections::BTreeSet<_>>();
        facts.allocations.entry(owner).or_default().extend(sites);
    }
    facts
}

/// Prove process-global initializer ownership from the HIR program graph.
/// This mirrors `analysis::reclamation::initializer_privacy` and is the
/// authoritative proof for the HIR reclamation plan; the AST plan has its own
/// copy so both frontends can be compared by the parity gate.
fn initializer_privacy(index: &graph::Graph) -> GlobalInitializerAnalysis {
    if index.initializer_unprovable || index.initializer_expressions.is_empty() {
        return GlobalInitializerAnalysis::default();
    }
    if !initializer_expressions_are_provable(index) {
        return GlobalInitializerAnalysis::default();
    }
    let graph = initializer_analysis_graph(index);
    let allocations = initializer_allocations(&graph);
    if allocations.is_empty() {
        return GlobalInitializerAnalysis::default();
    }
    let escaped = initializer_escaped(&graph, &allocations);
    let errors = initializer_foreign_errors(&graph, &allocations);
    GlobalInitializerAnalysis {
        reclaimable: !escaped && errors.is_empty(),
        errors,
    }
}

fn initializer_expressions_are_provable(index: &graph::Graph) -> bool {
    let mut direct_allocation = false;
    for (_, ty, expr) in index.initializer_expressions.iter() {
        if initializer_type_is_scalar(ty.as_ref(), &index.universe)
            || initializer_is_static_literal(expr)
        {
            continue;
        }
        if !initializer_is_direct_allocation(expr) {
            // A non-scalar initializer whose provenance is a call, alias, or
            // destructuring is not yet proven. Leave the historical suspend
            // boundary in place rather than reclaiming storage that may be
            // returned from an unmodelled call.
            return false;
        }
        direct_allocation = true;
    }
    direct_allocation
}

fn initializer_analysis_graph(index: &graph::Graph) -> graph::Graph {
    let mut graph = index.clone();
    graph.initializer_proof = true;
    let owners: Vec<_> = index.bodies.keys().cloned().collect();
    for owner in &owners {
        graph.seed_incoming_storage(owner);
    }
    for owner in &owners {
        walk::build_owner(&mut graph, owner);
    }
    walk::build_global_initializers(&mut graph);
    graph.solve();
    graph
}

fn initializer_allocations(graph: &graph::Graph) -> std::collections::BTreeSet<usize> {
    graph
        .owner_allocations
        .get(GLOBAL_INIT_OWNER)
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .collect()
}

fn initializer_escaped(
    graph: &graph::Graph,
    allocations: &std::collections::BTreeSet<usize>,
) -> bool {
    let mut external = graph.escaped.clone();
    if let Some(sink) = graph.globals.get("$external") {
        external.extend(graph.points[*sink].iter());
    }
    allocations
        .iter()
        .any(|allocation| external.contains(allocation))
}

fn initializer_foreign_errors(
    graph: &graph::Graph,
    allocations: &std::collections::BTreeSet<usize>,
) -> Vec<String> {
    let mut errors = Vec::new();
    for usage in &graph.unannotated_foreign_args {
        if graph.points[usage.arg]
            .iter()
            .any(|node| allocations.contains(&node))
        {
            errors.push(format!(
                "frgn '{}' parameter '{}' receives process-global initializer storage in '{}' — declare that parameter `borrow` if the foreign function does not retain it, or `consume` if ownership transfers",
                usage.callee, usage.param_name, usage.owner
            ));
        }
    }
    errors.sort();
    errors.dedup();
    errors
}

fn initializer_is_static_literal(expr: &super::expr::HirExpr) -> bool {
    use super::expr::{HirExprKind, HirLiteral};
    matches!(
        &expr.kind,
        HirExprKind::Literal(
            HirLiteral::Bytes(_)
                | HirLiteral::Int(_)
                | HirLiteral::Char(_)
                | HirLiteral::TaggedInt(_, _)
                | HirLiteral::TaggedBytes(_, _)
                | HirLiteral::Bool(_)
                | HirLiteral::Float(_)
        )
    )
}

fn initializer_is_direct_allocation(expr: &super::expr::HirExpr) -> bool {
    use super::expr::HirExprKind;
    match &expr.kind {
        HirExprKind::Cast { inner, .. } => initializer_is_direct_allocation(inner),
        HirExprKind::List(_)
        | HirExprKind::StructLiteral { .. }
        | HirExprKind::Tuple(_)
        | HirExprKind::Slice { .. }
        | HirExprKind::AddrOf(_) => true,
        HirExprKind::Call { callee, .. } => matches!(
            callee.as_str(),
            "Malloc#"
                | "Alloc#"
                | "StringConcat#"
                | "StringBitAnd#"
                | "StringBitOr#"
                | "StringBitXor#"
        ),
        _ => false,
    }
}

#[derive(Default)]
struct Accumulator {
    dependencies: call_graph::Dependencies,
    allocating: std::collections::BTreeSet<String>,
    publish_only: std::collections::BTreeSet<String>,
    escape_barriers: std::collections::BTreeSet<String>,
    publish_sites: std::collections::BTreeMap<String, Vec<bool>>,
    closed_regions: std::collections::BTreeSet<String>,
    /// 2026-12-04: callables proven transfer regions in their OWN root (mirror
    /// of the AST accumulator field).
    own_transfer: std::collections::BTreeSet<String>,
    /// 2026-12-05: callables proven iteration regions in their OWN root.
    iteration_regions: std::collections::BTreeSet<String>,
    /// 2026-12-06: mirror of the AST accumulator — per-publisher exported
    /// parameter indices and owners with uncovered stores.
    publish_exports: std::collections::BTreeMap<String, std::collections::BTreeSet<usize>>,
    publish_uncovered: std::collections::BTreeSet<String>,
}

impl Accumulator {
    fn absorb(
        &mut self,
        owner: &str,
        facts: OwnerFacts,
        plan: crate::analysis::reclamation::ReclamationPlan,
        result: &mut crate::analysis::reclamation::ReclamationPlan,
    ) {
        self.allocating.extend(facts.allocating);
        let (dependencies, built) = facts.dependencies;
        self.dependencies.absorb(dependencies, &built);
        if plan.regions.contains(owner) {
            result.regions.insert(owner.to_string());
        }
        if plan.transfer_returns.contains(owner) {
            self.own_transfer.insert(owner.to_string());
        }
        if plan.closed_regions.contains(owner) {
            self.closed_regions.insert(owner.to_string());
        }
        if plan.iteration_regions.contains(owner) {
            self.iteration_regions.insert(owner.to_string());
        }
        result.transfer_returns.extend(plan.transfer_returns);
        self.publish_only.extend(plan.publish_only);
        self.escape_barriers.extend(plan.escape_barriers);
        for (publisher, sites) in plan.publish_sites {
            self.publish_sites
                .entry(publisher)
                .or_default()
                .extend(sites);
        }
        result.known.extend(plan.known);
        result
            .default_encoding_targets
            .extend(facts.default_encoding_targets);
        // 2026-12-05 (#220 R1): mirror the AST absorb — merge the whole
        // reason map so the accumulated plan stays consistent with
        // `result.barriers`; the first barrier reason wins, otherwise the first
        // reason in sorted-owner order.
        crate::analysis::reclamation::merge_barrier_reasons(
            &mut result.barriers,
            &mut result.reasons,
            plan.barriers,
            plan.reasons,
        );
        for (publisher, indices) in facts.publish_exports {
            self.publish_exports
                .entry(publisher)
                .or_default()
                .extend(indices);
        }
        self.publish_uncovered.extend(facts.publish_uncovered);
    }

    fn reclassify_safe_publishers(
        &self,
        result: &mut crate::analysis::reclamation::ReclamationPlan,
    ) {
        let safe: std::collections::BTreeSet<String> = self
            .publish_sites
            .iter()
            .filter(|(_, sites)| !sites.is_empty() && sites.iter().all(|safe| *safe))
            .map(|(publisher, _)| publisher.clone())
            .collect();
        result.barriers.retain(|name| {
            !(safe.contains(name)
                && self.publish_only.contains(name)
                && !self.escape_barriers.contains(name))
        });
    }

    fn finish_mutating(self, result: &mut crate::analysis::reclamation::ReclamationPlan) {
        let mut allocating = self.allocating;
        allocating.extend(result.regions.iter().cloned());
        allocating.extend(result.barriers.iter().cloned());
        result.mutating = self.dependencies.mutating(&allocating);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 2026-12-05 (#220 R1): the HIR plan must pass the same counter-check
    /// as the AST plan — both walkers share one soundness post-pass, so a
    /// barrier seeded without a reason on either side fails the build.
    #[test]
    fn hir_barrier_without_reason_is_a_soundness_failure() {
        let mut plan = crate::analysis::reclamation::ReclamationPlan::default();
        plan.barriers.insert("mystery".into());
        assert!(plan.reasons.is_empty());
        assert!(
            std::panic::catch_unwind(|| crate::analysis::reclamation::assert_plan_soundness(&plan))
                .is_err()
        );
    }

    fn hir(src: &str) -> HirProgram {
        let tokens = crate::lexer::tokenize(src).expect("tokenize");
        let mut parser = crate::parser::Parser::new(tokens, src);
        crate::hir::lower_program(&parser.parse_program().expect("parse"))
    }

    fn ast(src: &str) -> bool {
        let tokens = crate::lexer::tokenize(src).expect("tokenize");
        let mut parser = crate::parser::Parser::new(tokens, src);
        let items = parser.parse_program().expect("parse");
        crate::analysis::reclamation::closed_initializers_for_test(&items)
    }

    fn parity(src: &str) {
        assert_eq!(
            closed_initializers(&hir(src)),
            ast(src),
            "drift for:\n{src}"
        );
    }

    #[test]
    fn literal_globals_are_closed() {
        parity("let a: Int = 1;\nlet b: Bool = false;\nlet c: Float = 1.5;\nlet d: Char = 'x';\n");
    }

    #[test]
    fn state_and_non_literal_globals_are_open() {
        parity("state let n: Int = 0;\n");
        parity("let xs: List<Int> = [1, 2];\n");
        parity("let n: Int = compute();\ndefn compute() -> Int { term 1; };\n");
    }

    fn facts_hir(src: &str) -> RegistrationFacts {
        registration_facts(&hir(src))
    }
    fn facts_ast(src: &str) -> RegistrationFacts {
        let tokens = crate::lexer::tokenize(src).expect("tokenize");
        let mut parser = crate::parser::Parser::new(tokens, src);
        let items = parser.parse_program().expect("parse");
        crate::analysis::reclamation::registration_facts_for_test(&items)
    }
    fn parity_facts(src: &str) {
        assert_eq!(facts_hir(src), facts_ast(src), "registration drift:\n{src}");
    }

    #[test]
    fn registration_matches_ast_for_callables() {
        parity_facts(
            "defn plain(a: Int) -> Int { term a; };\n\
             export defn exported(a: Int) -> Int { term a; };\n\
             defn generic<T>(x: T) -> T { term x; };\n\
             node reactive [true][true] { term; };\n\
             async txn waiting [true][true] { term; };",
        );
    }

    #[test]
    fn registration_matches_ast_for_enum_constructors() {
        parity_facts("enum Mode { Active(Int), Idle };");
    }

    #[test]
    fn registration_matches_ast_for_methods_and_user_operators() {
        parity_facts(
            "defn add_impl(a: Int, b: Int) -> Int { term a + b; };\n\
             obj Box { value: Int; defn get(b: Box) -> Int { term b.value; };\n\
                        op Add: add_impl(#Lh, #Rh); };",
        );
    }

    #[test]
    fn registration_matches_ast_for_implicit_receiver_methods() {
        // 2026-12-06: an implicit-receiver member registers a synthetic
        // callable with the receiver as params[0], in both walks.
        parity_facts(
            "obj P { event: String; defn set_event(v: String) [true][event == v] { event = v; };\n\
                       defn ping() -> Int { term 1; }; };",
        );
    }

    #[test]
    fn plan_matches_ast_for_implicit_receiver_methods() {
        plan_parity(
            "obj P { event: String;\n\
                 defn set_event(v: String) [true][event == v] { event = v; };\n\
             };\n\
             defn fill(p: P, s: String) -> Void { p.set_event(s); term; };\n\
             defn local_only() -> Int {\n\
                 let q: P = P { event: \"\" };\n\
                 q.set_event(\"x\" + q.event);\n\
                 term q.event::Length;\n\
             };",
        );
    }

    #[test]
    fn plan_matches_ast_for_call_images() {
        // 2026-12-06: a call image reaching global storage must not bar its
        // owner in either walk.
        plan_parity(
            "let held: Int = 0;\n\
             defn forward(x: Ptr) -> Ptr { term x; };\n\
             defn store(x: Ptr) -> Void { held = forward(x) as Int; term; };",
        );
    }

    #[test]
    fn constraint_parity_for_growing_implicit_member() {
        constraint_parity(
            "coll obj MyList { data: Ptr<Int>; };\n\
             obj Ledger {\n\
                 items: MyList;\n\
                 defn put(e: Int) { items <- e; };\n\
             };\n\
             let ledger: Ledger = 0;\n\
             let done: Bool = false;\n\
             node go [done == false][done == true] {\n\
                 ledger.put(1);\n\
                 done = true;\n\
                 term;\n\
             };",
        );
    }

    #[test]
    fn plan_matches_ast_for_growing_implicit_member() {
        // Reproduces the `test_foreach_over_pooled_member_list` /
        // `ARROW_PUSH_POOLED_MEMBER_SRC` drift: an implicit-receiver member
        // that grows its field (`items <- e`).
        plan_parity(
            "coll obj MyList { data: Ptr<Int>; };\n\
             obj Ledger {\n\
                 items: MyList;\n\
                 defn put(e: Int) { items <- e; };\n\
             };\n\
             let ledger: Ledger = 0;\n\
             let done: Bool = false;\n\
             node go [done == false][done == true] {\n\
                 ledger.put(1);\n\
                 done = true;\n\
                 term;\n\
             };",
        );
    }

    #[test]
    fn plan_matches_ast_for_publisher_exports() {
        // 2026-12-06: the entry-export facts and the demotion must agree
        // across the AST and HIR walks.
        plan_parity(
            "obj St { request: String; count: Int;\n\
                 defn set_request(v: String) [true][request == v] { request = v; };\n\
                 defn append(a: String, b: String) [true][request == a] { request = a + b; };\n\
                 defn set_count(v: Int) [true][count == v] { count = v; };\n\
             };\n\
             defn store_it(st: St, s: String, n: Int) -> Void {\n\
                 st.set_request(s); st.append(s, s); st.set_count(n); term;\n\
             };",
        );
    }

    #[test]
    fn constraint_parity_for_implicit_receiver_methods() {
        constraint_parity(
            "obj P { event: String;\n\
                 defn set_event(v: String) [true][event == v] { event = v; };\n\
             };\n\
             defn fill(p: P, s: String) -> Void { p.set_event(s); term; };",
        );
    }

    #[test]
    fn registration_matches_ast_for_globals() {
        parity_facts(
            "let a: Int = 1;\nstate let n: Int = 0;\nconst C: Int = 3;\n\
             defn f(a: Int) -> Int { term a; };",
        );
    }

    #[test]
    fn no_globals_is_closed() {
        parity("defn f() -> Int { term 1; };\n");
    }

    fn constraint_parity(src: &str) {
        let tokens = crate::lexer::tokenize(src).expect("tokenize");
        let mut parser = crate::parser::Parser::new(tokens, src);
        let items = parser.parse_program().expect("parse");
        let mut casts = crate::casting::graph::CastingGraph::new();
        for item in &items {
            if let crate::ast::TopLevel::ProtocolDef(protocol) = item {
                casts.register_protocol_def(protocol);
            }
        }
        let expected = crate::analysis::reclamation::constraints_for_test(&items, None);
        let actual = constraints_for_test(&crate::hir::lower_program(&items), None, Some(&casts));
        assert_eq!(
            actual, expected,
            "constraint drift:\n{src}\n--- AST ---\n{expected:#?}\n--- HIR ---\n{actual:#?}"
        );
    }

    fn plan_parity(src: &str) -> crate::analysis::reclamation::ReclamationPlan {
        let tokens = crate::lexer::tokenize(src).expect("tokenize");
        let mut parser = crate::parser::Parser::new(tokens, src);
        let items = parser.parse_program().expect("parse");
        let live: std::collections::HashSet<String> = items
            .iter()
            .filter_map(|item| match item {
                crate::ast::TopLevel::Definition(d) => Some(d.name.clone()),
                crate::ast::TopLevel::Transaction(t) => Some(t.name.clone()),
                _ => None,
            })
            .collect();
        let expected = crate::analysis::reclamation::analyze(&items, &live, None);
        let actual = analyze(&crate::hir::lower_program(&items), &items, None);
        assert_eq!(actual, expected, "plan drift:\n{src}");
        actual
    }

    #[test]
    fn scalar_width_cast_does_not_barrier_explicit_beginprogram_entry() {
        let positive = r#"
            node entry [beginprogram][true] {
                let value: Int = 1;
                let widened: Int64 = value as Int64;
                let pointer: Ptr = Malloc#(32);
                Store#(pointer, widened as Int, 8);
                endprogram;
            };
        "#;
        let plan = plan_parity(positive);
        assert!(plan.entry_region, "{plan:?}");

        let negative = r#"
            node entry [beginprogram][true] {
                let value: Int = 1;
                let widened: Int64 = value as Int64;
                let pointer: Ptr = Malloc#(32);
                Store#(pointer, widened as Int, 8);
                unknown_user_call(pointer);
                endprogram;
            };
        "#;
        let plan = plan_parity(negative);
        assert!(!plan.entry_region, "{plan:?}");
    }

    #[test]
    fn returning_an_address_through_a_width_cast_keeps_the_allocation_live() {
        let plan = plan_parity(
            r#"
            defn create() -> Int64 {
                let value: Ptr = Malloc#(32);
                term (value as Int) as Int64;
            };
        "#,
        );
        assert!(plan.known.contains("create"));
        assert!(!plan.regions.contains("create"), "{plan:?}");
    }

    #[test]
    fn plan_matches_ast_for_private_global_initializer() {
        // #254: the HIR-native initializer proof must classify a directly
        // allocated process-global initializer exactly like the AST proof.
        plan_parity("let queue: List<Int> = [17];\n");
    }

    #[test]
    fn plan_matches_ast_for_named_syscall_borrowing() {
        // 2026-12-11: the portable `SysCall#("Read", …)` spelling borrows its
        // buffers, and the unlisted name stays capturing. The AST test proves the
        // verdict; this proves the HIR walker reaches it too, so the two lanes
        // cannot drift on the new constraint.
        plan_parity(
            r#"
            defn borrowed(fd: Int) -> Int {
                let buffer: Ptr = Malloc#(32);
                term SysCall#("Read",fd,buffer,32);
            };
            defn capturing(fd: Int) -> Int {
                let buffer: Ptr = Malloc#(32);
                term SysCall#("IoCtl",fd,buffer,32);
            };
        "#,
        );
    }

    #[test]
    fn plan_matches_ast_for_iteration_regions() {
        // 2026-12-05 (#223): a direct self-tail recursion that drops a fresh
        // value is an iteration region (the tail-loop lowering is the
        // iteration-boundary consumer). Both walks must classify it alike.
        let plan = plan_parity(
            "defn drop_at(i: Int, n: Int, sink: Int)\n\
                 [i >= 0 && n >= 0][term >= i]\n\
                 -> Int\n\
             {\n\
                 when i >= n { term i; };\n\
                 let p: Ptr = Malloc#(32);\n\
                 Store#(p, 7, 8);\n\
                 term drop_at(i + 1, n, sink + (Load#(p, 8) as Int));\n\
             };",
        );
        // Positive floor: the direct allocation really adopts into the loop
        // frame, so it must remain an iteration region and keep its frame.
        assert!(plan.iteration_regions.contains("drop_at"), "{plan:?}");
        assert!(!plan.frame_elided.contains("drop_at"), "{plan:?}");
    }

    #[test]
    fn a_child_region_does_not_keep_a_self_tail_frame() {
        // Forced negative control for the region/lifetime fact. `step` owns
        // and releases its own allocation, so the caller's per-iteration frame
        // has nothing to adopt and must disappear.
        let src = r#"
            defn step(x: Int) -> Int {
                let p: Ptr = Malloc#(8);
                Store#(p, x, 8);
                term Load#(p, 8);
            };
            defn loop(i: Int) -> Int {
                when i <= 0 { term 0; };
                let value: Int = step(i);
                term loop(i - 1);
            };
        "#;
        let plan = plan_parity(src);
        assert!(plan.regions.contains("step"), "{plan:?}");
        assert!(!plan.regions.contains("loop"), "{plan:?}");
        assert!(!plan.iteration_regions.contains("loop"), "{plan:?}");
        assert_eq!(
            plan.reasons.get("loop").map(String::as_str),
            Some("recursive region needs an iteration-boundary consumer")
        );

        let (program, _plan, facts) = placed_plan(src);
        let loop_id = program
            .callables
            .iter()
            .find(|callable| callable.name == "loop")
            .expect("loop callable")
            .id;
        assert_eq!(
            facts
                .allocations_for_callable(loop_id)
                .map(|sites| sites.len()),
            Some(0),
            "the HIR fact must retain the proven-empty allocation set: {facts:?}"
        );
        assert!(facts.is_proven_empty("loop"), "{facts:?}");
    }

    #[test]
    fn an_inheriting_callee_keeps_the_self_tail_frame() {
        // Forced positive failure: `make` returns its raw allocation, so it is
        // not a region or barrier. Its allocation adopts into `loop`'s frame
        // and the iteration region (with its frame) must return.
        let src = r#"
            defn make(x: Int) -> Ptr {
                let p: Ptr = Malloc#(8);
                Store#(p, x, 8);
                term p;
            };
            defn loop(i: Int) -> Int {
                when i <= 0 { term 0; };
                let p: Ptr = make(i);
                Store#(p, i, 8);
                term loop(i - 1);
            };
        "#;
        let plan = plan_parity(src);
        assert!(plan.iteration_regions.contains("loop"), "{plan:?}");
        assert!(!plan.frame_elided.contains("loop"), "{plan:?}");

        let (program, _plan, facts) = placed_plan(src);
        let loop_id = program
            .callables
            .iter()
            .find(|callable| callable.name == "loop")
            .expect("loop callable")
            .id;
        assert!(
            facts
                .allocations_for_callable(loop_id)
                .is_some_and(|sites| !sites.is_empty()),
            "the HIR fact must name the inherited allocation: {facts:?}"
        );
    }

    #[test]
    fn inlined_member_allocation_keeps_the_caller_frame() {
        // Concrete member bodies are inlined by the emitter, so their
        // allocation adopts into the caller even when the standalone member
        // is itself classified as a region.
        let src = r#"
            obj Box {
                v: Int;
                defn take(b: Box, x: Int) -> Int {
                    let p: Ptr = Malloc#(8);
                    Store#(p, x, 8);
                    term Load#(p, 8);
                };
            };
            defn run(b: Box, x: Int) -> Int { term b.take(x); };
        "#;
        let plan = plan_parity(src);
        assert!(plan.regions.contains("run"), "{plan:?}");
        assert!(!plan.frame_elided.contains("run"), "{plan:?}");

        let (program, _plan, facts) = placed_plan(src);
        let run = program
            .callables
            .iter()
            .find(|callable| callable.name == "run")
            .expect("run callable");
        assert!(
            facts
                .allocations_for_callable(run.id)
                .is_some_and(|sites| !sites.is_empty()),
            "inlined member allocation must keep run's frame: {facts:?}"
        );
    }

    #[test]
    fn frame_facts_are_keyed_by_def_id_and_expression_node_id() {
        let src = r#"
            defn local(x: Int) -> Int {
                let p: Ptr = Malloc#(8);
                Store#(p, x, 8);
                term Load#(p, 8);
            };
        "#;
        let (program, _plan, facts) = placed_plan(src);
        let local = program
            .callables
            .iter()
            .find(|callable| callable.name == "local")
            .expect("local callable");
        let sites = facts
            .allocations_for_callable(local.id)
            .expect("the callable's frame fact is known");
        assert!(!sites.is_empty(), "{facts:?}");
        let mut expression_ids = std::collections::BTreeSet::new();
        crate::hir::expr_walk::walk_stmts(&local.body.statements, &mut |expr| {
            expression_ids.insert(expr.id);
        });
        assert!(
            sites.iter().all(|site| expression_ids.contains(site)),
            "allocation identities must be HIR expression NodeIds: {facts:?}"
        );
    }

    fn placed_plan(src: &str) -> (HirProgram, ReclamationPlan, RegionFrameFacts) {
        let tokens = crate::lexer::tokenize(src).expect("tokenize");
        let mut parser = crate::parser::Parser::new(tokens, src);
        let items = parser.parse_program().expect("parse");
        let program = crate::hir::lower_program(&items);
        let (plan, _placements, facts) = Registered::new(&program, &items, None).solve_with_plans();
        (program, plan, facts)
    }

    #[test]
    fn overlapping_allocations_need_independent_escape_checks() {
        let plan = plan_parity(
            r#"
            defn private_pair() -> Int {
                let first: Ptr = Malloc#(32);
                let alias: Ptr = PtrAdd#(first, 8);
                let second: Ptr = Malloc#(32);
                Store#(alias, 7, 8);
                Store#(second, 11, 8);
                term Load#(alias, 8) + Load#(second, 8);
            }
            defn escaping_pair() -> Ptr {
                let first: Ptr = Malloc#(32);
                let alias: Ptr = PtrAdd#(first, 8);
                let second: Ptr = Malloc#(32);
                Store#(second, 11, 8);
                term alias;
            }
            "#,
        );
        assert!(plan.regions.contains("private_pair"), "{plan:?}");
        assert!(!plan.regions.contains("escaping_pair"), "{plan:?}");
        assert!(plan.barriers.contains("escaping_pair"), "{plan:?}");
    }

    #[test]
    fn pointer_offsets_preserve_the_base_allocation() {
        let source = r#"
defn read_byte(base: Ptr, offset: Int) -> Int {
    term Load#(PtrAdd#(base, offset), 1);
}
defn read_word(base: Int, offset: Int) -> Int {
    term Load#(PtrSub#(base, offset), 2);
}
defn local() -> Int {
    let base: Ptr = Malloc#(32);
    let offset = PtrAdd#(base, 8);
    Store#(offset, 42, 8);
    term Load#(offset, 8);
}
defn escape() -> Ptr {
    let base: Ptr = Malloc#(32);
    term PtrAdd#(base, 8);
}
"#;
        plan_parity(source);
        let tokens = crate::lexer::tokenize(source).unwrap();
        let items = crate::parser::Parser::new(tokens, source)
            .parse_program()
            .unwrap();
        let plan = analyze(&crate::hir::lower_program(&items), &items, None);
        for name in ["read_byte", "read_word"] {
            assert!(plan.known.contains(name), "{plan:#?}");
            assert!(!plan.regions.contains(name), "{plan:#?}");
        }
        assert!(plan.regions.contains("local"), "{plan:#?}");
        assert!(plan.barriers.contains("escape"), "{plan:#?}");
        assert!(!plan.transfer_returns.contains("escape"), "{plan:#?}");
    }

    #[test]
    fn conditionally_escaping_alias_blocks_region_release() {
        let plan = plan_parity(
            r#"
            defn guarded_pair(flag: Bool) -> Int {
                let first: Ptr = Malloc#(32);
                let first_alias: Ptr = PtrAdd#(first, 8);
                let second: Ptr = Malloc#(32);
                let second_alias: Ptr = PtrAdd#(second, 8);
                when flag {
                    unknown_user_call(first_alias);
                };
                Store#(second_alias, 2, 8);
                term Load#(second_alias, 8);
            }
        "#,
        );
        assert!(!plan.regions.contains("guarded_pair"), "{plan:?}");
        assert!(plan.barriers.contains("guarded_pair"), "{plan:?}");
    }

    #[test]
    fn independent_values_stay_in_region_without_alias_escape() {
        let plan = plan_parity(
            r#"
            defn guarded_pair(flag: Bool) -> Int {
                let first: Ptr = Malloc#(32);
                let first_alias: Ptr = PtrAdd#(first, 8);
                let second: Ptr = Malloc#(32);
                let second_alias: Ptr = PtrAdd#(second, 8);
                when flag {
                    Store#(first_alias, 1, 8);
                };
                Store#(second_alias, 2, 8);
                term Load#(first_alias, 8) + Load#(second_alias, 8);
            }
        "#,
        );
        assert!(plan.regions.contains("guarded_pair"), "{plan:?}");
        assert!(!plan.barriers.contains("guarded_pair"), "{plan:?}");
    }

    #[test]
    fn early_return_distinguishes_local_allocation_from_escaping_alias() {
        // Paired lifetime-proof controls: the functions allocate and alias
        // identically, and both return early. A scalar result keeps the
        // allocation private. Returning the interior pointer lets it escape.
        let plan = plan_parity(
            r#"
            defn local_early_return(flag: Bool) -> Int {
                let base: Ptr = Malloc#(32);
                let alias: Ptr = PtrAdd#(base, 8);
                when flag {
                    term 0;
                };
                Store#(alias, 5, 8);
                term Load#(alias, 8);
            }
            defn escaping_alias_on_early_return(flag: Bool, fallback: Ptr) -> Ptr {
                let base: Ptr = Malloc#(32);
                let alias: Ptr = PtrAdd#(base, 8);
                when flag {
                    term alias;
                };
                Store#(alias, 5, 8);
                term fallback;
            }
            "#,
        );
        assert!(plan.regions.contains("local_early_return"), "{plan:?}");
        assert!(!plan.barriers.contains("local_early_return"), "{plan:?}");
        assert!(
            !plan.regions.contains("escaping_alias_on_early_return"),
            "{plan:?}"
        );
        assert!(
            plan.barriers.contains("escaping_alias_on_early_return"),
            "{plan:?}"
        );
    }

    #[test]
    fn paired_early_returns_keep_overlapping_alias_lifetimes_conservative() {
        // Two live allocations overlap before a conditional return. Returning
        // a scalar stays reclaimable; returning an interior alias is an escape
        // even though it happens only on the early-return path.
        let plan = plan_parity(
            r#"
            defn local_overlapping_early_return(flag: Bool) -> Int {
                let first: Ptr = Malloc#(32);
                let first_alias: Ptr = PtrAdd#(first, 8);
                let second: Ptr = Malloc#(32);
                let second_alias: Ptr = PtrAdd#(second, 8);
                Store#(first_alias, 5, 8);
                Store#(second_alias, 7, 8);
                when flag {
                    term 0;
                };
                term Load#(first_alias, 8) + Load#(second_alias, 8);
            }
            defn escaping_overlapping_alias_on_early_return(flag: Bool, fallback: Ptr) -> Ptr {
                let first: Ptr = Malloc#(32);
                let first_alias: Ptr = PtrAdd#(first, 8);
                let second: Ptr = Malloc#(32);
                let second_alias: Ptr = PtrAdd#(second, 8);
                Store#(first_alias, 5, 8);
                Store#(second_alias, 7, 8);
                when flag {
                    term first_alias;
                };
                term fallback;
            }
            "#,
        );
        assert!(
            plan.regions.contains("local_overlapping_early_return"),
            "{plan:?}"
        );
        assert!(
            !plan.barriers.contains("local_overlapping_early_return"),
            "{plan:?}"
        );
        assert!(
            !plan
                .regions
                .contains("escaping_overlapping_alias_on_early_return"),
            "{plan:?}"
        );
        assert!(
            plan.barriers
                .contains("escaping_overlapping_alias_on_early_return"),
            "{plan:?}"
        );
    }

    #[test]
    fn plan_matches_ast_for_scalars_and_allocations() {
        plan_parity(
            "defn scalar() -> Int { let x: Int = 1; term x; };\n\
             defn allocate() -> Bool {\n\
                 let p: Ptr = Malloc#(32);\n\
                 Store#(p,42,8);\n\
                 term Load#(p,8) == 42;\n\
             };",
        );
    }

    #[test]
    fn plan_matches_ast_for_returns_and_publish() {
        plan_parity(
            "defn escape() -> Ptr { term Malloc#(8); };\n\
             defn local() -> Bool {\n\
                 let p: Ptr = Malloc#(8);\n\
                 Store#(p,1,8);\n\
                 term Load#(p,8) == 1;\n\
             };",
        );
    }

    #[test]
    fn plan_matches_ast_for_enum_constructors_and_struct_field_reads() {
        // 2026-12-04: `::`-qualified variant constructors and unresolved
        // `struct`-field operands must classify identically in both walks.
        plan_parity(
            "enum Role { System, User };\n\
             struct Row { ok: Bool; xs: List<String>; };\n\
             defn pick(row: Row) -> Int {\n\
                 let role: Role = Role.User;\n\
                 when row.ok == false { term 0; };\n\
                 term row.xs[0]::Length;\n\
             };",
        );
    }

    #[test]
    fn plan_matches_ast_for_printed_and_borrowing_sinks() {
        // 2026-12-04 (#218): Print# is write-only and the write syscall borrows
        // synchronously; neither retains its argument. Both paths must agree
        // that a build-and-print callable is a region and that an unknown sink
        // is a barrier (never drift apart).
        plan_parity(
            "defn printed() -> Int {\n\
                 let inner: Ptr = Malloc#(8);\n\
                 let buffer: Ptr = Malloc#(32);\n\
                 Store#(buffer,inner,8);\n\
                 Print#(buffer);\n\
                 term Load#(inner,8);\n\
             };\n\
             defn borrowed() -> Int {\n\
                 let inner: Ptr = Malloc#(8);\n\
                 let buffer: Ptr = Malloc#(32);\n\
                 Store#(buffer,inner,8);\n\
                 term SysCall#(1,buffer,32);\n\
             };\n\
             defn retained() -> Int {\n\
                 let inner: Ptr = Malloc#(8);\n\
                 let buffer: Ptr = Malloc#(32);\n\
                 Store#(buffer,inner,8);\n\
                 term SysCall#(999999,buffer,32);\n\
             };",
        );
    }

    #[test]
    fn plan_matches_ast_for_two_argument_alloc_source() {
        // 2026-12-04 (#221): the optional source argument on `Alloc#` must
        // produce the same plan in both walks (and must not unclassify the
        // caller's closure).
        plan_parity(
            "defn bump(n: Int) -> Int {\n\
                 let p: Int = Alloc#(n, Malloc) as Int;\n\
                 Store#(p,7,8);\n\
                 term Load#(p,8);\n\
             };\n\
             defn use() -> Int { term bump(32); };",
        );
    }

    #[test]
    fn independent_roots_return_only_their_specialized_declaration_ids() {
        let src = "defn keep_value<T>(x: T) -> T { term x; };
                   defn first(x: Int) -> Int { term keep_value(x); };
                   defn second(y: Float) -> Float { term keep_value(y); };";
        let tokens = crate::lexer::tokenize(src).unwrap();
        let items = crate::parser::Parser::new(tokens, src)
            .parse_program()
            .unwrap();
        let program = crate::hir::lower_program(&items);
        let index = declaration_index(&program, &items, None);
        let generic = program
            .callables
            .iter()
            .find(|c| c.name == "keep_value")
            .unwrap();
        for (root, ty) in [
            ("first", crate::ast::Type::int()),
            ("second", crate::ast::Type::float()),
        ] {
            let name =
                crate::analysis::generic_specialization::mangle_specialization("keep_value", &[ty]);
            let (_, _, _, _, ids, _) = solve_owner(&index, root, false);
            assert_eq!(ids, [(name, generic.id)].into());
        }
        let (_, _, frames) = Registered::new(&program, &items, None).solve_with_plans();
        for callable in &program.callables {
            assert!(frames.known.contains(&callable.id), "{}", callable.name);
        }
    }

    #[test]
    fn known_callables_include_distinct_specializations_from_independent_roots() {
        let generic = "defn keep_value<T>(x: T) -> T { term x; };";
        assert!(plan_parity(generic).known.is_empty());
        let src = format!(
            "{generic}
             defn first(x: Int) -> Int {{ term keep_value(x); }};
             defn second(y: Float) -> Float {{ term keep_value(y); }};"
        );
        let known = plan_parity(&src).known;
        let instance = |ty| {
            crate::analysis::generic_specialization::mangle_specialization("keep_value", &[ty])
        };
        let expected = [
            "first".into(),
            "second".into(),
            instance(crate::ast::Type::int()),
            instance(crate::ast::Type::float()),
        ];
        assert_eq!(known, expected.into());
    }

    #[test]
    fn plan_matches_ast_for_publish_methods_and_generics() {
        plan_parity(
            "obj T { key: String; flag: Int; };\n\
             defn enc(n: Int) -> String { term \"a\" + n as String; };\n\
             defn begin(t: T) -> Int { t.key = \"\"; t.flag = 1; term 0; };\n\
             defn upgrade(t: T, port: Int) -> Int {\n\
                 let key: String = enc(port);\n\
                 let started: Int = begin(t);\n\
                 t.key = key;\n\
                 term started;\n\
             };\n\
             obj Packet { storage: Ptr; defn read(packet: Packet) -> Int { term Load#(packet.storage,8); }; };\n\
             defn inspect() -> Int { let p: Packet = Packet { storage: Malloc#(8) }; term p.read(); };\n\
             defn identity<T>(value: T) -> T { term value; };\n\
             defn use_generic() -> Int { let q: Ptr = Malloc#(8); let alias: Ptr = identity(q); term Load#(alias,8); };",
        );
    }

    #[test]
    fn constraints_match_ast_for_scalars() {
        constraint_parity(
            "defn scalars(a: Int) -> Int {\n\
                 let x: Int = a + 1;\n\
                 x = x * 2;\n\
                 term x;\n\
             };",
        );
    }

    #[test]
    fn constraints_match_ast_for_allocations() {
        constraint_parity(
            "defn allocate() -> Bool {\n\
                 let pointer: Ptr = Malloc#(32);\n\
                 Store#(pointer,42,8);\n\
                 let other: Ptr = Alloc#(16);\n\
                 Free#(other);\n\
                 term Load#(pointer,8) == 42;\n\
             };",
        );
    }

    #[test]
    fn constraints_match_ast_for_structures_and_slices() {
        constraint_parity(
            "obj Record { buffer: Ptr; count: Int; };\n\
             defn structured() -> Bool {\n\
                 let pointer: Ptr = Malloc#(32);\n\
                 let record: Record = Record { buffer: pointer, count: 7 };\n\
                 let list: List<Int> = [1,2,3];\n\
                 let pair = (pointer,7);\n\
                 let first = pair.0;\n\
                 let sliced = list[0:2];\n\
                 let indexed = list[0];\n\
                 Store#(record.buffer,42,8);\n\
                 term Load#(pointer,8) == 42;\n\
             };",
        );
    }

    #[test]
    fn constraints_match_ast_for_print_capture() {
        constraint_parity(
            "defn show() -> Void {\n\
                 let pointer: Ptr = Malloc#(32);\n\
                 Print#(pointer);\n\
             };",
        );
    }

    #[test]
    fn constraints_match_ast_for_branches_and_matches() {
        constraint_parity(
            "enum Tagged { Reference(Ptr), Count(Int) };\n\
             defn branch(value: Tagged) -> Int {\n\
                 let pointer: Ptr = Malloc#(8);\n\
                 let loaded: Int = match true { true => Load#(pointer,8), false => 0, };\n\
                 when loaded == 0 { Store#(pointer,1,8); };\n\
                 term match value { Reference(held) => held as Int, Count(number) => number, };\n\
             };",
        );
    }

    #[test]
    fn constraints_match_ast_for_user_calls_and_recursion() {
        constraint_parity(
            "defn create(depth: Int) -> Ptr {\n\
                 when depth == 0 { term Malloc#(32); };\n\
                 term create(depth-1);\n\
             };\n\
             defn inspect() -> Bool {\n\
                 let value: Ptr = create(3);\n\
                 Store#(value,42,8);\n\
                 term Load#(value,8) == 42;\n\
             };",
        );
    }

    #[test]
    fn constraints_match_ast_for_generics() {
        constraint_parity(
            "defn identity<T>(value: T) -> T { term value; };\n\
             defn use_generic() -> Int {\n\
                 let pointer: Ptr = Malloc#(32);\n\
                 let alias: Ptr = identity(pointer);\n\
                 Store#(alias,1,8);\n\
                 term Load#(pointer,8);\n\
             };",
        );
    }

    #[test]
    fn constraints_match_ast_for_explicit_receiver_methods() {
        constraint_parity(
            "obj Packet {\n\
                 storage: Ptr;\n\
                 defn read(packet: Packet) -> Int { term Load#(packet.storage,8); };\n\
             };\n\
             defn inspect() -> Int {\n\
                 let packet: Packet = Packet { storage: Malloc#(8) };\n\
                 term packet.read();\n\
             };\n\
             defn free_call() -> Int {\n\
                 let packet: Packet = Packet { storage: Malloc#(8) };\n\
                 term read(packet);\n\
             };",
        );
    }

    #[test]
    fn constraints_match_ast_for_blocks() {
        constraint_parity(
            "defn blocked() -> Int {\n\
                 let pointer: Ptr = Malloc#(8);\n\
                 { let alias: Ptr = pointer; Store#(alias,1,8); };\n\
                 term Load#(pointer,8);\n\
             };",
        );
    }

    #[test]
    fn constraints_match_ast_for_user_operators() {
        constraint_parity(
            "defn add_impl(a: Int, b: Int) -> Int { term a + b; };\n\
             obj Boxed { value: Int; op Add: add_impl(#Lh, #Rh); };\n\
             defn combine(a: Boxed, b: Boxed) -> Int { term a + b; };",
        );
    }

    #[test]
    fn constraints_match_ast_for_nested_field_stores() {
        constraint_parity(
            "obj Inner { fd: Int; };\n\
             obj Mid { a: Int; inner: Inner; b: Int; };\n\
             obj Wrap { marker: Int; mid: Mid; };\n\
             defn assign(w: Wrap) -> Void {\n\
                 w.mid.inner = Inner { fd: 3 };\n\
             };",
        );
    }

    #[test]
    fn constraints_match_ast_for_publish_propagation() {
        constraint_parity(
            "obj T { key: String; flag: Int; };\n\
             obj W { t: T; n: Int; };\n\
             defn enc(n: Int) -> String { term \"a\" + n as String; };\n\
             defn begin(t: T, req: String) -> Int {\n\
                 t.key = \"\";\n\
                 t.flag = 1;\n\
                 term req::Length;\n\
             };\n\
             defn upgrade(t: T, port: Int) -> Int {\n\
                 let key: String = enc(port);\n\
                 let request: String = \"GET \" + key + \" HTTP/1.1\";\n\
                 let started: Int = begin(t, request);\n\
                 t.key = key;\n\
                 term started;\n\
             };\n\
             defn start_upgrade(w: W, port: Int) -> Void {\n\
                 let ignored: Int = upgrade(w.t, port);\n\
             };\n\
             defn poll(w: W, port: Int) -> Int {\n\
                 start_upgrade(w, port);\n\
                 term w.t.key::Length;\n\
             };",
        );
    }

    #[test]
    fn constraints_match_ast_for_casts() {
        constraint_parity(
            "defn casting() -> Int {\n\
                 let pointer: Ptr = Malloc#(32);\n\
                 let address: Int = pointer as Int;\n\
                 term address;\n\
             };",
        );
    }

    fn placement_plan(src: &str) -> TuplePlacementPlan {
        let tokens = crate::lexer::tokenize(src).expect("tokenize");
        let mut parser = crate::parser::Parser::new(tokens, src);
        let items = parser.parse_program().expect("parse");
        let program = crate::hir::lower_program(&items);
        Registered::new(&program, &items, None)
            .solve_with_placements()
            .1
    }

    #[test]
    fn generic_member_transactions_are_modeled_in_both_frontends() {
        // The motivating shape: a generic owner's member transaction receives
        // a tuple and unpacks it. Before 2026-12-23 the transaction was only a
        // shadow entry, so every caller argument was conservatively captured.
        let src = "obj Cell<T> {\n\
                 value: T;\n\
                 txn put(e: (T, T)) [true][true] {\n\
                     let (a, b) = e;\n\
                     value = a;\n\
                 };\n\
                 defn read() -> T { term value; };\n\
             };\n\
             defn run(c: Cell<Int>) -> Int {\n\
                 c.put((1, 2));\n\
                 term c.read();\n\
             };";
        parity_facts(src);
        plan_parity(src);
        let placements = placement_plan(src);
        assert!(
            placements.is_owner_frame_safe("run"),
            "non-escaping tuple argument must be frame-safe: {placements:?}"
        );
    }

    #[test]
    fn local_tuple_is_frame_safe_and_returned_tuple_stays_heap() {
        let local = placement_plan(
            "defn local(x: Int) -> Int {\n\
                 let pair = (x, x + 1);\n\
                 term pair.0 + pair.1;\n\
             };",
        );
        assert!(local.is_owner_frame_safe("local"), "{local:?}");

        let returned = placement_plan("defn returned(x: Int) -> (Int, Int) { term (x, x + 1); };");
        assert!(
            !returned.is_owner_frame_safe("returned"),
            "returned tuple must keep its heap lifetime: {returned:?}"
        );
        assert_eq!(returned.len(), 0);
    }

    #[test]
    fn opaque_calls_and_foreach_bodies_block_frame_tuple_placement() {
        let placements = placement_plan(
            "defn consume(e: (Int, Int)) -> Int {\n\
                 let (a, b) = e;\n\
                 term a + b;\n\
             };\n\
             defn direct(x: Int) -> Int { term consume((x, x + 1)); };\n\
             defn looped() -> Int {\n\
                 let total: Int = 0;\n\
                 foreach i in 0..4 {\n\
                     let pair = (i, i + 1);\n\
                     total = total + pair.0;\n\
                 };\n\
                 term total;\n\
             };",
        );
        assert!(
            !placements.is_owner_frame_safe("direct"),
            "tuple crossing an opaque call boundary must remain heap-backed: {placements:?}"
        );
        assert!(
            !placements.is_owner_frame_safe("looped"),
            "tuple created inside a foreach must remain heap-backed: {placements:?}"
        );
        assert_eq!(placements.len(), 0);
    }

    #[test]
    fn tuple_published_into_receiver_stays_heap() {
        let placements = placement_plan(
            "obj Sink<T> {\n\
                 saved: (T, T);\n\
                 txn keep(e: (T, T)) [true][true] { saved = e; };\n\
             };\n\
             defn leak(s: Sink<Int>) { s.keep((1, 2)); };",
        );
        assert!(
            !placements.is_owner_frame_safe("leak"),
            "a tuple stored through an incoming receiver escapes: {placements:?}"
        );
    }
}

/// R2 (2026-11-11): structural registration facts the reclamation walker needs
/// before constraints can be built. Fields not yet ported (constructors,
/// default-encoding targets, user operators, method alias map) are left out
/// until their AST sources have HIR equivalents.
#[derive(Debug, Clone, PartialEq)]
pub struct RegistrationFacts {
    pub bodies: std::collections::BTreeMap<String, (Vec<(String, crate::ast::Type)>, usize)>,
    pub generics: std::collections::BTreeSet<String>,
    pub return_types: std::collections::BTreeMap<String, crate::ast::Type>,
    pub entry_nodes: std::collections::BTreeSet<String>,
    pub unsupported: std::collections::BTreeSet<String>,
    /// Enum variant names (constructor keys).
    pub constructors: std::collections::BTreeSet<String>,
    /// Types with a non-intrinsic op binding (user operator barrier).
    pub user_operators: std::collections::BTreeSet<String>,
    /// (owner, member) → synthetic `Owner::member` callable when the receiver
    /// is explicit; `None` shadows transactions and implicit-receiver methods.
    pub methods: std::collections::BTreeMap<(String, String), Option<String>>,
    pub globals: std::collections::BTreeSet<String>,
    pub global_types: std::collections::BTreeMap<String, crate::ast::Type>,
}

/// Mirror of `analysis::reclamation::walk::register` for the structural fields
/// above (AST parity is asserted in tests).
pub fn registration_facts(program: &HirProgram) -> RegistrationFacts {
    let mut facts = RegistrationFacts {
        bodies: Default::default(),
        generics: Default::default(),
        return_types: Default::default(),
        entry_nodes: Default::default(),
        unsupported: Default::default(),
        constructors: Default::default(),
        user_operators: Default::default(),
        methods: Default::default(),
        globals: Default::default(),
        global_types: Default::default(),
    };
    register_global_facts(program, &mut facts);
    register_enum_facts(program, &mut facts);
    for def in &program.type_defs {
        if def.has_user_operators {
            facts.user_operators.insert(def.name.clone());
        }
    }
    for def in &program.type_defs {
        register_type_methods(def, program, &mut facts);
    }
    for callable in &program.callables {
        register_callable_fact(callable, &mut facts);
    }
    facts
}

fn register_global_facts(program: &HirProgram, facts: &mut RegistrationFacts) {
    for global in &program.globals {
        facts.globals.insert(global.name.clone());
        if let Some(ty) = &global.ty {
            facts.global_types.insert(global.name.clone(), ty.clone());
        }
    }
    for (name, ty) in &program.const_types {
        facts.globals.insert(name.clone());
        facts.global_types.insert(name.clone(), ty.clone());
    }
}

fn register_enum_facts(program: &HirProgram, facts: &mut RegistrationFacts) {
    for def in &program.type_defs {
        register_enum(def, facts);
    }
}

fn register_enum(def: &super::program::HirTypeDef, facts: &mut RegistrationFacts) {
    let super::program::HirTypeDefKind::Enum { variants } = &def.kind else {
        return;
    };
    for variant in variants {
        let name = match variant {
            super::program::HirEnumVariant::Unit(n)
            | super::program::HirEnumVariant::Tuple(n, _)
            | super::program::HirEnumVariant::Struct(n, _) => n,
        };
        facts.constructors.insert(name.clone());
    }
}

fn member_callable(c: &super::program::HirCallable) -> bool {
    !c.is_impl_fn
        && !c.trait_default
        && matches!(
            c.kind,
            super::program::HirCallableKind::MemberDefn
                | super::program::HirCallableKind::MemberTransaction
        )
}

/// Mirror of the production registration for member callables: generic
/// owners/members become `generics`, concrete member definitions and
/// transactions become `Owner::method` bodies (with the receiver prepended
/// for implicit-receiver members).
fn register_type_methods(
    def: &super::program::HirTypeDef,
    program: &HirProgram,
    facts: &mut RegistrationFacts,
) {
    let (super::program::HirTypeDefKind::Object { fields }
    | super::program::HirTypeDefKind::Struct { fields }) = &def.kind
    else {
        return;
    };
    let field_names: Vec<String> = fields.iter().map(|f| f.name.clone()).collect();
    for callable in program
        .callables
        .iter()
        .filter(|c| c.owner.as_deref() == Some(def.name.as_str()) && member_callable(c))
    {
        let key = (def.name.clone(), callable.name.clone());
        facts.methods.insert(key.clone(), None);
        let synthetic = format!("{}::{}", def.name, callable.name);
        if !def.type_params.is_empty() || !callable.type_params.is_empty() {
            facts.generics.insert(synthetic.clone());
        } else {
            register_member_fact(def, callable, &field_names, &synthetic, facts);
        }
        facts.methods.insert(key, Some(synthetic));
    }
}

fn register_member_fact(
    def: &super::program::HirTypeDef,
    callable: &super::program::HirCallable,
    field_names: &[String],
    synthetic: &str,
    facts: &mut RegistrationFacts,
) {
    let params = member_registration_params(def, callable, field_names);
    let contract = if callable.kind == super::program::HirCallableKind::MemberTransaction {
        usize::from(callable.contract.is_some()) * 2
    } else {
        0
    };
    facts.bodies.insert(
        synthetic.to_string(),
        (params, callable.body.statements.len() + contract),
    );
    if let Some(ty) = &callable.result {
        facts.return_types.insert(synthetic.to_string(), ty.clone());
    }
    if callable.kind != super::program::HirCallableKind::MemberTransaction {
        return;
    }
    if callable.is_reactive {
        facts.entry_nodes.insert(synthetic.to_string());
    }
    if callable.is_async {
        facts.unsupported.insert(synthetic.to_string());
    }
}

fn member_registration_params(
    def: &super::program::HirTypeDef,
    callable: &super::program::HirCallable,
    field_names: &[String],
) -> Vec<(String, crate::ast::Type)> {
    let explicit = !uses_implicit_receiver(callable, field_names)
        && callable.params.first().is_some_and(|first| {
            first.ty.universe_key() == Some(def.name.as_str())
                || matches!(&first.ty, crate::ast::Type::Custom(name) if name == "Self")
        });
    if explicit {
        return callable
            .params
            .iter()
            .map(|p| (p.name.clone(), p.ty.clone()))
            .collect();
    }
    let mut params: Vec<(String, crate::ast::Type)> = vec![(
        "self".to_string(),
        crate::ast::Type::Custom(def.name.clone()),
    )];
    params.extend(
        callable
            .params
            .iter()
            .map(|p| (p.name.clone(), p.ty.clone())),
    );
    params
}

fn synthetic_method(
    def: &super::program::HirTypeDef,
    callable: &super::program::HirCallable,
    field_names: &[String],
) -> bool {
    if callable.kind != super::program::HirCallableKind::MemberDefn
        || !def.type_params.is_empty()
        || !callable.type_params.is_empty()
        || uses_implicit_receiver(callable, field_names)
    {
        return false;
    }
    callable
        .params
        .first()
        .is_some_and(|first| first.ty.universe_key() == Some(def.name.as_str()))
}

fn register_callable_fact(callable: &super::program::HirCallable, facts: &mut RegistrationFacts) {
    use super::program::HirCallableKind;
    if callable.owner.is_some() || callable.is_isr || callable.trait_default || callable.is_impl_fn
    {
        return;
    }
    if callable.kind == HirCallableKind::Defn && !callable.type_params.is_empty() {
        facts.generics.insert(callable.name.clone());
        return;
    }
    match callable.kind {
        HirCallableKind::Defn => register_plain_callable(callable, facts, 0),
        HirCallableKind::Transaction => {
            let contract = usize::from(callable.contract.is_some()) * 2;
            register_plain_callable(callable, facts, contract);
            if callable.is_reactive {
                facts.entry_nodes.insert(callable.name.clone());
            }
            if callable.is_async {
                facts.unsupported.insert(callable.name.clone());
            }
        }
        _ => {}
    }
}

fn register_plain_callable(
    callable: &super::program::HirCallable,
    facts: &mut RegistrationFacts,
    extra_statements: usize,
) {
    let params = callable
        .params
        .iter()
        .map(|p| (p.name.clone(), p.ty.clone()))
        .collect();
    facts.bodies.insert(
        callable.name.clone(),
        (params, callable.body.statements.len() + extra_statements),
    );
    if let Some(ty) = &callable.result {
        facts.return_types.insert(callable.name.clone(), ty.clone());
    }
}

#[cfg(test)]
mod tmp_drift {
    use super::*;

    #[test]
    fn tmp_boundary_drift_diff() {
        let path = "examples/glue-host/boundary.bv";
        let src = std::fs::read_to_string(path).unwrap();
        let opts = crate::pipeline::BuildOptions {
            file_path: path.to_string(),
            library_mode: true,
            ..Default::default()
        };
        let (mut items, u) = crate::pipeline::compile_to_typed(path, &src, &opts).unwrap();
        // Post-compile_to_typed stages from compile_source (the AST oracle
        // sees these; mirror them to reproduce the backend drift).
        crate::analysis::narrow_slice::narrow_slices(&mut items);
        let _allocation = crate::analysis::allocation::analyze_allocations(&mut items);
        let ast = crate::analysis::reclamation::analyze(&items, &Default::default(), Some(&u));
        let program = crate::hir::lower_program(&items);
        let hir = analyze(&program, &items, Some(&u));
        for (label, a, h) in [
            ("regions", &ast.regions, &hir.regions),
            ("barriers", &ast.barriers, &hir.barriers),
            (
                "escape_barriers",
                &ast.escape_barriers,
                &hir.escape_barriers,
            ),
            ("publish_only", &ast.publish_only, &hir.publish_only),
        ] {
            let only_ast: Vec<&String> = a.difference(h).collect();
            let only_hir: Vec<&String> = h.difference(a).collect();
            if !only_ast.is_empty() || !only_hir.is_empty() {
                println!(
                    "FIELD {} only-AST {:?} only-HIR {:?}",
                    label, only_ast, only_hir
                );
            }
        }
        for (k, v) in &ast.reasons {
            if hir.reasons.get(k) != Some(v) {
                println!("REASON {} ast={:?} hir={:?}", k, v, hir.reasons.get(k));
            }
        }
        // Plans may be equal here — the diag is for the backend-pipeline-only
        // drift (see BUGS.md 2026-11-12). Use --nocapture to see the output.
        println!("tmp_boundary_drift_diff: plans compared; see BUGS.md");
    }
}
