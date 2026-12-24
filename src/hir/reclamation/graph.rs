// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//! 2026-11-12: HIR mirror of `analysis::reclamation::Graph`. The AST graph is
//! retained for parity checks and the opt-out path. The default HIR port
//! produces the same merged plan with independent root-local solver state.

use super::super::expr::HirExpr;
use super::super::program::HirCallable;
use crate::analysis::reclamation::{
    Constraint, ReclamationPlan, ReturnType, UnannotatedForeignArg, node_set::NodeSet, storage,
};
use crate::ast::{BinaryOpKind, Type};
use crate::casting::graph::CastingGraph;
use crate::type_universe::TypeUniverse;
use std::collections::{BTreeMap, BTreeSet};

pub(super) type Node = usize;

#[derive(Clone, Default)]
pub(super) struct Callable {
    pub(super) params: Vec<Node>,
    pub(super) result: Node,
}

#[derive(Clone)]
pub(super) struct Graph {
    pub(super) universe: std::sync::Arc<TypeUniverse>,
    pub(super) casts: std::sync::Arc<CastingGraph>,
    // 2026-12-21: owner solves reuse the registered declarations. Detach
    // on specialization so sibling roots cannot see synthesized entries.
    // Revisit if registration becomes immutable before solving.
    pub(super) return_types: std::sync::Arc<BTreeMap<String, std::sync::Arc<ReturnType>>>,
    pub(super) generics: std::sync::Arc<BTreeMap<String, std::sync::Arc<HirCallable>>>,
    pub(super) bodies: std::sync::Arc<
        BTreeMap<String, std::sync::Arc<(Vec<(String, Type)>, Vec<super::super::stmt::HirStmt>)>>,
    >,
    pub(super) built: BTreeSet<String>,
    pub(super) handle_returns: std::sync::Arc<BTreeSet<String>>,
    pub(super) default_encoding_targets: BTreeSet<String>,
    pub(super) entry_nodes: std::sync::Arc<BTreeSet<String>>,
    pub(super) user_operators: std::sync::Arc<BTreeSet<String>>,
    pub(super) methods: std::sync::Arc<BTreeMap<(String, String), Option<String>>>,
    pub(super) points: Vec<NodeSet>,
    pub(super) constants: Vec<BTreeSet<i64>>,
    pub(super) inexact_constants: BTreeSet<Node>,
    pub(super) memory: Vec<storage::RootMemory<NodeSet>>,
    /// 2026-11-12: backing-storage proxies recorded by collection growth. They
    /// model the storage a container owns: a container escaping must keep them
    /// reachable, but reading an element must not inherit them. Undo by storing
    /// them in `memory` again (the pre-2026-11-12 conflation that made scalar
    /// element reads look like their container escaped).
    pub(super) container_storage: NodeSet,
    interior_bases: NodeSet,
    pub(super) constraints: Vec<Constraint>,
    pub(super) allocation_owner: BTreeMap<Node, String>,
    pub(super) owner_allocations: BTreeMap<String, Vec<Node>>,
    /// 2026-12-24 (PE-4 W1): HIR expression identity of each real allocation.
    /// Call images and other modeling artifacts carry no site. Frame
    /// inheritance is keyed by `(owner DefId, allocation NodeId)`.
    pub(super) allocation_sites: BTreeMap<Node, crate::hir::ids::NodeId>,
    /// Stable DefId for each registered callable name (generic specialized
    /// names retain their declaration's DefId).
    pub(super) owner_ids: BTreeMap<String, crate::hir::ids::DefId>,
    // 2026-12-22: declarations are shared until specialization, while
    // resolved edges depend on this root. Keep writes to edges independent
    // so building a call never detaches the entire declaration index.
    pub(super) callables: std::sync::Arc<BTreeMap<String, Callable>>,
    pub(super) calls: BTreeMap<String, BTreeSet<String>>,
    /// 2026-12-24 (PE-4 W1): actual source/lowering call edges only. Intrinsic
    /// helper modelling edges stay in `calls` for escape closure but do not
    /// make the caller's frame own a helper's internal allocations.
    pub(super) frame_calls: BTreeMap<String, BTreeSet<String>>,
    pub(super) globals: std::sync::Arc<BTreeMap<String, Node>>,
    pub(super) global_types: std::sync::Arc<BTreeMap<String, Type>>,
    pub(super) constructors: std::sync::Arc<BTreeSet<String>>,
    pub(super) variant_types: std::sync::Arc<BTreeMap<String, (Vec<String>, Vec<Type>)>>,
    pub(super) escaped: BTreeSet<Node>,
    pub(super) loop_observations:
        Option<crate::analysis::reclamation::overwrite_loop::Observations>,
    pub(super) unsupported: BTreeSet<String>,
    pub(super) incoming_store_owners: BTreeSet<String>,
    pub(super) unmodeled_helpers: BTreeSet<String>,
    pub(super) growers: BTreeSet<String>,
    pub(super) publication: crate::analysis::reclamation::publication::Publication,
    pub(super) publish_call_args: BTreeMap<String, Vec<(String, Option<Node>)>>,
    /// 2026-12-05 (#223): mirror of the AST graph field — top-level defns
    /// whose direct self-calls are all in tail position.
    pub(super) self_tail: std::sync::Arc<BTreeSet<String>>,
    /// 2026-12-06: mirror of the AST graph field — synthetic callables for
    /// implicit-receiver member defns, mapped to the receiver field names.
    pub(super) implicit_receivers: std::sync::Arc<BTreeMap<String, Vec<String>>>,
    /// 2026-12-17 (#254): mirror of the AST graph's foreign boundary table.
    /// Each row is `(parameter name, ownership, type)`.
    pub(super) foreign_params:
        std::sync::Arc<BTreeMap<String, Vec<(String, Option<crate::ast::ForeignOwnership>, Type)>>>,
    /// 2026-12-17 (#254): top-level `let` initializers used by the
    /// process-global lifetime proof. Mirrors the AST graph; the HIR proof
    /// reads `HirProgram.globals` rather than the AST declarations.
    pub(super) initializer_expressions: std::sync::Arc<Vec<(String, Option<Type>, HirExpr)>>,
    pub(super) initializer_unprovable: bool,
    /// Calls to unannotated object-pointer foreign parameters. After the
    /// initializer provenance solve, any argument carrying initializer
    /// storage becomes a diagnosis at this boundary.
    pub(super) unannotated_foreign_args: Vec<UnannotatedForeignArg>,
    /// True only for the isolated initializer-privacy graph: unannotated
    /// foreign calls do not capture every local binding, so unrelated
    /// aliases cannot hide a proof or create a false escape.
    pub(super) initializer_proof: bool,
    /// 2026-12-06: mirror of the AST graph field — parameter indices whose
    /// values are stored into an incoming receiver (entry-export coverage).
    pub(super) publish_exports: BTreeMap<String, BTreeSet<usize>>,
    /// 2026-12-06: mirror of the AST graph field — owners with a stored value
    /// that is not one of their parameters (barrier retained).
    pub(super) publish_uncovered: BTreeSet<String>,
    /// 2026-12-06: mirror of the AST graph field — synthesized call images,
    /// excluded from the escape proof.
    pub(super) image_nodes: std::sync::Arc<BTreeSet<Node>>,
    /// Tuple allocations mapped to their producer owner and HIR expression id.
    /// Frame placement is decided only after the escape fixed point: the
    /// allocation must be unreachable from globals, external captures, the
    /// owner return and incoming parameters.
    pub(super) tuple_sites: BTreeMap<Node, (String, crate::hir::ids::NodeId)>,
    /// Argument nodes passed to a call boundary LLVM cannot see through (a
    /// top-level/foreign/intrinsic call). A tuple reaching one of these must
    /// stay heap-backed so an opaque boundary cannot pin a stack alloca.
    pub(super) opaque_call_args: BTreeSet<Node>,
    /// Tuple allocations created inside a source `foreach` body. They are
    /// never frame-placed: an alloca re-executed on each iteration would grow
    /// the stack unless LLVM fully promoted it, and the proof does not carry
    /// loop-carried-liveness evidence.
    pub(super) loop_tuple_sites: BTreeSet<Node>,
}

impl Default for Graph {
    fn default() -> Self {
        Self {
            universe: std::sync::Arc::new(TypeUniverse::new()),
            casts: std::sync::Arc::new(CastingGraph::new()),
            return_types: std::sync::Arc::new(BTreeMap::new()),
            generics: std::sync::Arc::new(BTreeMap::new()),
            bodies: std::sync::Arc::new(BTreeMap::new()),
            built: BTreeSet::new(),
            handle_returns: Default::default(),
            default_encoding_targets: BTreeSet::new(),
            entry_nodes: Default::default(),
            user_operators: Default::default(),
            methods: std::sync::Arc::new(BTreeMap::new()),
            points: Vec::new(),
            constants: Vec::new(),
            inexact_constants: BTreeSet::new(),
            memory: Vec::new(),
            container_storage: NodeSet::new(),
            interior_bases: NodeSet::new(),
            constraints: Vec::new(),
            allocation_owner: BTreeMap::new(),
            owner_allocations: BTreeMap::new(),
            allocation_sites: BTreeMap::new(),
            owner_ids: BTreeMap::new(),
            callables: Default::default(),
            calls: BTreeMap::new(),
            frame_calls: BTreeMap::new(),
            globals: Default::default(),
            global_types: std::sync::Arc::new(BTreeMap::new()),
            constructors: Default::default(),
            variant_types: std::sync::Arc::new(BTreeMap::new()),
            escaped: BTreeSet::new(),
            loop_observations: None,
            unsupported: BTreeSet::new(),
            incoming_store_owners: BTreeSet::new(),
            unmodeled_helpers: BTreeSet::new(),
            growers: BTreeSet::new(),
            publication: Default::default(),
            publish_call_args: BTreeMap::new(),
            self_tail: Default::default(),
            implicit_receivers: Default::default(),
            foreign_params: std::sync::Arc::new(BTreeMap::new()),
            initializer_expressions: Default::default(),
            initializer_unprovable: false,
            unannotated_foreign_args: Vec::new(),
            initializer_proof: false,
            publish_exports: BTreeMap::new(),
            publish_uncovered: BTreeSet::new(),
            image_nodes: Default::default(),
            tuple_sites: BTreeMap::new(),
            opaque_call_args: BTreeSet::new(),
            loop_tuple_sites: BTreeSet::new(),
        }
    }
}

#[cfg(test)]
#[test]
fn cloned_graph_shares_registration_maps_and_isolates_writes() {
    let mut original = Graph::default();
    original.global("shared");
    let cloned = original.clone();
    assert!(std::sync::Arc::ptr_eq(&original.globals, &cloned.globals));
    original.global("local");
    assert!(!cloned.globals.contains_key("local"));
    assert_eq!(original.globals["shared"], cloned.globals["shared"]);
    assert!(std::sync::Arc::ptr_eq(
        &original.initializer_expressions,
        &cloned.initializer_expressions
    ));

    assert!(std::sync::Arc::ptr_eq(&original.bodies, &cloned.bodies));
    assert!(std::sync::Arc::ptr_eq(&original.generics, &cloned.generics));
    assert!(std::sync::Arc::ptr_eq(
        &original.return_types,
        &cloned.return_types
    ));
    assert!(std::sync::Arc::ptr_eq(&original.methods, &cloned.methods));
    assert!(std::sync::Arc::ptr_eq(
        &original.global_types,
        &cloned.global_types
    ));
    assert!(std::sync::Arc::ptr_eq(
        &original.variant_types,
        &cloned.variant_types
    ));
    assert!(std::sync::Arc::ptr_eq(
        &original.foreign_params,
        &cloned.foreign_params
    ));

    std::sync::Arc::make_mut(&mut original.bodies).insert(
        "owner".to_owned(),
        std::sync::Arc::new((Vec::new(), Vec::new())),
    );
    assert!(!cloned.bodies.contains_key("owner"));
    assert!(original.bodies.contains_key("owner"));
    assert!(std::sync::Arc::ptr_eq(&original.methods, &cloned.methods));
}

#[cfg(test)]
#[test]
fn cloned_graph_shares_universe_and_keeps_mutable_state_independent() {
    let mut original = Graph::default();
    original.built.insert("original".to_owned());
    let mut cloned = original.clone();

    assert!(std::sync::Arc::ptr_eq(&original.universe, &cloned.universe));
    cloned.built.insert("cloned".to_owned());

    assert!(original.built.contains("original"));
    assert!(!original.built.contains("cloned"));
    assert!(cloned.built.contains("original"));
    assert!(cloned.built.contains("cloned"));
}

impl Graph {
    pub(super) fn record_call(&mut self, owner: &str, callee: &str) {
        debug_assert!(self.callables.contains_key(owner));
        self.calls
            .entry(owner.into())
            .or_default()
            .insert(callee.into());
    }

    pub(super) fn record_frame_call(&mut self, owner: &str, callee: &str) {
        debug_assert!(self.callables.contains_key(owner));
        self.frame_calls
            .entry(owner.into())
            .or_default()
            .insert(callee.into());
    }

    pub(super) fn constructor_key(&self, name: &str) -> Option<String> {
        // 2026-12-04: parity with the AST walk — a variant constructor is
        // qualified with `::` (`Role::Assistant`), not `.`. See the AST note.
        let leaf = name.rsplit([':', '.']).next().unwrap_or(name);
        self.constructors.contains(leaf).then(|| leaf.into())
    }

    pub(super) fn node(&mut self) -> Node {
        let node = self.points.len();
        self.points.push(NodeSet::new());
        self.constants.push(BTreeSet::new());
        self.memory.push(Default::default());
        node
    }

    pub(super) fn root(&mut self) -> Node {
        let node = self.node();
        self.points[node].insert(node);
        node
    }

    pub(super) fn unknown_value(&mut self) -> Node {
        let node = self.node();
        self.inexact_constants.insert(node);
        node
    }

    /// 2026-12-06: mirror of the AST `Graph::external_storage` — an
    /// externally supplied boundary root summarizes arbitrary reachable
    /// storage; its self-edge preserves provenance through any number of
    /// field/raw loads before publication. Only boundary roots get it.
    pub(super) fn external_storage(&mut self, root: Node) {
        storage::seed_external(&mut self.memory, root);
    }

    pub(super) fn seed_incoming_storage(&mut self, owner: &str) {
        for param in self.callables[owner].params.clone() {
            self.external_storage(param);
            self.inexact_constants.insert(param);
        }
    }

    pub(super) fn allocation(&mut self, owner: &str) -> Node {
        self.allocation_at(owner, None)
    }

    pub(super) fn allocation_at(
        &mut self,
        owner: &str,
        site: Option<crate::hir::ids::NodeId>,
    ) -> Node {
        let root = self.root();
        if let Some(site) = site {
            self.allocation_sites.insert(root, site);
        }
        self.allocation_owner.insert(root, owner.into());
        self.owner_allocations
            .entry(owner.into())
            .or_default()
            .push(root);
        root
    }

    fn allocations_in(&self, owners: &BTreeSet<String>) -> BTreeSet<Node> {
        owners
            .iter()
            .filter_map(|owner| self.owner_allocations.get(owner))
            .flatten()
            .copied()
            .collect()
    }

    /// Classify every tuple allocation observed in this solved root by its
    /// producer owner's frame-exit/external reachability. The group result is
    /// `(frame-safe sites, owners with tuples, owners with escaping tuples)`.
    /// Reachability is evaluated per producer owner because a callee's return
    /// and incoming parameters are not the caller's boundaries.
    pub(super) fn tuple_placement_facts(
        &self,
    ) -> (BTreeSet<(String, u32)>, BTreeSet<String>, BTreeSet<String>) {
        let mut safe = BTreeSet::new();
        let mut owners_with_tuples = BTreeSet::new();
        let mut unsafe_owners = BTreeSet::new();
        let mut by_owner: BTreeMap<&str, Vec<(Node, crate::hir::ids::NodeId)>> = BTreeMap::new();
        for (node, (owner, expression)) in &self.tuple_sites {
            owners_with_tuples.insert(owner.clone());
            by_owner
                .entry(owner.as_str())
                .or_default()
                .push((*node, *expression));
        }
        for (owner, sites) in by_owner {
            self.classify_tuple_owner(owner, &sites, &mut safe, &mut unsafe_owners);
        }
        (safe, owners_with_tuples, unsafe_owners)
    }

    fn tuple_escape_roots(&self, owner: &str) -> NodeSet {
        let mut roots = NodeSet::new();
        for node in self.globals.values() {
            roots.union_with(&self.points[*node]);
        }
        for node in &self.escaped {
            roots.insert(*node);
        }
        for node in &self.opaque_call_args {
            roots.union_with(&self.points[*node]);
        }
        if let Some(callable) = self.callables.get(owner) {
            roots.union_with(&self.points[callable.result]);
            for param in &callable.params {
                roots.union_with(&self.points[*param]);
            }
        }
        roots
    }

    fn classify_tuple_owner(
        &self,
        owner: &str,
        sites: &[(Node, crate::hir::ids::NodeId)],
        safe: &mut BTreeSet<(String, u32)>,
        unsafe_owners: &mut BTreeSet<String>,
    ) {
        let roots = self.tuple_escape_roots(owner);
        let escaped = self.reachable(roots.iter());
        for (node, expression) in sites {
            if escaped.contains(node) || self.loop_tuple_sites.contains(node) {
                unsafe_owners.insert(owner.to_string());
            } else {
                safe.insert((owner.to_string(), expression.0));
            }
        }
    }

    pub(super) fn copy(&mut self, source: Node, target: Node) {
        self.constraints.push(Constraint::Copy(source, target));
    }

    pub(super) fn global(&mut self, name: &str) -> Node {
        if let Some(node) = self.globals.get(name) {
            return *node;
        }
        let node = self.root();
        // 2026-12-06: mirror the AST `Graph::global` — a module global is a
        // boundary root summarizing arbitrary reachable storage (its memory is
        // a self-edge). Without the seed, a store that projects through a
        // global reached via a parameter (e.g. `ledger.items <- e` where
        // `ledger` is a global) was invisible to the HIR escape proof, so the
        // HIR classified a growing member as a region while the AST barred it.
        self.external_storage(node);
        self.inexact_constants.insert(node);
        std::sync::Arc::make_mut(&mut self.globals).insert(name.into(), node);
        node
    }

    pub(super) fn solve(&mut self) {
        self.publication
            .resolve(&mut self.incoming_store_owners, &mut self.publish_call_args);
        let constraints = std::mem::take(&mut self.constraints);
        super::worklist::Worklist::solve(self, &constraints);
        for constraint in &constraints {
            match constraint {
                Constraint::Syscall(number, args) => {
                    self.syscall(*number, args);
                }
                // 2026-12-11: a borrowing syscall retains nothing.
                Constraint::BorrowingSyscall {
                    args, mask: None, ..
                } => {
                    let _ = args;
                }
                Constraint::BorrowingSyscall {
                    args,
                    mask: Some(rule),
                } => {
                    let proved = args.get(rule.0).is_some_and(|argument| {
                        crate::analysis::reclamation::socket_effects::mask_proves_absent(
                            *argument,
                            rule.1,
                            &self.constants,
                            &self.inexact_constants,
                        )
                    });
                    if !proved {
                        let mut refs = crate::analysis::reclamation::node_set::NodeSet::new();
                        for argument in args {
                            refs.union_with(&self.points[*argument]);
                        }
                        extend(&mut self.escaped, refs.iter());
                    }
                }
                Constraint::EscapeContents(value) => {
                    let refs = self.contents(*value);
                    self.escaped.extend(refs.iter());
                }
                _ => {}
            }
        }
        self.constraints = constraints;
    }

    pub(super) fn apply(
        &mut self,
        constraint: &Constraint,
        after: Option<u64>,
        next_epoch: u64,
        mut notify: impl FnMut(Node),
    ) -> bool {
        match *constraint {
            Constraint::Bitwise(operator, left, right, result) => {
                self.bitwise_facts(operator, left, right, result)
            }
            Constraint::InteriorAddress(base, target) => {
                let roots = self.points[base].clone();
                self.interior_bases.union_with(&roots);
                self.points[target].union_with(&roots) | self.inexact_constants.insert(target)
            }
            Constraint::Copy(source, target) => {
                let refs = self.points[source].clone();
                let constants = self.constants[source].clone();
                let inexact = self.inexact_constants.contains(&source)
                    && self.inexact_constants.insert(target);
                self.points[target].union_with(&refs)
                    | extend(&mut self.constants[target], constants)
                    | inexact
            }
            Constraint::Load(base, result) => {
                let mut refs =
                    storage::contents_since(&self.points[base], &self.memory, None, after);
                // A raw element load sees stored values. The container's
                // backing storage stays reachable through the container.
                refs.subtract(&self.container_storage);
                self.points[result].union_with(&refs) | self.inexact_constants.insert(result)
            }
            Constraint::Store(base, value) => storage::store_and_notify(
                &self.points[base],
                &mut self.memory,
                &self.points[value],
                next_epoch,
                notify,
            ),
            Constraint::CopyMemory(source, target) => {
                let refs = storage::contents_since(&self.points[source], &self.memory, None, after);
                storage::store_and_notify(
                    &self.points[target],
                    &mut self.memory,
                    &refs,
                    next_epoch,
                    notify,
                )
            }
            Constraint::Syscall(..) => false,
            Constraint::BorrowingSyscall { .. } => false,
            Constraint::EscapeContents(_) => false,
            Constraint::FieldLoad(base, ref field, target) => {
                let refs =
                    storage::contents_since(&self.points[base], &self.memory, Some(field), after);
                self.points[target].union_with(&refs) | self.inexact_constants.insert(target)
            }
            Constraint::FieldStore(base, ref field, value) => {
                let mut changed = false;
                for root in self.points[base].iter() {
                    let slot = &mut self.memory[root];
                    if slot.store_field(field, &self.points[value]) {
                        slot.modified = next_epoch;
                        notify(root);
                        changed = true;
                    }
                }
                changed
            }
        }
    }

    fn contents(&self, base: Node) -> NodeSet {
        storage::contents(&self.points[base], &self.memory, None)
    }

    fn syscall(&mut self, number: Node, args: &[Node]) -> bool {
        // 2026-12-04 (#218): mirror of `analysis::reclamation::Graph::syscall`.
        // A proven synchronously-borrowing syscall copies/reads its buffers and
        // retains nothing, so the arguments do not escape. Unknown numbers stay
        // capturing.
        let numbers = &self.constants[number];
        let borrowed = !self.inexact_constants.contains(&number)
            && !numbers.is_empty()
            && numbers
                .iter()
                .all(|number| self.syscall_borrows(*number, args));
        if borrowed {
            return false;
        }
        let mut refs = NodeSet::new();
        for arg in args {
            refs.union_with(&self.points[*arg]);
        }
        extend(&mut self.escaped, refs.iter())
    }

    pub(super) fn reachable(&self, roots: impl IntoIterator<Item = Node>) -> BTreeSet<Node> {
        storage::reachable(&self.memory, roots)
    }

    pub(super) fn plan(&self, calls: &super::call_graph::RootCalls<'_>) -> ReclamationPlan {
        let global_roots = self
            .globals
            .values()
            .flat_map(|node| self.points[*node].iter());
        let escaped = self.reachable(global_roots.chain(self.escaped.iter().copied()));
        // The reducer seeds registered names once. solve_owner adds names
        // synthesized while building this root before publishing the plan.
        let mut plan = ReclamationPlan::default();
        for root in &escaped {
            // 2026-12-06: mirror of the AST skip — a synthesized call image is
            // not storage the owner allocates.
            if self.image_nodes.contains(root) {
                continue;
            }
            if let Some(owner) = self.allocation_owner.get(root) {
                plan.escape_barriers.insert(owner.clone());
                // 2026-12-05 (#220 R1): mirror the AST seeding — a barrier
                // without a recorded reason is an unexplained suspend.
                plan.reasons
                    .entry(owner.clone())
                    .or_insert("region-owned allocation escapes the region".into());
            }
        }
        crate::analysis::reclamation::mark_interior_return_barriers(
            &self.interior_bases,
            &self.owner_allocations,
            &mut plan,
            |name| self.reachable(self.points[self.callables[name].result].iter()),
        );
        plan.escape_barriers
            .extend(self.unsupported.iter().cloned());
        for name in self.unsupported.iter() {
            plan.reasons
                .entry(name.clone())
                .or_insert("intrinsic effects are not modelled".into());
        }
        let publishers: BTreeSet<String> = self.incoming_store_owners.iter().cloned().collect();
        for name in publishers.iter() {
            plan.reasons
                .entry(name.clone())
                .or_insert("publishes storage into a receiver parameter".into());
        }
        plan.publish_only = publishers
            .difference(&plan.escape_barriers)
            .cloned()
            .collect();
        plan.barriers = plan.escape_barriers.clone();
        plan.barriers.extend(publishers.iter().cloned());
        // 2026-12-22: every resolved edge visits both endpoints. Outside
        // that walk only handle results have images or transfer reasons.
        // Unsupported declarations already have barriers. Keep sorted
        // order since classification itself can add barriers.
        debug_assert!(
            self.calls.iter().all(
                |(owner, targets)| self.built.contains(owner) && targets.is_subset(&self.built)
            )
        );
        debug_assert!(
            self.owner_allocations
                .keys()
                .all(|owner| self.built.contains(owner) || self.handle_returns.contains(owner))
        );
        for name in self.built.union(&self.handle_returns) {
            if let Some(callable) = self.callables.get(name) {
                self.classify(name, callable, calls.reach(name, self), &mut plan);
            }
        }
        plan.publish_sites = self.publish_safety(&escaped);
        plan.closed_regions = self.closed_regions(&plan, &escaped);
        plan
    }

    fn closed_regions(&self, plan: &ReclamationPlan, escaped: &BTreeSet<Node>) -> BTreeSet<String> {
        plan.regions
            .iter()
            .filter(|name| self.is_closed_region(name, plan, escaped))
            .cloned()
            .collect()
    }

    /// A region is closed when every allocation owned by its complete call
    /// closure is unreachable from its return/incoming/global/external roots;
    /// the closure must include a barrier or a grower.
    fn is_closed_region(
        &self,
        name: &str,
        plan: &ReclamationPlan,
        escaped: &BTreeSet<Node>,
    ) -> bool {
        let closure = self.call_closure(name, &BTreeSet::new());
        if closure.is_disjoint(&plan.barriers) && closure.is_disjoint(&self.growers) {
            return false;
        }
        if !closure.is_disjoint(&self.unmodeled_helpers) {
            return false;
        }
        let allocations = self.allocations_in(&closure);
        if allocations.is_empty() {
            return false;
        }
        if !allocations.is_disjoint(escaped) {
            return false;
        }
        let callable = &self.callables[name];
        let incoming = callable
            .params
            .iter()
            .flat_map(|param| self.points[*param].iter());
        let roots = incoming.chain(self.points[callable.result].iter());
        self.reachable(roots).is_disjoint(&allocations)
    }

    fn publish_safety(&self, escaped: &BTreeSet<Node>) -> BTreeMap<String, Vec<bool>> {
        self.publish_call_args
            .iter()
            .map(|(publisher, sites)| {
                let safety = sites
                    .iter()
                    .map(|(owner, local)| self.site_is_safe(owner, *local, escaped))
                    .collect();
                (publisher.clone(), safety)
            })
            .collect()
    }

    fn site_is_safe(&self, owner: &str, local: Option<Node>, escaped: &BTreeSet<Node>) -> bool {
        let Some(local) = local else { return false };
        if escaped.contains(&local) {
            return false;
        }
        let Some(callable) = self.callables.get(owner) else {
            return false;
        };
        !self
            .reachable(self.points[callable.result].iter())
            .contains(&local)
    }

    /// 2026-12-04 (#221/#220): mirror of the AST `returns_pointer` — a result
    /// that lowers to a single pointer can be unlinked by value at the frame
    /// boundary.
    fn returns_pointer(&self, name: &str) -> bool {
        self.return_types.get(name).is_some_and(|result| {
            *result.pointer.get_or_init(|| {
                self.casts.resolve_llvm_type(&self.universe, &result.ty, 64) == "ptr"
            })
        })
    }

    /// Mirror of the AST `transfer_candidate`.
    fn transfer_candidate(
        &self,
        name: &str,
        callable: &Callable,
        barriers: &BTreeSet<String>,
        reach: super::call_graph::Reach,
    ) -> bool {
        if !self.returns_pointer(name) {
            return false;
        }
        if reach.unsupported {
            return false;
        }
        if !reach.allocates {
            return false;
        }
        let owners = self.call_closure(name, barriers);
        let allocations = self.allocations_in(&owners);
        if allocations.is_empty() {
            return false;
        }
        let incoming = callable
            .params
            .iter()
            .flat_map(|param| self.points[*param].iter());
        if !self.reachable(incoming).is_disjoint(&allocations) {
            return false;
        }
        let returned = self.reachable(self.points[callable.result].iter());
        let overlap: Vec<_> = returned.intersection(&allocations).copied().collect();
        !overlap.is_empty()
            && overlap.iter().all(|root| {
                !self.container_storage.contains(root) && !self.interior_bases.contains(root)
            })
    }

    /// Mirror of the AST `iteration_candidate` (#223): pure direct
    /// self-tail recursion plus the ordinary region obligations.
    fn iteration_candidate(
        &self,
        name: &str,
        callable: &Callable,
        barriers: &BTreeSet<String>,
        reach: super::call_graph::Reach,
    ) -> bool {
        if !self.self_tail.contains(name) {
            return false;
        }
        if reach.mutual {
            return false;
        }
        if reach.unsupported {
            return false;
        }
        if !reach.allocates {
            return false;
        }
        let owners = self.call_closure(name, barriers);
        let allocations = self.allocations_in(&owners);
        if allocations.is_empty() {
            return false;
        }
        let returned = self.reachable(self.points[callable.result].iter());
        if !returned.is_disjoint(&allocations) {
            return false;
        }
        let incoming = callable
            .params
            .iter()
            .flat_map(|param| self.points[*param].iter());
        self.reachable(incoming).is_disjoint(&allocations)
    }

    fn classify(
        &self,
        name: &str,
        callable: &Callable,
        reach: super::call_graph::Reach,
        plan: &mut ReclamationPlan,
    ) {
        if plan.barriers.contains(name) {
            return;
        }
        if reach.recursive {
            // 2026-12-05 (#223): mirror of the AST iteration-region branch.
            if self.iteration_candidate(name, callable, &plan.barriers, reach) {
                plan.regions.insert(name.into());
                plan.iteration_regions.insert(name.into());
                return;
            }
            plan.reasons.insert(
                name.into(),
                "recursive region needs an iteration-boundary consumer".into(),
            );
            return;
        }
        if self.handle_returns.contains(name) {
            // 2026-12-04 (#221/#220): mirror of the AST transfer branch.
            if self.transfer_candidate(name, callable, &plan.barriers, reach) {
                plan.regions.insert(name.into());
                plan.transfer_returns.insert(name.into());
                return;
            }
            plan.reasons.insert(
                name.into(),
                "result image or payload can be caller-owned".into(),
            );
            return;
        }
        if reach.unsupported {
            plan.reasons
                .insert(name.into(), "callee effects are not classified".into());
            return;
        }
        if !reach.allocates {
            return;
        }
        let owners = self.call_closure(name, &plan.barriers);
        let allocations = self.allocations_in(&owners);
        if allocations.is_empty() {
            return;
        }
        let returned = self.reachable(self.points[callable.result].iter());
        if !returned.is_disjoint(&allocations) {
            plan.reasons
                .insert(name.into(), "allocation reaches the returned value".into());
            return;
        }
        let incoming = callable
            .params
            .iter()
            .flat_map(|param| self.points[*param].iter());
        let retained = self.reachable(incoming);
        if !retained.is_disjoint(&allocations) {
            let owners: BTreeSet<_> = retained
                .intersection(&allocations)
                .filter_map(|root| self.allocation_owner.get(root))
                .collect();
            if owners.iter().any(|owner| owner.as_str() == name) {
                plan.barriers.insert(name.to_string());
            }
            plan.reasons.insert(
                name.into(),
                format!("allocation may survive in incoming storage: {owners:?}"),
            );
            return;
        }
        plan.regions.insert(name.into());
    }

    pub(super) fn call_closure(&self, name: &str, barriers: &BTreeSet<String>) -> BTreeSet<String> {
        let mut found = BTreeSet::new();
        let mut pending = vec![name.to_string()];
        while let Some(name) = pending.pop() {
            if barriers.contains(&name) || !found.insert(name.clone()) {
                continue;
            }
            if let Some(calls) = self.calls.get(&name) {
                pending.extend(calls.iter().cloned());
            }
        }
        found
    }

    /// Platform-configured synchronous borrowing, shared with the AST lane
    /// (2026-12-11: one table; the mirrored loader is gone).
    pub(super) fn syscall_borrows(&self, number: i64, args: &[Node]) -> bool {
        crate::analysis::reclamation::socket_effects::syscall_borrows(
            number,
            args,
            &self.constants,
            &self.inexact_constants,
        )
    }

    /// Mirror of `analysis::reclamation::socket_effects::bitwise_facts`.
    pub(super) fn bitwise_facts(
        &mut self,
        operator: BinaryOpKind,
        left: Node,
        right: Node,
        result: Node,
    ) -> bool {
        let before = (
            self.points[result].len(),
            self.constants[result].len(),
            self.inexact_constants.contains(&result),
        );
        let mut references = self.points[left].clone();
        references.union_with(&self.points[right]);
        self.points[result].union_with(&references);
        if self.inexact_constants.contains(&left) || self.inexact_constants.contains(&right) {
            self.inexact_constants.insert(result);
        }
        self.extend_bitwise_constants(operator, left, right, result);
        before
            != (
                self.points[result].len(),
                self.constants[result].len(),
                self.inexact_constants.contains(&result),
            )
    }

    fn extend_bitwise_constants(
        &mut self,
        operator: BinaryOpKind,
        left: Node,
        right: Node,
        result: Node,
    ) {
        if self.inexact_constants.contains(&result) {
            return;
        }
        let values: BTreeSet<_> = self.constants[left]
            .iter()
            .flat_map(|lhs| {
                self.constants[right]
                    .iter()
                    .map(move |rhs| bitwise(operator, *lhs, *rhs))
            })
            .collect();
        if values.len() + self.constants[result].len() > 64 {
            self.inexact_constants.insert(result);
            return;
        }
        self.constants[result].extend(values);
    }
}

fn bitwise(operator: BinaryOpKind, lhs: i64, rhs: i64) -> i64 {
    match operator {
        BinaryOpKind::BitAnd => lhs & rhs,
        BinaryOpKind::BitOr => lhs | rhs,
        BinaryOpKind::BitXor => lhs ^ rhs,
        _ => panic!("bitwise constraint requires a bitwise operator"),
    }
}

pub(super) fn extend<T: Ord>(
    target: &mut BTreeSet<T>,
    values: impl IntoIterator<Item = T>,
) -> bool {
    let before = target.len();
    target.extend(values);
    target.len() != before
}
