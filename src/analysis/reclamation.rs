//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//
//! 2026-11-04: allocation regions licensed by whole-call escape proofs.
//! Allocation identity is independent of representation: caller images and
//! borrowed/static storage never become owned merely because they hold handles.
//! A region ends only when none of its allocations is reachable from a return,
//! incoming storage, global storage or an unclassified external consumer.
//! Undo: detach this plan and its LLVM consumer; ordinary allocation remains.

use crate::ast::{Expr, Statement, TopLevel};
use std::collections::{BTreeMap, BTreeSet};

use owner_jobs::RootFacts;

mod closed;
pub(crate) mod frame;
pub(crate) mod node_set;
pub(crate) mod overwrite_loop;
pub(crate) mod owner_jobs;
pub(crate) mod publication;
pub(crate) mod socket_effects;
pub(crate) mod storage;
mod walk;
use node_set::NodeSet;
#[cfg(test)]
mod solver_tests;
#[cfg(test)]
mod structured_tests;

type Node = usize;

/// A foreign call whose parameter ownership is unresolved and whose type may
/// own process storage. `arg` is the graph node reached by the argument;
/// after propagation, a global-initializer allocation in its point set means
/// the boundary needs an explicit `borrow` or `consume`.
#[derive(Clone, Debug)]
pub(crate) struct UnannotatedForeignArg {
    pub(crate) owner: String,
    pub(crate) callee: String,
    pub(crate) param_name: String,
    pub(crate) index: usize,
    pub(crate) arg: Node,
}

pub(crate) const GLOBAL_INIT_OWNER: &str = "$global_init";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ReclamationPlan {
    pub entry_region: bool,
    /// The entry body is proven, but allocating initializers must run outside
    /// its frame. Only inline main paths with an explicit boundary activate it.
    pub post_init_entry_region: bool,
    /// Process-global initializers are proven process-private, so main may
    /// keep its entry frame active while they run and reclaim them at a
    /// managed exit. False keeps the historical suspend/restore boundary.
    pub initializer_reclamation_private: bool,
    /// Actionable ownership diagnostics for unresolved `frgn` boundaries
    /// reached by process-global initializer storage.
    pub ownership_errors: Vec<String>,
    pub default_encoding_targets: BTreeSet<String>,
    pub known: BTreeSet<String>,
    pub mutating: BTreeSet<String>,
    pub regions: BTreeSet<String>,
    pub barriers: BTreeSet<String>,
    /// 2026-11-11: regions whose complete call closure (including barrier
    /// callees) cannot escape the region, so its frame may own allocations made
    /// beneath those barriers. Always a subset of `regions`.
    pub closed_regions: BTreeSet<String>,
    pub reasons: BTreeMap<String, String>,
    /// 2026-11-09: barriers derived from escape/unsupported, kept separate so a
    /// proven-safe publisher can be reclassified without weakening them.
    pub escape_barriers: BTreeSet<String>,
    /// 2026-11-09: publishers barriered solely for publish-into-incoming.
    pub publish_only: BTreeSet<String>,
    /// 2026-11-09: per publisher, whether each call site's receiver argument is
    /// a non-escaping local of the caller (safe to inherit).
    pub publish_sites: BTreeMap<String, Vec<bool>>,
    /// 2026-12-04 (#221/#220): regions whose result is a fresh owned pointer
    /// (a String producer). The region owns and frees its internal
    /// allocations; the backend unlinks the returned pointer from the frame
    /// before leaving, transferring it to the caller (which adopts or releases
    /// it). A subset of `regions`. Undo by dropping this field and the
    /// classification branch; the transfer regions fall back to INHERIT.
    pub transfer_returns: BTreeSet<String>,
    /// 2026-12-05 (#223): regions whose frame is scoped to one LOOP ITERATION
    /// of a direct self-tail-recursive callable. The backend lowers the
    /// callable with the existing tail-loop lowering (its only proven
    /// iteration-boundary consumer) and enters/leaves the frame at the loop
    /// head and backedge, so a value the caller drops each iteration is
    /// reclaimed then instead of at the enclosing activation's exit. A subset
    /// of `regions`. Undo by dropping this field and the classification
    /// branch; the callables fall back to the recursion refusal (INHERIT).
    pub iteration_regions: BTreeSet<String>,
    /// 2026-12-24 (PE-4 W1): owners whose region frame has no allocation that
    /// can adopt into it. LLVM emission elides their frame alloca/enter/leave;
    /// the fact is computed only after barriers and iteration regions settle,
    /// and absence from this set keeps the conservative frame. Undo by
    /// dropping the consumer in `backend/llvm/reclamation.rs` (classification
    /// remains conservative).
    pub frame_elided: BTreeSet<String>,
    /// 2026-12-07: allocations that are not region-owned and have no provable
    /// owner. The closed untracked set: every allocation in the program is
    /// either region-owned or in this set with a recorded reason. Extends D31
    /// from "barriers need reasons" to "all allocations are accounted for".
    /// Undo by dropping this field and the assertion in assert_plan_soundness.
    pub untracked_allocations: BTreeSet<Node>,
    /// 2026-12-07: per untracked allocation, the reason it is untracked.
    pub untracked_reasons: BTreeMap<Node, String>,
    /// 2026-12-07: per construction site, the analysis_id that identifies it.
    /// Construction sites are returned aggregates and publisher/incoming
    /// stores that carry no analysis_id in the per-site pass. Giving them an
    /// analysis_id lets the partition mark them, closing the construction-site
    /// identity gap.
    pub construction_site_ids: BTreeMap<Node, String>,
    /// 2026-12-06 (escape partitioning): publishers whose every stored value
    /// is one of their own parameters (`defn set_request(v) { request = v; }`).
    /// The backend unlinks these parameters at the publisher's entry
    /// (`__briev_region_export`), so the published storage survives every
    /// region frame; the publisher (when nothing else forbids it) is no longer
    /// a suspend barrier, and its callers keep their frames for everything
    /// else. Maps publisher -> exported parameter indices. Undo by dropping
    /// this field with the demotion in `analyze`; publishers return to
    /// all-or-nothing barriers.
    pub publish_exports: BTreeMap<String, BTreeSet<usize>>,
}

impl ReclamationPlan {
    /// 2026-12-11 (#232): main combines two distinct lifetimes. Classify
    /// the node first, then decide when its proven region may start owning.
    pub(crate) fn classify_entry(
        &mut self,
        nodes: &BTreeSet<String>,
        closed_initializers: impl FnOnce() -> bool,
        initializers_private: bool,
    ) {
        if nodes.len() == 1 && nodes.is_subset(&self.regions) {
            self.entry_region = closed_initializers() || initializers_private;
            self.post_init_entry_region = !self.entry_region;
        }
    }
}

#[derive(Clone, Default)]
struct Callable {
    params: Vec<Node>,
    result: Node,
    calls: BTreeSet<String>,
}

/// 2026-12-21: a missing graph edge for a signed width refinement
/// introduces no call or capture. Both walkers already copied alias facts.
/// Retire this fallback when checked cast plans describe width changes.
pub(crate) fn scalar_width_cast(
    graph: &crate::casting::graph::CastingGraph,
    universe: &crate::type_universe::TypeUniverse,
    source: (&str, &str),
    target: (&str, &str),
) -> bool {
    let (category, base) = graph.type_to_protocol(universe, &crate::ast::Type::int());
    let scalar = |(protocol, variant): (&str, &str)| {
        protocol == category
            && (variant == base
                || universe.get(variant).is_some_and(|ty| {
                    ty.fields.is_empty()
                        && ty.min_bits > 0
                        && ty.min_bits == ty.max_bits
                        && ty.properties.contains_key("Cast.Int")
                }))
    };
    scalar(source) && scalar(target)
}

/// Keep an allocation's base alive if an interior address can leave
/// its producer. The runtime transfer takes the exact allocation address.
pub(crate) fn mark_interior_return_barriers(
    interior_bases: &NodeSet,
    owner_allocations: &BTreeMap<String, Vec<Node>>,
    plan: &mut ReclamationPlan,
    returned_roots: impl Fn(&str) -> BTreeSet<Node>,
) {
    for (name, allocations) in owner_allocations {
        let interior = || {
            allocations
                .iter()
                .filter(|root| interior_bases.contains(root))
        };
        if interior().next().is_none() {
            continue;
        }
        let returned = returned_roots(name);
        if interior().any(|root| returned.contains(root)) {
            plan.escape_barriers.insert(name.clone());
            plan.reasons
                .entry(name.clone())
                .or_insert("an allocation can escape through an interior address".into());
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) enum Constraint {
    Bitwise(crate::ast::BinaryOpKind, Node, Node, Node),
    Copy(Node, Node),
    InteriorAddress(Node, Node),
    Load(Node, Node),
    Store(Node, Node),
    CopyMemory(Node, Node),
    Syscall(Node, Vec<Node>),
    /// 2026-12-11: an op-name syscall the platform table proves borrows its
    /// buffers. It carries neither number nor name on purpose: the verdict was
    /// taken in the walker (where the quoted op literal exists) from a list that
    /// is target-independent, so no per-arch knowledge enters the solver.
    BorrowingSyscall {
        args: Vec<Node>,
        /// `(argument index, absent mask)`: the call borrows only when every
        /// constant value of that argument has none of the mask's bits. `None`
        /// is an unconditional borrowing op.
        mask: Option<(usize, i64)>,
    },
    EscapeContents(Node),
    FieldLoad(Node, String, Node),
    FieldStore(Node, String, Node),
}

// Facts grow monotonically during a solve. An unchanged cardinality therefore
// identifies the same set. Memory reads also depend on writes through aliases.
impl Constraint {
    pub(crate) fn inputs(
        &self,
        points: &[NodeSet],
        constants: &[BTreeSet<i64>],
        inexact: &BTreeSet<Node>,
        memory_epoch: u64,
    ) -> Option<(usize, usize, u64)> {
        match *self {
            Self::InteriorAddress(source, _) => Some((points[source].len(), 0, 0)),
            Self::Copy(source, _) => Some((
                points[source].len(),
                constants[source].len(),
                inexact.contains(&source) as u64,
            )),
            Self::Store(base, value) | Self::FieldStore(base, _, value) => {
                Some((points[base].len(), points[value].len(), 0))
            }
            Self::Load(base, _) | Self::FieldLoad(base, _, _) => {
                Some((points[base].len(), 0, memory_epoch))
            }
            Self::CopyMemory(source, target) => {
                Some((points[source].len(), points[target].len(), memory_epoch))
            }
            _ => None,
        }
    }
}

// Shared by clones of a registered graph. Resolve only on the same path that
// needs the classification. A specialized declaration gets its own cache.
pub(crate) struct ReturnType {
    pub(crate) ty: crate::ast::Type,
    pub(crate) pointer: std::sync::OnceLock<bool>,
}

impl From<crate::ast::Type> for ReturnType {
    fn from(ty: crate::ast::Type) -> Self {
        Self {
            ty,
            pointer: Default::default(),
        }
    }
}

#[derive(Clone)]
struct Graph {
    universe: crate::type_universe::TypeUniverse,
    casts: std::sync::Arc<crate::casting::graph::CastingGraph>,
    return_types: BTreeMap<String, std::sync::Arc<ReturnType>>,
    generics: BTreeMap<String, std::sync::Arc<crate::ast::Definition>>,
    /// Generic member transactions are stored as definitions in `generics`
    /// (the shared generic carrier); this map preserves their transaction
    /// registration flags at specialization.
    generic_transactions: BTreeMap<String, (bool, bool)>,
    bodies: BTreeMap<String, std::sync::Arc<(Vec<(String, crate::ast::Type)>, Vec<Statement>)>>,
    built: BTreeSet<String>,
    handle_returns: BTreeSet<String>,
    default_encoding_targets: BTreeSet<String>,
    entry_nodes: BTreeSet<String>,
    user_operators: BTreeSet<String>,
    methods: BTreeMap<(String, String), Option<String>>,
    points: Vec<NodeSet>,
    constants: Vec<BTreeSet<i64>>,
    inexact_constants: BTreeSet<Node>,
    memory: Vec<storage::RootMemory<NodeSet>>,
    /// 2026-11-12: backing-storage proxies recorded by collection growth. They
    /// model the storage a container owns: a container escaping must keep them
    /// reachable, but reading an element must not inherit them. Undo by storing
    /// them in `memory` again (the pre-2026-11-12 conflation that made scalar
    /// element reads look like their container escaped).
    container_storage: NodeSet,
    interior_bases: NodeSet,
    constraints: Vec<Constraint>,
    allocation_owner: BTreeMap<Node, String>,
    owner_allocations: BTreeMap<String, Vec<Node>>,
    /// 2026-12-24 (PE-4 W1): deterministic per-owner allocation ordinal used
    /// as the stable site identity for frame-inheritance summaries. The AST
    /// has no expression NodeId; rebuilds of the same body visit allocation
    /// sites in the same order, so the ordinal is stable across owner roots.
    allocation_site: BTreeMap<Node, u32>,
    next_allocation_site: BTreeMap<String, u32>,
    /// 2026-12-24 (PE-4 W1): actual source/lowering call edges only. The
    /// ordinary `Callable::calls` closure also carries intrinsic-helper
    /// modelling edges for escape proofs; those helpers are not necessarily
    /// invoked directly and must not make the caller own their frames.
    frame_calls: BTreeMap<String, BTreeSet<String>>,
    callables: BTreeMap<String, Callable>,
    globals: BTreeMap<String, Node>,
    global_types: BTreeMap<String, crate::ast::Type>,
    constructors: BTreeSet<String>,
    variant_types: BTreeMap<String, (Vec<String>, Vec<crate::ast::Type>)>,
    escaped: BTreeSet<Node>,
    loop_observations: Option<overwrite_loop::Observations>,
    unsupported: BTreeSet<String>,
    /// 2026-11-07: callables that store a value into a projection of an
    /// incoming (parameter) receiver. Such a store publishes storage into
    /// caller-owned memory, so the callable must be a barrier (suspend the
    /// caller region) rather than an inert INHERIT whose allocations the
    /// caller's region would reclaim.
    incoming_store_owners: BTreeSet<String>,
    /// Call sites and receiver positions used to check where a callee publishes.
    publication: crate::analysis::reclamation::publication::Publication,
    /// 2026-11-09: publisher -> (caller owner, receiver argument local node).
    /// `None` records a receiver argument that is not a bare caller local.
    publish_call_args: BTreeMap<String, Vec<(String, Option<Node>)>>,
    /// 2026-11-11: callables that invoke an intrinsic whose backend-inserted
    /// helper body is unavailable, so the helper's allocation effects cannot be
    /// proven non-escaping. Rejects closed-call ownership (ordinary proofs are
    /// unaffected).
    unmodeled_helpers: BTreeSet<String>,
    /// 2026-11-11: callables that grow a collection (`<-`). Their runtime
    /// lowering calls the resize helper, which is a barrier that suspends the
    /// enclosing region; a closed region must therefore own across it.
    growers: BTreeSet<String>,
    /// 2026-12-05 (#223): top-level defns whose direct self-calls are all in
    /// tail position (`analysis::tail_recursion` class `TailRecursive`). A
    /// member may become an iteration region only when it is also free of any
    /// other cycle back to itself. Set once per `analyze`, before root
    /// classification.
    self_tail: BTreeSet<String>,
    /// 2026-12-17 (#254): top-level `let` initializers (name, declared type,
    /// expression) used by the process-global lifetime proof. This is kept
    /// separate from callable region proofs so a private initializer can be
    /// reclaimed without pretending every unknown global call is private.
    initializer_expressions: Vec<(String, Option<crate::ast::Type>, Expr)>,
    initializer_unprovable: bool,
    /// 2026-12-17 (#254): `frgn` parameter ownership by effective Briev name.
    /// Each row is `(parameter name, ownership, type)`; absent ownership is
    /// unresolved intent, not permission to retain.
    foreign_params: BTreeMap<
        String,
        Vec<(
            String,
            Option<crate::ast::ForeignOwnership>,
            crate::ast::Type,
        )>,
    >,
    /// Calls to unannotated object-pointer foreign parameters. After the
    /// initializer provenance solve, any argument carrying initializer
    /// storage becomes a diagnosis at this boundary.
    unannotated_foreign_args: Vec<UnannotatedForeignArg>,
    /// True only for the isolated initializer-privacy graph: unannotated
    /// foreign calls do not capture every local binding, so unrelated
    /// aliases cannot hide a proof or create a false escape.
    initializer_proof: bool,
    /// 2026-12-06: synthetic callables for implicit-receiver member defns
    /// (`defn set_event(v) { event = v; }`). The receiver is params[0];
    /// body uses of a declared field name read/store the receiver's field.
    /// Maps the synthetic name (`Owner::method`) to the receiver field names.
    /// Undo by dropping the map and the registration branch; such members
    /// fall back to the unclassified shadow entry.
    implicit_receivers: BTreeMap<String, Vec<String>>,
    /// 2026-12-06 (escape partitioning): per owner, the parameter indices
    /// whose values are stored into an incoming receiver (`st.request = v`
    /// with `v` a parameter). The backend exports these at the owner's entry,
    /// unlinking them from every region frame, so the publisher's callers may
    /// keep their frames for everything else. Undo by dropping the map and the
    /// entry-export emission; publishers fall back to suspend barriers.
    publish_exports: BTreeMap<String, BTreeSet<usize>>,
    /// 2026-12-06: owners that store a value which is not one of their
    /// parameters into an incoming receiver. An entry export cannot cover it,
    /// so the owner keeps its barrier treatment.
    publish_uncovered: BTreeSet<String>,
    /// 2026-12-06 (escape partitioning): the synthesized "image" allocation
    /// every non-scalar callable carries (`register_result`). It models
    /// possible caller-side materialization; a real allocation of the owner is
    /// never this node. An image that reaches global storage must not bar its
    /// owner — nothing of the owner's actually survives the frame.
    /// Undo by removing the set and the skip in `plan`; images bar their
    /// owners again.
    image_nodes: BTreeSet<Node>,
}

impl Default for Graph {
    fn default() -> Self {
        Self {
            universe: crate::type_universe::TypeUniverse::new(),
            casts: std::sync::Arc::new(crate::casting::graph::CastingGraph::new()),
            return_types: BTreeMap::new(),
            generics: BTreeMap::new(),
            generic_transactions: BTreeMap::new(),
            bodies: BTreeMap::new(),
            built: BTreeSet::new(),
            handle_returns: BTreeSet::new(),
            default_encoding_targets: BTreeSet::new(),
            entry_nodes: BTreeSet::new(),
            user_operators: BTreeSet::new(),
            points: Vec::new(),
            constants: Vec::new(),
            memory: Vec::new(),
            container_storage: NodeSet::new(),
            interior_bases: NodeSet::new(),
            inexact_constants: BTreeSet::new(),
            constraints: Vec::new(),
            allocation_owner: BTreeMap::new(),
            owner_allocations: BTreeMap::new(),
            allocation_site: BTreeMap::new(),
            next_allocation_site: BTreeMap::new(),
            frame_calls: BTreeMap::new(),
            callables: BTreeMap::new(),
            globals: BTreeMap::new(),
            global_types: BTreeMap::new(),
            constructors: BTreeSet::new(),
            variant_types: BTreeMap::new(),
            escaped: BTreeSet::new(),
            loop_observations: None,
            unsupported: BTreeSet::new(),
            methods: BTreeMap::new(),
            incoming_store_owners: BTreeSet::new(),
            publication: Default::default(),
            publish_call_args: BTreeMap::new(),
            unmodeled_helpers: BTreeSet::new(),
            growers: BTreeSet::new(),
            self_tail: BTreeSet::new(),
            implicit_receivers: BTreeMap::new(),
            initializer_expressions: Vec::new(),
            initializer_unprovable: false,
            foreign_params: BTreeMap::new(),
            unannotated_foreign_args: Vec::new(),
            initializer_proof: false,
            publish_exports: BTreeMap::new(),
            publish_uncovered: BTreeSet::new(),
            image_nodes: BTreeSet::new(),
        }
    }
}

impl Graph {
    fn constructor_key(&self, name: &str) -> Option<String> {
        // 2026-12-04: an enum variant constructor is spelled with a `::`
        // qualifier (`Role::Assistant`), not a `.` field access. Stripping only
        // on `.` left every variant constructor unclassified, so any callable
        // that built an enum value became `unsupported` and propagated to a
        // barrier. Recognize both separators so the leaf matches the
        // registered variant name.
        let leaf = name.rsplit([':', '.']).next().unwrap_or(name);
        self.constructors.contains(leaf).then(|| leaf.into())
    }

    fn node(&mut self) -> Node {
        let node = self.points.len();
        self.points.push(NodeSet::new());
        self.constants.push(BTreeSet::new());
        self.memory.push(Default::default());
        node
    }

    fn root(&mut self) -> Node {
        let node = self.node();
        self.points[node].insert(node);
        node
    }

    fn unknown_value(&mut self) -> Node {
        let node = self.node();
        self.inexact_constants.insert(node);
        node
    }

    /// 2026-11-11: an externally supplied root summarizes arbitrary reachable
    /// storage, not an empty allocation. Its self-edge preserves provenance
    /// through any number of field/raw loads before publication. Only boundary
    /// roots get this summary; local allocations retain field precision. Retire
    /// with an equally conservative typed external-heap summary.
    fn external_storage(&mut self, root: Node) {
        storage::seed_external(&mut self.memory, root);
    }

    fn seed_incoming_storage(&mut self, owner: &str) {
        for param in self.callables[owner].params.clone() {
            self.external_storage(param);
            self.inexact_constants.insert(param);
        }
    }

    fn allocation(&mut self, owner: &str) -> Node {
        let root = self.root();
        let next = self.next_allocation_site.entry(owner.into()).or_insert(0);
        self.allocation_site.insert(root, *next);
        *next += 1;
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

    fn copy(&mut self, source: Node, target: Node) {
        self.constraints.push(Constraint::Copy(source, target));
    }

    fn global(&mut self, name: &str) -> Node {
        if let Some(node) = self.globals.get(name) {
            return *node;
        }
        let node = self.root();
        self.external_storage(node);
        self.inexact_constants.insert(node);
        self.globals.insert(name.into(), node);
        node
    }

    fn solve(&mut self) {
        self.publication
            .resolve(&mut self.incoming_store_owners, &mut self.publish_call_args);
        let constraints = std::mem::take(&mut self.constraints);
        let mut previous = vec![None; constraints.len()];
        let mut epoch = 0;
        while self.propagate_once(&constraints, &mut previous, &mut epoch) {}
        for constraint in &constraints {
            match constraint {
                Constraint::Syscall(number, args) => {
                    self.syscall(*number, args);
                }
                // 2026-12-11: a borrowing syscall retains nothing, so none of its
                // buffers escape.
                Constraint::BorrowingSyscall {
                    args, mask: None, ..
                } => {
                    let _ = args;
                }
                Constraint::BorrowingSyscall {
                    args,
                    mask: Some(rule),
                } => {
                    // Conditional borrowing: the solver owns the proof, so the
                    // decision lands here with the constant lattice in reach.
                    // `rule.0` is the argument INDEX; the proof needs its node.
                    let proved = args.get(rule.0).is_some_and(|argument| {
                        super::reclamation::socket_effects::mask_proves_absent(
                            *argument,
                            rule.1,
                            &self.constants,
                            &self.inexact_constants,
                        )
                    });
                    if !proved {
                        // The flags do not prove the buffer is unretained, so the
                        // arguments escape exactly as a capturing call's would.
                        let mut refs = NodeSet::new();
                        for argument in args {
                            refs.union_with(&self.points[*argument]);
                        }
                        extend(&mut self.escaped, refs.iter());
                    }
                }
                Constraint::EscapeContents(value) => {
                    let refs = self.contents(*value, None);
                    self.escaped.extend(refs.iter());
                }
                _ => {}
            }
        }
        self.constraints = constraints;
    }

    fn propagate_once(
        &mut self,
        constraints: &[Constraint],
        previous: &mut [Option<(usize, usize, u64)>],
        epoch: &mut u64,
    ) -> bool {
        let mut changed = false;
        for (constraint, last) in constraints.iter().zip(previous) {
            let inputs = constraint.inputs(
                &self.points,
                &self.constants,
                &self.inexact_constants,
                *epoch,
            );
            if inputs.is_some() && inputs == *last {
                continue;
            }
            let after = match (*last, inputs) {
                (Some((a, b, stamp)), Some((x, y, _))) if a == x && b == y => Some(stamp),
                _ => None,
            };
            *last = inputs;
            if self.apply(constraint, after, *epoch + 1) {
                changed = true;
                if matches!(
                    constraint,
                    Constraint::Store(..) | Constraint::FieldStore(..) | Constraint::CopyMemory(..)
                ) {
                    *epoch += 1;
                }
            }
        }
        changed
    }

    fn apply(&mut self, constraint: &Constraint, after: Option<u64>, next_epoch: u64) -> bool {
        match *constraint {
            Constraint::Bitwise(operator, left, right, result) => {
                self.bitwise_facts(operator, left, right, result)
            }
            Constraint::InteriorAddress(base, target) => {
                let roots = self.points[base].clone();
                self.interior_bases.union_with(&roots);
                self.points[target].union_with(&roots) | self.inexact_constants.insert(target)
            }
            Constraint::Copy(source, target) => propagate_copy(
                &mut self.points,
                &mut self.constants,
                &mut self.inexact_constants,
                source,
                target,
            ),
            Constraint::Load(base, result) => {
                let mut refs =
                    storage::contents_since(&self.points[base], &self.memory, None, after);
                // A raw element load sees stored values. The container's
                // backing storage stays reachable through the container.
                refs.subtract(&self.container_storage);
                self.points[result].union_with(&refs) | self.inexact_constants.insert(result)
            }
            Constraint::Store(base, value) => storage::store_at(
                &self.points[base],
                &mut self.memory,
                &self.points[value],
                next_epoch,
            ),
            Constraint::CopyMemory(source, target) => {
                let refs = storage::contents_since(&self.points[source], &self.memory, None, after);
                storage::store_at(&self.points[target], &mut self.memory, &refs, next_epoch)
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
                        changed = true;
                    }
                }
                changed
            }
        }
    }

    fn contents(&self, base: Node, field: Option<&str>) -> NodeSet {
        storage::contents(&self.points[base], &self.memory, field)
    }

    fn syscall(&mut self, number: Node, args: &[Node]) -> bool {
        // The platform table describes synchronous borrowing interfaces. A
        // borrowing syscall copies or reads its user buffers during the call
        // and retains nothing (write/read/getrandom/...), so the arguments do
        // NOT escape — the caller's region may reclaim them. An unknown number
        // remains capturing; this is never a helper-name rule.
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

    fn reachable(&self, roots: impl IntoIterator<Item = Node>) -> BTreeSet<Node> {
        storage::reachable(&self.memory, roots)
    }

    fn plan(&self) -> ReclamationPlan {
        let global_roots = self
            .globals
            .values()
            .flat_map(|node| self.points[*node].iter());
        let escaped = self.reachable(global_roots.chain(self.escaped.iter().copied()));
        let mut plan = ReclamationPlan {
            known: self.callables.keys().cloned().collect(),
            ..Default::default()
        };
        for root in &escaped {
            // 2026-12-06: a synthesized call image is a modeling artifact, not
            // storage the owner allocates. Excluding it from the escape proof
            // lets a producer whose only "escaping" allocation is its image be
            // demoted; any real allocation reaching globals still bars it.
            if self.image_nodes.contains(root) {
                continue;
            }
            if let Some(owner) = self.allocation_owner.get(root) {
                plan.escape_barriers.insert(owner.clone());
                // 2026-12-05 (#220 R1): a barrier without a recorded reason
                // is an unexplained suspend. Seed the reason at barrier
                // time; assert_plan_soundness catches anything that slips
                // through a future edit.
                plan.reasons
                    .entry(owner.clone())
                    .or_insert("region-owned allocation escapes the region".into());
            }
        }
        mark_interior_return_barriers(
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
        // Preserve the existing classification inputs: publishers remain barriers
        // here. analyze() may drop a publisher proven safe at every call site.
        plan.barriers = plan.escape_barriers.clone();
        plan.barriers.extend(publishers.iter().cloned());
        for (name, callable) in &self.callables {
            self.classify(name, callable, &mut plan);
        }
        // 2026-12-07: record untracked allocations — those not owned by any
        // region and not in a barrier. These are the silent fallback: the
        // compiler emits plain malloc with no owner.
        let region_owners: BTreeSet<_> = plan.regions.iter().cloned().collect();
        let barrier_owners: BTreeSet<_> = plan.barriers.iter().cloned().collect();
        for (root, owner) in &self.allocation_owner {
            if !region_owners.contains(owner) && !barrier_owners.contains(owner) {
                plan.untracked_allocations.insert(*root);
                plan.untracked_reasons.insert(
                    *root,
                    format!("allocation owned by {owner} is not region-owned or barriered"),
                );
            }
        }
        // 2026-12-07: record construction sites — returned aggregates that
        // carry no analysis_id in the per-site pass. Give them an
        // analysis_id so the partition can mark them, closing the
        // construction-site identity gap.
        for name in &self.handle_returns {
            if let Some(callable) = self.callables.get(name) {
                let result = callable.result;
                plan.construction_site_ids
                    .insert(result, format!("returned aggregate from {name}"));
            }
        }
        plan.publish_sites = self.publish_safety(&escaped);
        plan.closed_regions = self.closed_regions(&plan, &escaped);
        plan
    }

    /// 2026-11-09: for each publisher, whether every recorded call site passes a
    /// receiver argument that is a bare local of the caller and does not escape
    /// that caller (not global-reachable, not returned). Only then may the
    /// caller's region own the published storage.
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

    /// 2026-12-04 (#221/#220): true when `name`'s result lowers to a single
    /// pointer (`String`/`Ptr`), so the returned allocation can be unlinked by
    /// value at the frame boundary. A handle return (`List`, i64) cannot.
    fn returns_pointer(&self, name: &str) -> bool {
        self.return_types.get(name).is_some_and(|result| {
            *result.pointer.get_or_init(|| {
                self.casts.resolve_llvm_type(&self.universe, &result.ty, 64) == "ptr"
            })
        })
    }

    /// 2026-12-04 (#221/#220): a fresh owned pointer result may be transferred
    /// to the caller instead of refusing the region. The region frees its
    /// internal allocations; the backend unlinks the returned pointer from the
    /// frame and hands it back. All the ordinary region obligations still hold
    /// (the allocation must not survive in incoming storage, globals, or an
    /// external escape root), and only a direct allocation (never a
    /// `container_storage` backing reached through a handle) may be unlinked.
    fn transfer_candidate(
        &self,
        name: &str,
        callable: &Callable,
        barriers: &BTreeSet<String>,
    ) -> bool {
        if !self.returns_pointer(name) {
            return false;
        }
        if !self
            .call_closure(name, &BTreeSet::new())
            .is_disjoint(&self.unsupported)
        {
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

    /// 2026-12-05 (#223): a direct self-tail-recursive callable may own its
    /// allocations per loop ITERATION when no other callable can reach it back
    /// (pure direct self-recursion) and the ordinary region obligations hold:
    /// the closure is classified, it allocates, and none of its allocations
    /// can be reached from the returned value or from incoming storage. The
    /// backend scopes the frame to the loop iteration, so a fresh value the
    /// caller drops is reclaimed at the backedge. Self-call arguments are
    /// copied into the callee's parameters by the walk, so an owned value
    /// passed to the next iteration counts as incoming retention and refuses
    /// the candidate.
    fn iteration_candidate(
        &self,
        name: &str,
        callable: &Callable,
        barriers: &BTreeSet<String>,
    ) -> bool {
        if !self.self_tail.contains(name) {
            return false;
        }
        if callable.calls.iter().any(|callee| {
            callee != name && self.call_closure(callee, &BTreeSet::new()).contains(name)
        }) {
            return false;
        }
        if !self
            .call_closure(name, &BTreeSet::new())
            .is_disjoint(&self.unsupported)
        {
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

    /// 2026-12-05 (#223): grant a direct self-tail recursion an iteration
    /// region when the ordinary region obligations hold. The tail-loop
    /// lowering is its iteration-boundary consumer; the backend only scopes
    /// the frame when it actually lowers that loop.
    fn classify_iteration(
        &self,
        name: &str,
        callable: &Callable,
        plan: &mut ReclamationPlan,
    ) -> bool {
        if !self.iteration_candidate(name, callable, &plan.barriers) {
            return false;
        }
        plan.regions.insert(name.into());
        plan.iteration_regions.insert(name.into());
        true
    }

    fn classify(&self, name: &str, callable: &Callable, plan: &mut ReclamationPlan) {
        if plan.barriers.contains(name) {
            return;
        }
        if callable
            .calls
            .iter()
            .any(|callee| self.call_closure(callee, &BTreeSet::new()).contains(name))
        {
            // 2026-12-05 (#223): a direct self-tail recursion has a proved
            // iteration-boundary consumer — the tail-loop lowering leaves the
            // frame at the backedge. Grant the recursive callable a region so
            // its per-iteration transients are reclaimed each iteration
            // instead of accumulating to process exit.
            if self.classify_iteration(name, callable, plan) {
                return;
            }
            // 2026-11-04: an added return epilogue would block LLVM tail-call
            // elimination and turn a bounded sampling loop into stack growth.
            // Nested proved scopes still reclaim each iteration's values.
            // Retire this fallback with a proved recursive-iteration consumer.
            plan.reasons.insert(
                name.into(),
                "recursive region needs an iteration-boundary consumer".into(),
            );
            return;
        }
        if self.handle_returns.contains(name) {
            // 2026-12-04 (#221/#220): a fresh owned pointer result is
            // transferable — the region owns its internals and the backend
            // hands the result to the caller. Only a proven producer qualifies;
            // everything else keeps the conservative refusal.
            if self.transfer_candidate(name, callable, &plan.barriers) {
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
        if !self
            .call_closure(name, &BTreeSet::new())
            .is_disjoint(&self.unsupported)
        {
            plan.reasons
                .insert(name.into(), "callee effects are not classified".into());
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
            // 2026-11-07: when THIS callable's own allocation survives in
            // incoming storage it is not reclaimable with this frame. Mark the
            // owner a BARRIER, not merely "not a region": a non-region,
            // non-barrier callable lowers as INHERIT, which keeps the caller's
            // region active, so its region_malloc lands in that region and is
            // freed when the caller returns — the escaping handle then dangles.
            // A barrier suspends the caller's region, so the allocation falls
            // back to plain malloc. Only own allocations count: a caller-owned
            // allocation reached through an incoming parameter (a callee's
            // `handle_returns` result) is not this frame's to reclaim, and
            // flagging it would spuriously barrier a callable that is a safe
            // region.
            if owners.iter().any(|owner| owner.as_str() == name) {
                plan.barriers.insert(name.into());
            }
            plan.reasons.insert(
                name.into(),
                format!("allocation may survive in incoming storage: {owners:?}"),
            );
            return;
        }
        plan.regions.insert(name.into());
    }

    fn call_closure(&self, name: &str, barriers: &BTreeSet<String>) -> BTreeSet<String> {
        let mut found = BTreeSet::new();
        let mut pending = vec![name.to_string()];
        while let Some(name) = pending.pop() {
            if barriers.contains(&name) || !found.insert(name.clone()) {
                continue;
            }
            if let Some(callable) = self.callables.get(&name) {
                pending.extend(callable.calls.iter().cloned());
            }
        }
        // 2026-12-07: SCC fixpoint — include callables that are reachable from
        // any callable in the closure. This handles recursive folds: a
        // self-tail-recursive callable carrying a builder buffer across
        // iterations is classified as an iteration region, not a barrier.
        let mut changed = true;
        while changed {
            changed = false;
            let before = found.len();
            let to_add: Vec<String> = found
                .iter()
                .flat_map(|callable| {
                    self.callables
                        .get(callable)
                        .map(|c| {
                            c.calls
                                .iter()
                                .filter(|callee| {
                                    !barriers.contains(*callee) && !found.contains(*callee)
                                })
                                .cloned()
                                .collect::<Vec<String>>()
                        })
                        .unwrap_or_default()
                })
                .collect();
            for callee in to_add {
                found.insert(callee);
                changed = true;
            }
            if found.len() != before {
                changed = true;
            }
        }
        found
    }
}

/// 2026-12-27: both solvers merge immutable source facts into a distinct
/// destination. Borrow disjoint slots to avoid two temporary sets per edge.
/// If transfers ever replace facts, revisit self-copy and change detection.
pub(crate) fn propagate_copy(
    points: &mut [NodeSet],
    constants: &mut [BTreeSet<i64>],
    inexact: &mut BTreeSet<Node>,
    source: Node,
    target: Node,
) -> bool {
    if source == target {
        return false;
    }
    let [refs, dest] = points
        .get_disjoint_mut([source, target])
        .expect("valid copy edge");
    let [known, values] = constants
        .get_disjoint_mut([source, target])
        .expect("valid copy edge");
    let widened = inexact.contains(&source) && inexact.insert(target);
    dest.union_with(refs) | extend(values, known.iter().copied()) | widened
}

fn extend<T: Ord>(target: &mut BTreeSet<T>, values: impl IntoIterator<Item = T>) -> bool {
    let before = target.len();
    target.extend(values);
    target.len() != before
}

#[cfg(test)]
pub(crate) fn registration_facts_for_test(
    items: &[TopLevel],
) -> crate::hir::reclamation::RegistrationFacts {
    let mut graph = Graph::default();
    let live = std::collections::HashSet::new();
    walk::register(&mut graph, items, &live);
    let bodies = graph
        .bodies
        .iter()
        .map(|(name, body)| (name.clone(), (body.0.clone(), body.1.len())))
        .collect();
    let unsupported = graph.unsupported.clone();
    crate::hir::reclamation::RegistrationFacts {
        bodies,
        generics: graph.generics.keys().cloned().collect(),
        return_types: graph
            .return_types
            .iter()
            .map(|(name, result)| (name.clone(), result.ty.clone()))
            .collect(),
        entry_nodes: graph.entry_nodes.clone(),
        unsupported,
        constructors: graph.constructors.clone(),
        user_operators: graph.user_operators.clone(),
        methods: graph.methods.clone(),
        globals: graph.global_types.keys().cloned().collect(),
        global_types: graph.global_types.clone(),
    }
}

#[cfg(test)]
pub(crate) fn closed_initializers_for_test(items: &[TopLevel]) -> bool {
    walk::closed_initializers(items)
}

/// 2026-11-12: parity harness dump. Runs registration plus one `build_owner`
/// per body owner (mirroring `analyze`), then renders each ordered constraint
/// list with node identities canonicalised by first appearance. Raw node ids
/// are allocation-order artifacts; the structural dump is what HIR must match.
#[cfg(test)]
pub(crate) fn constraints_for_test(
    items: &[TopLevel],
    universe: Option<&crate::type_universe::TypeUniverse>,
) -> BTreeMap<String, Vec<String>> {
    let mut index = Graph::default();
    if let Some(universe) = universe {
        index.universe = universe.clone();
    }
    for item in items {
        if let TopLevel::ProtocolDef(protocol) = item {
            std::sync::Arc::make_mut(&mut index.casts).register_protocol_def(protocol);
        }
    }
    walk::register(&mut index, items, &std::collections::HashSet::new());
    dump_constraints(&index)
}

#[cfg(test)]
fn dump_constraints(index: &Graph) -> BTreeMap<String, Vec<String>> {
    let owners: Vec<_> = index.bodies.keys().cloned().collect();
    let mut dumped = BTreeMap::new();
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
            render_constraints_for_test(&graph.constraints),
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
    for (name, callable) in &calls_graph.callables {
        let calls = callable.calls.iter().cloned().collect();
        dumped.insert(format!("calls:{name}"), calls);
    }
    dumped
}

#[cfg(test)]
pub(crate) fn render_constraints_for_test(constraints: &[Constraint]) -> Vec<String> {
    let mut names = BTreeMap::new();
    constraints
        .iter()
        .map(|constraint| render_constraint(constraint, &mut names))
        .collect()
}

#[cfg(test)]
fn render_constraint(constraint: &Constraint, names: &mut BTreeMap<Node, usize>) -> String {
    let mut node = |value: Node| -> String {
        let next = names.len();
        let id = *names.entry(value).or_insert(next);
        format!("n{id}")
    };
    match constraint {
        Constraint::Bitwise(operator, left, right, result) => format!(
            "bitwise {operator:?} {} {} -> {}",
            node(*left),
            node(*right),
            node(*result)
        ),
        Constraint::InteriorAddress(base, target) => {
            format!("interior-address {} {}", node(*base), node(*target))
        }
        Constraint::Copy(source, target) => format!("copy {} {}", node(*source), node(*target)),
        Constraint::Load(base, result) => format!("load {} {}", node(*base), node(*result)),
        Constraint::Store(base, value) => format!("store {} {}", node(*base), node(*value)),
        Constraint::CopyMemory(source, target) => {
            format!("copy-memory {} {}", node(*source), node(*target))
        }
        Constraint::Syscall(number, args) => {
            let args: Vec<_> = args.iter().map(|arg| node(*arg)).collect();
            format!("syscall {} [{}]", node(*number), args.join(", "))
        }
        Constraint::BorrowingSyscall { args, mask } => {
            let args: Vec<_> = args.iter().map(|arg| node(*arg)).collect();
            match mask {
                None => format!("borrowing-syscall [{}]", args.join(", ")),
                Some((argument, absent)) => format!(
                    "conditional-borrowing-syscall [{}] unless arg{argument} has {absent:#x}",
                    args.join(", ")
                ),
            }
        }
        Constraint::EscapeContents(value) => format!("escape-contents {}", node(*value)),
        Constraint::FieldLoad(base, field, target) => {
            format!("field-load {} {field:?} {}", node(*base), node(*target))
        }
        Constraint::FieldStore(base, field, value) => {
            format!("field-store {} {field:?} {}", node(*base), node(*value))
        }
    }
}

/// 2026-12-05 (#220 R1): D31 is a REPORTING contract — a barrier is legal
/// only when the plan explains it. `plan.barriers` is seeded by the
/// escape/unsupported/publish sets and then extended by `classify`; any
/// barrier without a `reasons` entry is an unexplained suspend: the
/// compiler asserts a reclamation it cannot justify, which is strictly
/// worse than a reported fallback. The escape and unsupported reasons are
/// seeded at barrier time in `plan()`; `classify` records its own.
/// Undo: delete this assertion and the `plan.reasons` seeding in
/// `plan()`/`classify`.
pub fn assert_plan_soundness(result: &ReclamationPlan) {
    let missing: Vec<&String> = result
        .barriers
        .iter()
        .filter(|name| !result.reasons.contains_key(*name))
        .collect();
    assert!(
        missing.is_empty(),
        "reclamation barrier without a recorded reason: {missing:?}"
    );
    // 2026-12-07: closed untracked set — every untracked allocation has a reason.
    let untracked_missing: Vec<&usize> = result
        .untracked_allocations
        .iter()
        .filter(|node| !result.untracked_reasons.contains_key(*node))
        .collect();
    assert!(
        untracked_missing.is_empty(),
        "reclamation untracked allocation without a recorded reason: {untracked_missing:?}"
    );
}

pub fn analyze(
    items: &[TopLevel],
    live: &std::collections::HashSet<String>,
    universe: Option<&crate::type_universe::TypeUniverse>,
) -> ReclamationPlan {
    AstAnalysis::new(items, live, universe).reclamation()
}

/// Share declaration registration between the loop proof and the optional
/// whole-program AST solver. A HIR build without a candidate needs neither.
pub(crate) struct AstAnalysis<'a> {
    items: &'a [TopLevel],
    live: &'a std::collections::HashSet<String>,
    universe: Option<&'a crate::type_universe::TypeUniverse>,
    index: std::cell::OnceCell<Graph>,
}

impl<'a> AstAnalysis<'a> {
    pub(crate) fn new(
        items: &'a [TopLevel],
        live: &'a std::collections::HashSet<String>,
        universe: Option<&'a crate::type_universe::TypeUniverse>,
    ) -> Self {
        Self {
            items,
            live,
            universe,
            index: Default::default(),
        }
    }

    fn index(&self) -> &Graph {
        self.index
            .get_or_init(|| declaration_index(self.items, self.live, self.universe))
    }

    pub(crate) fn reclamation(&self) -> ReclamationPlan {
        solve_reclamation(self.items, self.index())
    }

    pub(crate) fn overwrite_loops(&self, plan: &ReclamationPlan) -> overwrite_loop::Plan {
        overwrite_loop::analyze(self.items, self, plan)
    }
}

fn declaration_index(
    items: &[TopLevel],
    live: &std::collections::HashSet<String>,
    universe: Option<&crate::type_universe::TypeUniverse>,
) -> Graph {
    let mut index = Graph::default();
    if let Some(universe) = universe {
        index.universe = universe.clone();
    }
    for item in items {
        if let TopLevel::ProtocolDef(protocol) = item {
            std::sync::Arc::make_mut(&mut index.casts).register_protocol_def(protocol);
        }
    }
    // 2026-12-05 (#223): the iteration-boundary consumer for a recursive
    // region is the tail-loop lowering. Only defns the tail-recursion proof
    // classifies `TailRecursive` may become iteration regions.
    index.self_tail = crate::analysis::tail_recursion::build_tail_recursion_plan(items)
        .defns
        .into_iter()
        .filter(|(_, class)| {
            *class == crate::analysis::tail_recursion::TailRecursionClass::TailRecursive
        })
        .map(|(name, _)| name)
        .collect();
    walk::register(&mut index, items, live);
    if std::env::var_os("BRIEV_DIAG_RECLAMATION").is_some() {
        eprintln!(
            "reclamation AST declared user operators: {:?}",
            index.user_operators
        );
    }
    index
}

/// Result of the process-global initializer ownership proof (#254).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GlobalInitializerAnalysis {
    /// Every direct process-global initializer allocation is proven private
    /// and can be reclaimed when the entry region ends.
    pub reclaimable: bool,
    /// Unresolved `frgn` boundaries reached by initializer storage. These are
    /// hard diagnostics: the compiler refuses to guess between borrow/consume.
    pub errors: Vec<String>,
}

/// Prove process-global initializer ownership from the source declarations.
/// This is deliberately separate from callable region inference: a private
/// initializer is a process-lifetime proof, not a per-call escape proof.
pub fn analyze_global_initializers(
    items: &[TopLevel],
    universe: Option<&crate::type_universe::TypeUniverse>,
) -> GlobalInitializerAnalysis {
    let index = declaration_index(items, &Default::default(), universe);
    initializer_privacy(&index)
}

fn initializer_privacy(index: &Graph) -> GlobalInitializerAnalysis {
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

fn initializer_expressions_are_provable(index: &Graph) -> bool {
    let mut direct_allocation = false;
    for (_, ty, expr) in &index.initializer_expressions {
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

fn initializer_analysis_graph(index: &Graph) -> Graph {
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

fn initializer_allocations(graph: &Graph) -> BTreeSet<Node> {
    graph
        .owner_allocations
        .get(GLOBAL_INIT_OWNER)
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .collect()
}

fn initializer_escaped(graph: &Graph, allocations: &BTreeSet<Node>) -> bool {
    let mut external = graph.escaped.clone();
    if let Some(sink) = graph.globals.get("$external") {
        external.extend(graph.points[*sink].iter());
    }
    allocations
        .iter()
        .any(|allocation| external.contains(allocation))
}

fn initializer_foreign_errors(graph: &Graph, allocations: &BTreeSet<Node>) -> Vec<String> {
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

fn apply_initializer_entry(items: &[TopLevel], index: &Graph, result: &mut ReclamationPlan) {
    let initializer = analyze_global_initializers(items, Some(&index.universe));
    result.initializer_reclamation_private = initializer.reclaimable;
    result.ownership_errors = initializer.errors;
    result.classify_entry(
        &index.entry_nodes,
        || walk::closed_initializers(items),
        initializer.reclaimable,
    );
}

pub(crate) fn initializer_type_is_scalar(
    ty: Option<&crate::ast::Type>,
    universe: &crate::type_universe::TypeUniverse,
) -> bool {
    let Some(ty) = ty else {
        return false;
    };
    if let Some(category) = crate::type_universe::protocol_category(universe, ty) {
        return matches!(
            category.as_str(),
            "Int" | "UInt" | "Bool" | "Float" | "Char" | "Bit"
        );
    }
    match ty {
        crate::ast::Type::Bits(_) | crate::ast::Type::Void => true,
        crate::ast::Type::Custom(name) => is_scalar_type_name(name),
        _ => false,
    }
}

fn is_scalar_type_name(name: &str) -> bool {
    matches!(
        name,
        "Int" | "UInt" | "Bool" | "Float" | "Float64" | "Char" | "Bit"
    )
}

fn initializer_is_static_literal(expr: &Expr) -> bool {
    matches!(
        expr,
        Expr::Quoted(_)
            | Expr::Decimal(_)
            | Expr::Bool(_)
            | Expr::Float(_)
            | Expr::Char(_)
            | Expr::TaggedLiteral(_, _)
            | Expr::TaggedQuotedLiteral(_, _)
    )
}

fn initializer_is_direct_allocation(expr: &Expr) -> bool {
    match expr {
        // `Malloc#(8) as Ptr<Byte>` is the common raw-pointer initializer.
        Expr::Cast(inner, _) => initializer_is_direct_allocation(inner),
        Expr::List(_)
        | Expr::StructLiteral { .. }
        | Expr::Tuple(_)
        | Expr::Slice { .. }
        | Expr::AddrOf(_) => true,
        Expr::Call(name, _, _) => matches!(
            name.as_str(),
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

fn solve_reclamation(items: &[TopLevel], index: &Graph) -> ReclamationPlan {
    let owners: Vec<_> = index.bodies.keys().cloned().collect();
    let mut result = ReclamationPlan::default();
    let mut accumulator = Accumulator::default();
    let mut frames = frame::FrameSummary::default();
    owner_jobs::for_each_ordered(
        &owners,
        |owner| {
            let mut graph = index.clone();
            graph.seed_incoming_storage(owner);
            walk::build_owner(&mut graph, owner);
            graph.solve();
            let plan = graph.plan();
            if std::env::var_os("BRIEV_DIAG_RECLAMATION").is_some() {
                eprintln!(
                    "reclamation root {owner}: barriers={:?}, closed={:?}, regions={:?}, reasons={:?}, unsupported={:?}",
                    plan.barriers,
                    plan.closed_regions,
                    plan.regions,
                    plan.reasons,
                    graph.unsupported
                );
            }
            let frame_summary = graph.frame_summary();
            let dependencies = graph
                .built
                .iter()
                .map(|name| (name.clone(), graph.call_closure(name, &Default::default())))
                .collect();
            let facts = RootFacts {
                allocating: graph.owner_allocations.into_keys().collect(),
                dependencies,
                default_encoding_targets: graph.default_encoding_targets,
                publish_exports: graph.publish_exports,
                publish_uncovered: graph.publish_uncovered,
            };
            (facts, plan, frame_summary)
        },
        |owner, (facts, plan, frame_summary)| {
            frames.absorb(frame_summary);
            accumulator.absorb(owner, facts, plan, &mut result);
        },
    );
    accumulator.reclassify_safe_publishers(&mut result);
    // 2026-12-06 (escape partitioning): a publisher whose every stored value
    // is one of its own parameters is protected by an entry export — the value
    // is unlinked from every frame when the publisher is entered, so the
    // receiver owns it no matter which frame its caller had active. Such a
    // publisher stops being a suspend barrier, and its callers keep their
    // frames for everything else. A publisher with a computed store
    // (`p.field = a + b`) keeps the barrier treatment: an entry export cannot
    // cover that value.
    result.barriers.retain(|name| {
        !(accumulator.publish_exports.contains_key(name)
            && !accumulator.publish_uncovered.contains(name)
            && accumulator.publish_only.contains(name)
            && !accumulator.escape_barriers.contains(name))
    });
    result.publish_exports = std::mem::take(&mut accumulator.publish_exports);
    // 2026-12-04 (escape-partitioned ownership): a callable proven a transfer
    // region in its OWN root is never a barrier. Its escape proof is a property
    // of its body — no allocation it owns reaches its own globals/incoming
    // storage, and its result is a fresh pointer the transfer re-homes. Another
    // root may mark it an escape barrier because *its caller* publishes the
    // returned value; that escape is the caller's, handled by the transfer at
    // the return, so it must not demote the producer to a suspend barrier (which
    // would strand the producer's transient allocations). Undo by dropping
    // `own_transfer`; transfer regions fall back to the union's conservative
    // barrier classification.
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
    // 2026-12-05 (#223): the iteration fact travels with the region.
    result.iteration_regions = std::mem::take(&mut accumulator.iteration_regions);
    result
        .iteration_regions
        .retain(|owner| result.regions.contains(owner));
    apply_initializer_entry(items, index, &mut result);
    let _ = settle_frame_inheritance(&mut result, &frames, &index.entry_nodes);
    result
        .regions
        .retain(|owner| !index.entry_nodes.contains(owner));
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
    accumulator.finish_mutating(&mut result);
    assert_plan_soundness(&result);
    result
}

/// Apply the proven-empty frame fact after the merged plan settles:
/// iteration regions with no inheriting allocation fall back to the ordinary
/// recursive refusal, and every remaining empty region (plus the entry frame)
/// is recorded for LLVM frame elision. Both frontends call the same helper so
/// their `ReclamationPlan` parity remains exact.
pub(crate) fn settle_frame_inheritance(
    plan: &mut ReclamationPlan,
    summary: &frame::FrameSummary,
    entry_nodes: &BTreeSet<String>,
) -> frame::FrameInheritanceEvidence {
    let mut evidence = frame::analyze(summary, plan);
    let mut pruned = Vec::new();
    for name in plan.iteration_regions.clone() {
        if evidence.proven_empty(&name) {
            pruned.push(name);
        }
    }
    for name in &pruned {
        plan.iteration_regions.remove(name);
        plan.regions.remove(name);
        plan.closed_regions.remove(name);
        plan.transfer_returns.remove(name);
        plan.reasons
            .entry(name.clone())
            .or_insert_with(|| "recursive region needs an iteration-boundary consumer".into());
    }
    if !pruned.is_empty() {
        evidence = frame::analyze(summary, plan);
    }
    let empty: BTreeSet<String> = plan
        .regions
        .iter()
        .filter(|name| evidence.proven_empty(name))
        .cloned()
        .collect();
    if (plan.entry_region || plan.post_init_entry_region) && entry_nodes.len() == 1 {
        if let Some(entry) = entry_nodes.iter().next() {
            if evidence.proven_empty(entry) {
                plan.frame_elided.insert("main".into());
            }
        }
    }
    plan.frame_elided.extend(empty);
    evidence
}

/// Per-owner accumulation of the plan inputs `analyze` unions across roots.
#[derive(Default)]
struct Accumulator {
    dependencies: BTreeMap<String, BTreeSet<String>>,
    allocating: BTreeSet<String>,
    publish_only: BTreeSet<String>,
    escape_barriers: BTreeSet<String>,
    publish_sites: BTreeMap<String, Vec<bool>>,
    closed_regions: BTreeSet<String>,
    /// 2026-12-04: callables proven transfer regions in their OWN root. These
    /// are never demoted to barriers by another root's escape proof (the
    /// escape is the caller's, re-homed by the transfer at the return).
    own_transfer: BTreeSet<String>,
    /// 2026-12-05: callables proven iteration regions in their OWN root.
    iteration_regions: BTreeSet<String>,
    /// 2026-12-06: per-publisher exported parameter indices (union across
    /// roots). A store into an incoming receiver of a parameter value is a
    /// body property, so the union is the right accumulation.
    publish_exports: BTreeMap<String, BTreeSet<usize>>,
    /// 2026-12-06: owners with a stored value that is not one of their
    /// parameters (cannot be covered by an entry export).
    publish_uncovered: BTreeSet<String>,
}

/// 2026-12-20: Merge barriers and explanations, preferring the first specific barrier
/// explanation over an earlier non-barrier explanation for the same name.
/// Retire when each verdict carries its own explanation.
pub(crate) fn merge_barrier_reasons(
    barriers: &mut BTreeSet<String>,
    reasons: &mut BTreeMap<String, String>,
    incoming_barriers: BTreeSet<String>,
    incoming_reasons: BTreeMap<String, String>,
) {
    for (name, reason) in incoming_reasons {
        if !reasons.contains_key(&name)
            || (incoming_barriers.contains(&name) && !barriers.contains(&name))
        {
            reasons.insert(name, reason);
        }
    }
    barriers.extend(incoming_barriers);
}

impl Accumulator {
    fn absorb(
        &mut self,
        owner: &str,
        facts: RootFacts,
        plan: ReclamationPlan,
        result: &mut ReclamationPlan,
    ) {
        self.allocating.extend(facts.allocating);
        for (name, calls) in facts.dependencies {
            self.dependencies.entry(name).or_default().extend(calls);
        }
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
        // 2026-12-05 (#220 R1): a root's plan records reasons for barriers it
        // seeded (escape owners, unsupported, publishers) and classified,
        // which may include other callables. Merge the whole map so the
        // accumulated plan stays consistent with `result.barriers`; the first
        // barrier reason wins, otherwise the first reason in sorted-owner order.
        merge_barrier_reasons(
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

    /// 2026-11-09: a publisher barriered only for publish-into-incoming may be
    /// reclaimed by its caller's region when EVERY call site passes a receiver
    /// that is a non-escaping local of the caller. Never override an
    /// escape-derived barrier.
    fn reclassify_safe_publishers(&self, result: &mut ReclamationPlan) {
        let safe = self.safe_publishers();
        result.barriers.retain(|name| {
            !(safe.contains(name)
                && self.publish_only.contains(name)
                && !self.escape_barriers.contains(name))
        });
    }

    fn safe_publishers(&self) -> BTreeSet<String> {
        self.publish_sites
            .iter()
            .filter(|(_, sites)| !sites.is_empty() && sites.iter().all(|safe| *safe))
            .map(|(publisher, _)| publisher.clone())
            .collect()
    }

    fn finish_mutating(self, result: &mut ReclamationPlan) {
        let mut allocating = self.allocating;
        allocating.extend(result.regions.iter().cloned());
        allocating.extend(result.barriers.iter().cloned());
        result.mutating = self
            .dependencies
            .into_iter()
            .filter(|(_, calls)| !calls.is_disjoint(&allocating))
            .map(|(owner, _)| owner)
            .collect();
    }
}

#[cfg(all(feature = "kani", feature = "kani_full"))]
mod kani_full_tests {
    use super::*;

    #[kani::proof]
    #[kani::unwind(256)]
    fn escaped_aliases_never_license_reclamation() {
        let mut graph = Graph::default();
        let incoming = graph.root();
        let result = graph.node();
        graph.callables.insert(
            "proof".into(),
            Callable {
                params: vec![incoming],
                result,
                calls: BTreeSet::new(),
            },
        );
        let owned = graph.allocation("proof");
        let alias = graph.node();
        graph.copy(owned, alias);
        if kani::any::<bool>() {
            graph.constraints.push(Constraint::Store(owned, alias));
        }
        if kani::any::<bool>() {
            graph.copy(alias, result);
        } else {
            graph
                .constraints
                .push(Constraint::FieldStore(incoming, "saved".into(), alias));
        }
        graph.solve();
        assert!(!graph.plan().regions.contains("proof"));
    }

    #[kani::proof]
    #[kani::unwind(256)]
    fn closed_local_aliases_license_reclamation() {
        let mut graph = Graph::default();
        let incoming = graph.root();
        let result = graph.node();
        graph.callables.insert(
            "proof".into(),
            Callable {
                params: vec![incoming],
                result,
                calls: BTreeSet::new(),
            },
        );
        let owned = graph.allocation("proof");
        let alias = graph.node();
        graph.copy(owned, alias);
        if kani::any::<bool>() {
            graph.constraints.push(Constraint::Store(owned, alias));
        }
        graph.solve();
        assert!(graph.plan().regions.contains("proof"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nested_incoming_publication_is_not_a_closed_region() {
        let plan = derive(include_str!(
            "../../tests/fixtures/load/reclamation_incoming_storage.bv"
        ));
        assert!(!plan.closed_regions.contains("publish_nested"), "{plan:?}");
        assert!(plan.barriers.contains("publish_storage"), "{plan:?}");
        assert!(plan.closed_regions.is_subset(&plan.regions));
    }

    #[test]
    fn non_direct_initializer_delays_a_proven_entry_region() {
        let plan = derive(
            r#"
            defn source() -> Ptr { term Malloc#(32); };
            let retained: Ptr = source();
            node entry [true][true] {
                let local: Ptr = Malloc#(32);
                Store#(local,42,8);
                endprogram;
            };
        "#,
        );
        assert!(!plan.entry_region, "{plan:?}");
        assert!(plan.post_init_entry_region, "{plan:?}");
        assert!(!plan.initializer_reclamation_private, "{plan:?}");
    }

    #[test]
    fn private_direct_global_allocation_keeps_the_entry_region() {
        let plan = derive(
            r#"
            let retained: Ptr = Malloc#(32);
            node entry [true][true] {
                let local: Ptr = Malloc#(32);
                Store#(local,42,8);
                endprogram;
            };
        "#,
        );
        assert!(plan.entry_region, "{plan:?}");
        assert!(!plan.post_init_entry_region, "{plan:?}");
        assert!(plan.initializer_reclamation_private, "{plan:?}");
    }

    #[test]
    fn an_unknown_reactor_condition_prevents_an_entry_region() {
        let plan = derive(
            r#"
            node entry [external_condition()][true] {
                let local: Ptr = Malloc#(32);
                Store#(local,42,8);
                endprogram;
            };
        "#,
        );
        assert!(!plan.entry_region, "{plan:?}");
        assert!(!plan.post_init_entry_region, "{plan:?}");
    }

    #[test]
    fn computed_or_partly_unknown_syscall_numbers_never_prove_borrowing() {
        let plan = derive(
            r#"
            defn inspect(number: Int) -> Bool {
                let pointer: Ptr = Malloc#(32);
                SysCall#(number+1,pointer);
                term true;
            };
        "#,
        );
        assert!(!plan.regions.contains("inspect"), "{plan:?}");
        let mut graph = Graph::default();
        let known = graph.node();
        graph.constants[known].insert(1);
        let unknown = graph.unknown_value();
        let merged = graph.node();
        graph.copy(known, merged);
        graph.copy(unknown, merged);
        let pointer = graph.allocation("proof");
        graph
            .constraints
            .push(Constraint::Syscall(merged, vec![pointer]));
        graph.solve();
        assert!(graph.escaped.contains(&pointer));
    }

    #[test]
    fn process_entry_region_does_not_depend_on_a_source_node_name() {
        let plan = derive(
            r#"
            let done: Bool = false;
            node arbitrary_entry [!done][done] {
                let pointer: Ptr = Malloc#(32);
                Store#(pointer,42,8);
                endprogram;
            };
        "#,
        );
        assert!(plan.entry_region, "{plan:?}");
        assert!(!plan.regions.contains("arbitrary_entry"));
    }

    #[test]
    fn enum_variant_constructor_is_classified() {
        // 2026-12-04: a `::`-qualified variant constructor (`Role::Assistant`)
        // is a fresh aggregate of the current callable, not an unclassified
        // call. Before this, any callable that built an enum value was
        // `unsupported`, and that propagated to every caller's closure.
        let plan = derive(
            r#"
            enum Role { System, User, Assistant, Tool };
            defn pick(n: Int) -> Int {
                let role: Role = Role.Assistant;
                term match role {
                    Role.System => 0, Role.User => 1, Role.Assistant => 2, Role.Tool => 3
                };
            };
        "#,
        );
        assert!(!plan.barriers.contains("pick"), "{plan:?}");
        assert!(!plan.reasons.contains_key("pick"), "{plan:?}");
    }

    #[test]
    fn unresolved_struct_field_operand_does_not_unclassify_its_callable() {
        // 2026-12-04: `struct`-field reads resolve to no type in the reclamation
        // universe. Treating that resolution gap as a user-operator effect
        // marked the whole callable `unsupported`; it must instead be a
        // conservative capture that leaves the callable classifiable.
        let plan = derive(
            r#"
            struct Row { ok: Bool; text: String; xs: List<String>; };
            defn read(row: Row) -> String {
                when row.ok == false { term row.text; };
                term row.xs[0];
            };
        "#,
        );
        assert!(!plan.barriers.contains("read"), "{plan:?}");
    }

    #[test]
    fn implicit_receiver_member_call_is_classified() {
        // 2026-12-06: an implicit-receiver setter (`defn set_event(v) {
        // event = v; }`) used to be an unresolved method call — capture +
        // `unsupported`, which propagated to every caller's closure (the
        // codebender turn path was barred end to end). It is now a synthetic
        // receiver-parameter callable: `self` is params[0], a bare field
        // store is a store through the receiver, and the publication analysis
        // sees the receiving callable exactly like the explicit spelling
        // `p.event = v`.
        let plan = derive(
            r#"
            obj P { event: String;
                defn set_event(v: String) [true][event == v] { event = v; };
            };
            defn fill(p: P, s: String) -> Void { p.set_event(s); term; };
        "#,
        );
        assert!(plan.known.contains("P::set_event"), "{plan:?}");
        assert!(
            !plan
                .reasons
                .get("fill")
                .is_some_and(|reason| reason == "callee effects are not classified"),
            "{plan:?}"
        );
        // The receiver is a parameter of `fill`, so no call site is a proven
        // non-escaping local, but the stored value is `fill`'s own parameter:
        // it is exported at the setter's entry, and the setter is not a
        // suspend barrier.
        assert!(
            plan.publish_exports
                .get("P::set_event")
                .is_some_and(|indices| indices.contains(&1)),
            "{plan:?}"
        );
        assert!(!plan.barriers.contains("P::set_event"), "{plan:?}");
    }

    #[test]
    fn an_implicit_receiver_store_into_a_local_is_not_a_barrier() {
        // A local receiver that neither escapes nor is returned licenses the
        // caller's region to own the published storage — the same
        // publisher-reclassification rule the explicit receiver uses.
        let plan = derive(
            r#"
            obj P { event: String;
                defn set_event(v: String) [true][event == v] { event = v; };
            };
            defn local_only() -> Int {
                let q: P = P { event: "" };
                q.set_event("x" + q.event);
                term q.event::Length;
            };
        "#,
        );
        assert!(!plan.barriers.contains("P::set_event"), "{plan:?}");
    }

    #[test]
    fn a_publisher_storing_a_parameter_exports_it_instead_of_barriering() {
        // 2026-12-06 (escape partitioning): `set_request(v)` stores its own
        // parameter into its receiver. The value is unlinked from every frame
        // at the publisher's entry (`__briev_region_export`), so the caller's
        // frame may keep owning everything else; the publisher is no longer a
        // suspend barrier.
        let plan = derive(
            r#"
            obj St { request: String;
                defn set_request(v: String) [true][request == v] { request = v; };
            };
            defn store_it(st: St, s: String) -> Void { st.set_request(s); term; };
        "#,
        );
        assert!(
            plan.publish_exports
                .get("St::set_request")
                .is_some_and(|indices| indices.contains(&1)),
            "{plan:?}"
        );
        assert!(!plan.barriers.contains("St::set_request"), "{plan:?}");
    }

    #[test]
    fn a_publisher_storing_a_computed_value_stays_a_barrier() {
        // A value assembled on the way in (`request = a + b`) cannot be
        // unlinked at entry; the publisher keeps the all-or-nothing barrier
        // treatment so the caller's frame never frees storage it retained.
        let plan = derive(
            r#"
            obj St { request: String;
                defn append(a: String, b: String) [true][request == a] { request = a + b; };
            };
            defn store_it(st: St, s: String) -> Void { st.append(s, s); term; };
        "#,
        );
        assert!(!plan.publish_exports.contains_key("St::append"), "{plan:?}");
        assert!(plan.barriers.contains("St::append"), "{plan:?}");
    }

    #[test]
    fn a_publisher_storing_a_scalar_parameter_is_not_a_barrier() {
        // A scalar store cannot dangle and allocates nothing: the publisher is
        // demoted without any export.
        let plan = derive(
            r#"
            obj St { count: Int;
                defn set_count(v: Int) [true][count == v] { count = v; };
            };
            defn store_it(st: St, n: Int) -> Void { st.set_count(n); term; };
        "#,
        );
        assert!(!plan.barriers.contains("St::set_count"), "{plan:?}");
    }

    #[test]
    fn a_call_image_escape_does_not_bar_its_owner() {
        // 2026-12-06: every non-scalar callable carries a synthesized "image"
        // allocation modelling caller-side materialization. Storing a call
        // result in a global makes the images of the whole call chain
        // reachable; that is the caller's retention, not the producer's. A
        // producer whose only escaping node is its image allocates nothing
        // that survives and must not be a suspend barrier.
        let plan = derive(
            r#"
            let held: Int = 0;
            defn forward(x: Ptr) -> Ptr { term x; };
            defn store(x: Ptr) -> Void { held = forward(x) as Int; term; };
        "#,
        );
        assert!(!plan.barriers.contains("forward"), "{plan:?}");
    }

    #[test]
    fn a_transfer_region_is_not_demoted_by_a_caller_escape() {
        // 2026-12-04 (escape-partitioned ownership): `make` is a transfer region
        // in its own root — it owns and frees its internals and hands its fresh
        // result to the caller. A caller that stores that result in a global
        // makes the allocation globally reachable, but that escape is the
        // caller's, re-homed by the transfer at the return; it must not demote
        // the producer to a suspend barrier (which would strand its internals).
        let plan = derive(
            r#"
            let published: Int = 0;
            defn make(n: Int) -> Ptr { term Malloc#(n); };
            defn publish(n: Int) -> Void { published = make(n) as Int; term; };
        "#,
        );
        assert!(plan.transfer_returns.contains("make"), "{plan:?}");
        assert!(!plan.barriers.contains("make"), "{plan:?}");
    }

    #[test]
    fn a_self_tail_loop_dropping_a_fresh_value_is_an_iteration_region() {
        // 2026-12-05 (#223): the direct self-tail recursion has a proved
        // iteration-boundary consumer (the tail-loop lowering), so the fresh
        // value dropped each iteration may be reclaimed at the backedge. It
        // must not fall back to the recursion refusal (INHERIT: never freed).
        let plan = derive(
            r#"
            defn drop_at(i: Int, n: Int, sink: Int)
                [i >= 0 && n >= 0][term >= i]
                -> Int
            {
                when i >= n { term i; };
                let p: Ptr = Malloc#(32);
                Store#(p, 7, 8);
                term drop_at(i + 1, n, sink + (Load#(p, 8) as Int));
            };
        "#,
        );
        assert!(plan.regions.contains("drop_at"), "{plan:?}");
        assert!(plan.iteration_regions.contains("drop_at"), "{plan:?}");
        assert!(!plan.frame_elided.contains("drop_at"), "{plan:?}");
        assert!(!plan.reasons.contains_key("drop_at"), "{plan:?}");
    }

    #[test]
    fn a_child_region_does_not_keep_a_self_tail_frame() {
        let plan = derive(
            r#"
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
        "#,
        );
        assert!(plan.regions.contains("step"), "{plan:?}");
        assert!(!plan.iteration_regions.contains("loop"), "{plan:?}");
        assert!(!plan.regions.contains("loop"), "{plan:?}");
    }

    #[test]
    fn a_non_region_callees_allocation_keeps_the_self_tail_frame() {
        let plan = derive(
            r#"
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
        "#,
        );
        assert!(plan.iteration_regions.contains("loop"), "{plan:?}");
        assert!(!plan.frame_elided.contains("loop"), "{plan:?}");
    }

    #[test]
    fn mutual_recursion_is_not_an_iteration_region() {
        // The iteration-boundary consumer is the DIRECT self-call loop: a
        // cycle through another callable has no backedge to enter/leave at.
        let plan = derive(
            r#"
            defn a(i: Int) -> Int { when i <= 0 { term 0; }; term b(i - 1); };
            defn b(i: Int) -> Int {
                when i <= 0 { term Malloc#(8) as Int; };
                term a(i - 1);
            };
        "#,
        );
        assert!(!plan.iteration_regions.contains("a"), "{plan:?}");
        assert!(!plan.iteration_regions.contains("b"), "{plan:?}");
    }

    #[test]
    fn a_self_call_carrying_an_owned_value_is_not_an_iteration_region() {
        // Self-call arguments are next iteration's inputs: an allocation that
        // reaches one survives the backedge and must not be freed there.
        let plan = derive(
            r#"
            defn carry(i: Int, prior: Ptr)
                [i >= 0][term >= i]
                -> Int
            {
                when i <= 0 { term 0; };
                let p: Ptr = Malloc#(32);
                Store#(p, i, 8);
                term carry(i - 1, p);
            };
        "#,
        );
        assert!(!plan.iteration_regions.contains("carry"), "{plan:?}");
    }

    #[test]
    fn a_self_tail_loop_returning_its_allocation_is_not_an_iteration_region() {
        // The base case's allocation flows out through the recursive calls;
        // freeing the iteration frame would dangle the returned pointer.
        let plan = derive(
            r#"
            defn alloc_at(i: Int) -> Ptr {
                when i <= 0 { term Malloc#(32); };
                term alloc_at(i - 1);
            };
        "#,
        );
        assert!(!plan.iteration_regions.contains("alloc_at"), "{plan:?}");
    }

    fn derive(source: &str) -> ReclamationPlan {
        let tokens = crate::lexer::tokenize(source).unwrap();
        let items = crate::parser::Parser::new(tokens, source)
            .parse_program()
            .unwrap();
        let live = items
            .iter()
            .filter_map(|item| match item {
                TopLevel::Definition(definition) => Some(definition.name.clone()),
                _ => None,
            })
            .collect();
        analyze(&items, &live, None)
    }

    #[test]
    fn typed_raw_pointer_borrowed_results_skip_synthetic_transfer() {
        let plan = derive(
            r#"
            defn borrowed(pointer: Ptr<Bit<8>>) -> Ptr<Bit<8>> {
                let shifted: Ptr<Bit<8>> = (pointer as Int + 8) as Ptr<Bit<8>>;
                term shifted;
            };
            defn use_borrowed(pointer: Ptr<Bit<8>>) -> Bool {
                let shifted: Ptr<Bit<8>> = borrowed(pointer);
                term (shifted as Int) == (pointer as Int);
            };
            defn allocate() -> Ptr<Bit<8>> {
                let pointer: Ptr<Bit<8>> = Malloc#(32) as Ptr<Bit<8>>;
                term pointer;
            };
            defn use_allocated() -> Bool {
                let pointer: Ptr<Bit<8>> = allocate();
                term (pointer as Int) == 0;
            };
        "#,
        );
        assert!(
            !plan.transfer_returns.contains("borrowed"),
            "borrowed address arithmetic must not transfer: {plan:?}"
        );
        assert!(
            !plan.regions.contains("use_borrowed"),
            "the borrowed caller must not need a region: {plan:?}"
        );
        assert!(
            plan.transfer_returns.contains("allocate"),
            "a real allocation must still transfer: {plan:?}"
        );
        assert!(
            plan.regions.contains("use_allocated"),
            "the allocating caller must still need a region: {plan:?}"
        );
    }

    #[test]
    fn tuple_types_preserve_closed_regions_and_returned_aliases() {
        let plan = derive(
            r#"
            defn pair(value: Int) -> (Int,Bool) { term (value,true); };
            defn inspect(value: Int) -> Bool {
                let (number,flag) = pair(value);
                let local = (number,flag);
                let nested = (local,false);
                let (inner,other) = nested;
                term inner.0 == value && inner.1 && !other;
            };
            defn escape() -> Ptr {
                let values = (Malloc#(32),true);
                let (pointer,flag) = values;
                term pointer;
            };
        "#,
        );
        assert!(plan.regions.contains("inspect"), "{plan:?}");
        // 2026-12-04 (#221): the tuple's Ptr payload reaches the `ptr` return,
        // so `escape` is a transfer region — it hands the payload to the caller
        // instead of being refused.
        assert!(
            plan.transfer_returns.contains("escape"),
            "the returned payload is transferred to the caller: {plan:?}"
        );
    }

    #[test]
    fn nested_field_store_prevents_a_region() {
        // 2026-11-07: a constructed object stored into a field reached through
        // more than one projection of a parameter escapes into that parameter's
        // storage. The callable must be a barrier (heap), never a reclaimable
        // region whose memory is freed on return. Before the fix the store was
        // attributed to a content-less intermediate field-load node, so the
        // allocation looked reclaimable and its handle dangled.
        let plan = derive(
            r#"
            obj Inner { fd: Int; };
            obj Mid { a: Int; inner: Inner; b: Int; };
            obj Wrap { marker: Int; mid: Mid; };
            defn assign(w: Wrap) -> Void {
                w.mid.inner = Inner { fd: 3 };
            };
        "#,
        );
        assert!(
            !plan.regions.contains("assign"),
            "a nested field store must keep the allocation alive: {plan:?}"
        );
        assert!(
            plan.barriers.contains("assign"),
            "an allocation surviving in incoming storage must suspend the caller region: {plan:?}"
        );
    }

    #[test]
    fn a_two_argument_alloc_source_does_not_unclassify_its_callers() {
        // 2026-12-04 (#221): the stdlib's `Alloc#(need, Malloc)` (the optional
        // source argument) was modelled as `Alloc#` with the wrong arity, so
        // the walk marked the *callable* unsupported. That propagates through
        // every caller's closure, which is why `coll_alloc` (the 2-arg form)
        // made `coll_resize`, `coll_arena_begin`, and the whole TUI render
        // path unclassifiable (and `tui_draw` never a region). The source word
        // is inert for reclamation: both arities allocate fresh storage.
        let plan = derive(
            r#"
            defn bump(n: Int) -> Int {
                let p: Int = Alloc#(n, Malloc) as Int;
                Store#(p,7,8);
                term Load#(p,8);
            };
            defn use() -> Int { term bump(32); };
        "#,
        );
        assert!(
            plan.regions.contains("bump"),
            "the 2-arg source must not unclassify the allocating callable: {plan:?}"
        );
        assert!(
            plan.regions.contains("use"),
            "the unclassifiability must not propagate to callers: {plan:?}"
        );
    }

    #[test]
    fn a_printed_allocation_is_a_reclaimable_region() {
        // 2026-12-04 (#218): Print# is a write-only sink — the print helper
        // copies the argument's bytes through write(2) and returns without
        // retaining the pointer. Escaping the argument's contents forced every
        // build-and-print callable to a barrier (untracked malloc, never
        // freed). The allocation is only read here, so the callable is a
        // region; an unclassified sink still captures and barriers.
        let plan = derive(
            r#"
            defn printed() -> Int {
                let inner: Ptr = Malloc#(8);
                let buffer: Ptr = Malloc#(32);
                Store#(buffer,inner,8);
                Print#(buffer);
                term Load#(inner,8);
            };
            defn retained() -> Int {
                let inner: Ptr = Malloc#(8);
                let buffer: Ptr = Malloc#(32);
                Store#(buffer,inner,8);
                term SysCall#(999999,buffer,32);
            };
        "#,
        );
        assert!(
            plan.regions.contains("printed"),
            "a value only read by Print# must be reclaimable: {plan:?}"
        );
        assert!(
            !plan.barriers.contains("printed"),
            "Print# must not escape the contents it reads: {plan:?}"
        );
        assert!(
            plan.barriers.contains("retained"),
            "an unknown sink must still capture its buffer: {plan:?}"
        );
    }

    #[test]
    fn escaping_allocation_is_a_barrier_not_inherit() {
        // A callable that stores a constructed object into a field of an
        // incoming parameter must lower as a BARRIER. Lowering it as INHERIT
        // (neither region nor barrier) keeps the caller's region active, so the
        // allocation is adopted by that region and freed when the caller
        // returns.
        let plan = derive(
            r#"
            obj Inner { fd: Int; };
            obj Mid { a: Int; inner: Inner; b: Int; };
            defn store(m: Mid) -> Void {
                m.inner = Inner { fd: 3 };
            };
        "#,
        );
        assert!(!plan.regions.contains("store"), "{plan:?}");
        assert!(plan.barriers.contains("store"), "{plan:?}");
    }

    #[test]
    fn publisher_with_local_receiver_is_reclaimed() {
        // 2026-11-09: when EVERY call site passes a non-escaping local of the
        // caller, the caller's region legitimately owns the published storage,
        // so the publisher need not suspend it. This is the leak fix.
        let plan = derive(
            r#"
            obj Holder { addr: Ptr; };
            defn make() -> Ptr { term Malloc#(16); };
            defn publish(h: Holder) -> Bool { h.addr = make(); term true; };
            defn exercise() -> Int {
                let h: Holder = Holder { addr: 0 as Ptr };
                let ok: Bool = publish(h);
                term Load#(h.addr,8);
            };
        "#,
        );
        assert!(
            !plan.barriers.contains("publish"),
            "a non-escaping local receiver must not barrier the publisher: {plan:?}"
        );
    }

    #[test]
    fn publisher_with_parameter_receiver_stays_a_barrier() {
        // The receiver is a parameter that can outlive the frame, so the barrier
        // (and its UAF protection) must remain.
        let plan = derive(
            r#"
            obj Holder { addr: Ptr; };
            defn make() -> Ptr { term Malloc#(16); };
            defn publish(h: Holder) -> Bool { h.addr = make(); term true; };
            defn caller(h: Holder) -> Int { let ok: Bool = publish(h); term Load#(h.addr,8); };
        "#,
        );
        assert!(
            plan.barriers.contains("publish"),
            "a parameter receiver must stay a barrier: {plan:?}"
        );
    }

    #[test]
    fn projection_argument_propagates_incoming_store_barrier() {
        // 2026-11-08: a callable that stores allocating storage into an incoming
        // parameter's field must be a barrier. When the caller forwards a
        // PROJECTION of its own parameter (`upgrade(w.t, …)`) the effect was not
        // propagated, so the caller was misclassified as a reclaimable region and
        // its teardown freed the WebSocket key the caller still read (Valgrind
        // UAF in ws_accept_key). The allocation-provenance and projection-argument
        // propagation must mark the whole chain as barriers.
        let plan = derive(
            r#"
            obj T { key: String; flag: Int; };
            obj W { t: T; n: Int; };
            defn enc(n: Int) -> String { term "a" + n as String; };
            defn begin(t: T, req: String) -> Int {
                t.key = "";
                t.flag = 1;
                term req::Length;
            };
            defn upgrade(t: T, port: Int) -> Int {
                let key: String = enc(port);
                let request: String = "GET " + key + " HTTP/1.1";
                let started: Int = begin(t, request);
                t.key = key;
                term started;
            };
            defn start_upgrade(w: W, port: Int) -> Void {
                let ignored: Int = upgrade(w.t, port);
            };
            defn poll(w: W, port: Int) -> Int {
                start_upgrade(w, port);
                term w.t.key::Length;
            };
        "#,
        );
        for name in ["upgrade", "start_upgrade", "poll"] {
            assert!(
                plan.barriers.contains(name),
                "{name} must be a barrier: {plan:?}"
            );
            assert!(
                !plan.regions.contains(name),
                "{name} must not be a region: {plan:?}"
            );
        }
    }

    #[test]
    fn all_local_aliases_fit_one_region() {
        let plan = derive(
            r#"
            defn inspect() -> Bool {
                let first: Ptr = Malloc#(32);
                let second: Ptr = first;
                Store#(second,42,8);
                term Load#(first,8) == 42;
            };
        "#,
        );
        assert!(plan.regions.contains("inspect"), "{plan:?}");
    }

    #[test]
    fn returned_storage_survives_until_its_consuming_caller_exits() {
        let plan = derive(
            r#"
            defn create() -> Ptr { term Malloc#(32); };
            defn inspect() -> Bool {
                let value: Ptr = create();
                let alias: Ptr = value;
                Store#(value,42,8);
                term Load#(alias,8) == 42;
            };
        "#,
        );
        assert!(
            plan.transfer_returns.contains("create"),
            "create hands its Malloc to the caller: {plan:?}"
        );
        assert!(plan.regions.contains("inspect"), "{plan:?}");
    }

    #[test]
    fn writing_fresh_storage_into_a_borrowed_destination_is_an_escape() {
        let plan = derive(
            r#"
            defn retain(destination: Ptr) -> Bool {
                let value: Ptr = Malloc#(32);
                Store#(destination,value,8);
                term true;
            };
        "#,
        );
        assert!(!plan.regions.contains("retain"));
        assert!(plan.reasons["retain"].contains("incoming storage"));
    }

    #[test]
    fn a_pointer_returned_through_an_integer_is_not_a_scalar_lifetime() {
        let plan = derive(
            r#"
            defn create() -> Int {
                let value: Ptr = Malloc#(32);
                term value as Int;
            };
        "#,
        );
        assert!(!plan.regions.contains("create"), "{plan:?}");
    }

    #[test]
    fn recursive_return_edges_reach_the_fixed_point() {
        let plan = derive(
            r#"
            defn create(depth: Int) -> Ptr {
                when depth == 0 { term Malloc#(32); };
                term create(depth-1);
            };
            defn inspect() -> Bool {
                let value: Ptr = create(3);
                Store#(value,42,8);
                term Load#(value,8) == 42;
            };
        "#,
        );
        assert!(!plan.regions.contains("create"));
        assert!(plan.regions.contains("inspect"), "{plan:?}");
    }

    #[test]
    fn incoming_and_new_instances_of_one_allocation_site_are_distinct() {
        let plan = derive(
            r#"
            defn create() -> Ptr { term Malloc#(32); };
            defn inspect(prior: Ptr) -> Bool {
                let current: Ptr = create();
                Store#(current,42,8);
                term Load#(prior,8) == Load#(current,8);
            };
            node main [true][true] {
                let prior: Ptr = create();
                Store#(prior,42,8);
                inspect(prior);
                endprogram;
            };
        "#,
        );
        assert!(plan.regions.contains("inspect"), "{plan:?}");
    }

    #[test]
    fn scalar_field_projection_does_not_retain_an_unrelated_owned_field() {
        let plan = derive(
            r#"
            let observed: Int = 0;
            obj Record { buffer: Ptr; count: Int; };
            defn inspect() -> Bool {
                let pointer: Ptr = Malloc#(32);
                let record: Record = Record { buffer: pointer, count: 7 };
                observed = record.count;
                Store#(record.buffer,42,8);
                term Load#(pointer,8) == 42;
            };
        "#,
        );
        assert!(plan.regions.contains("inspect"), "{plan:?}");
        assert!(!plan.barriers.contains("inspect"));
    }

    #[test]
    fn inactive_enum_payloads_do_not_escape_through_a_scalar_arm() {
        let plan = derive(
            r#"
            let observed: Int = 0;
            enum Tagged { Reference(Ptr), Count(Int) };
            defn scalar(value: Tagged) -> Int {
                term match value { Reference(_) => 0, Count(number) => number, };
            };
            defn inspect() -> Bool {
                let pointer: Ptr = Malloc#(32);
                let value: Tagged = Reference(pointer);
                observed = scalar(value);
                Store#(pointer,42,8);
                term Load#(pointer,8) == 42;
            };
        "#,
        );
        assert!(plan.regions.contains("inspect"), "{plan:?}");
        assert!(!plan.barriers.contains("inspect"));
    }

    /// 2026-12-05 (#220 R1): a barrier without a recorded reason is an
    /// unexplained suspend — the D31 reporting contract demands an entry in
    /// `reasons` for every barrier. The post-pass is the counter-check:
    /// it fails on a plan a future edit could produce.
    #[test]
    fn barrier_without_reason_is_a_soundness_failure() {
        let mut plan = ReclamationPlan::default();
        plan.barriers.insert("mystery".into());
        assert!(plan.reasons.is_empty());
        assert!(std::panic::catch_unwind(|| assert_plan_soundness(&plan)).is_err());
    }

    /// 2026-12-05 (#220 R1): seeded reasons pass soundness — the escape,
    /// unsupported, and publish seeds all carry a recorded reason, so the
    /// post-pass accepts them.
    #[test]
    fn seeded_reasons_pass_soundness() {
        let mut plan = ReclamationPlan::default();
        plan.barriers.insert("escaping".into());
        plan.reasons.insert(
            "escaping".into(),
            "region-owned allocation escapes the region".into(),
        );
        plan.barriers.insert("unmodelled".into());
        plan.reasons.insert(
            "unmodelled".into(),
            "intrinsic effects are not modelled".into(),
        );
        plan.barriers.insert("publisher".into());
        plan.reasons.insert(
            "publisher".into(),
            "publishes storage into a receiver parameter".into(),
        );
        assert_plan_soundness(&plan);
    }
}
