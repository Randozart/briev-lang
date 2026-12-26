//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//
//! Resource effects — what each callable does to state that outlives its call,
//! **transitively** (callees included).
//!
//! 2026-11-16 (per-worker arena plan, Part C): the concurrency and thread gates
//! decide "may these two nodes run at the same time?" from the read/write sets
//! of each node body. Those sets come from `collect_assigned_identifiers` /
//! `collect_read_identifiers`, which are **intraprocedural** — a call is not
//! expanded into its callee's effects. So two nodes that both print (both
//! mutating `stdout_fill` inside the stdlib print lane) look independent, and
//! any real concurrency would interleave their output.
//!
//! This pass closes that gap with a may-write / may-observe over-approximation
//! computed once in the frontend (the frontend-driven-dispatch pillar), in the
//! same shape as the existing `analysis::allocation::analyze_arena_need` +
//! `call_graph::propagate_arena_need` pair.
//!
//! Deliberate properties:
//!
//! - **Over-approximate, never under.** A refusal is the conservative
//!   direction: a false positive refuses a program the author can fix by
//!   serialising the pair; a false negative would ship a race.
//! - **Globals only.** `writes`/`reads` list top-level `let` names. Locals are
//!   per-call and cannot be shared between workers, so they are not effects. A
//!   local that shadows a global name is (conservatively) still counted.
//! - **One definition of "observable".** The purity probe already owns that
//!   notion (`analysis::purity::body_has_observable_effect`); this pass consumes
//!   it rather than growing a second, drift-prone definition.
//! - **`allocates` is taken, not recomputed.** It comes from
//!   `analyze_arena_need`, which already propagates through the call graph, so
//!   the two summaries cannot disagree.
//! - **Deterministic.** Every collection is ordered; no iteration feeds LLVM IR
//!   from a `HashMap`.

use crate::analysis::array_regions;
use crate::ast::{Expr, Statement, TopLevel, Type};
use crate::backend::{collect_assigned_identifiers, collect_read_identifiers};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// A proven set of state indices touched by one callable.
///
/// `Range` is a finite arithmetic progression over a named one-dimensional
/// state array: `base + stride * k` for `0 <= k < extent`. `Whole` is a scalar
/// or an element-independent access, and `Unknown` is a named state root whose
/// index could not be proven affine (the conservative overlap result).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum AccessRegion {
    Whole(String),
    Range {
        root: String,
        base: i64,
        stride: u64,
        extent: u64,
    },
    Unknown(String),
}

/// The exact intersection of two overlapping regions, when it can be stated
/// as a finite progression. `Whole` is the conservative fallback for an
/// unknown or whole-root overlap.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AccessOverlap {
    Whole,
    Range { base: i64, stride: u64, extent: u64 },
}

impl AccessRegion {
    pub fn root(&self) -> &str {
        match self {
            AccessRegion::Whole(root)
            | AccessRegion::Range { root, .. }
            | AccessRegion::Unknown(root) => root,
        }
    }

    pub fn is_range(&self) -> bool {
        matches!(self, AccessRegion::Range { .. })
    }

    /// The intersection of two access regions, or `None` when they are
    /// provably disjoint. Different roots never overlap.
    pub fn overlap(&self, other: &AccessRegion) -> Option<AccessOverlap> {
        if self.root() != other.root() {
            return None;
        }
        match (self, other) {
            (
                AccessRegion::Range {
                    base: a_base,
                    stride: a_stride,
                    extent: a_extent,
                    ..
                },
                AccessRegion::Range {
                    base: b_base,
                    stride: b_stride,
                    extent: b_extent,
                    ..
                },
            ) => range_overlap(
                RangeParts::new(*a_base, *a_stride, *a_extent),
                RangeParts::new(*b_base, *b_stride, *b_extent),
            ),
            _ => Some(AccessOverlap::Whole),
        }
    }

    /// Render the region for a diagnostic. Uses half-open notation for a
    /// contiguous progression and an explicit step for a strided one.
    pub fn describe(&self) -> String {
        match self {
            AccessRegion::Whole(root) => format!("'{root}' (whole state)"),
            AccessRegion::Unknown(root) => format!("'{root}' (unproven index range)"),
            AccessRegion::Range {
                root,
                base,
                stride,
                extent,
            } => format_range(root, *base, *stride, *extent),
        }
    }
}

impl AccessOverlap {
    pub fn describe(&self, root: &str) -> String {
        match self {
            AccessOverlap::Whole => format!("'{root}' (whole range)"),
            AccessOverlap::Range {
                base,
                stride,
                extent,
            } => format_range(root, *base, *stride, *extent),
        }
    }
}

fn format_range(root: &str, base: i64, stride: u64, extent: u64) -> String {
    if extent == 1 {
        return format!("'{root}[{base}]'");
    }
    let last = i128::from(stride.max(1))
        .checked_mul(i128::from(extent) - 1)
        .and_then(|span| i128::from(base).checked_add(span));
    if stride <= 1 {
        if let Some(end) = i128::from(base).checked_add(i128::from(extent))
            && let Ok(end) = i64::try_from(end)
        {
            return format!("'{root}[{base}..{end})'");
        }
        return match last {
            Some(last) => format!("'{root}[{base}..={last}]'"),
            None => format!("'{root}' (unrepresentable range)"),
        };
    }
    if let Some(end) = i128::from(stride)
        .checked_mul(i128::from(extent))
        .and_then(|span| i128::from(base).checked_add(span))
        && let Ok(end) = i64::try_from(end)
    {
        return format!("'{root}[{base}..{end} step {stride}]'");
    }
    match last {
        Some(last) => format!("'{root}[{base}..={last} step {stride}]'"),
        None => format!("'{root}' (unrepresentable range)"),
    }
}

#[derive(Clone, Copy)]
struct RangeParts {
    base: i64,
    stride: u64,
    extent: u64,
}

impl RangeParts {
    fn new(base: i64, stride: u64, extent: u64) -> Self {
        Self {
            base,
            stride: if stride == 0 { 1 } else { stride },
            extent: if stride == 0 { extent.min(1) } else { extent },
        }
    }
}

fn range_overlap(a: RangeParts, b: RangeParts) -> Option<AccessOverlap> {
    if a.extent == 0 || b.extent == 0 {
        return None;
    }
    let a_step = i128::from(a.stride.max(1));
    let b_step = i128::from(b.stride.max(1));
    let a_base = i128::from(a.base);
    let b_base = i128::from(b.base);
    let a_last = a_base.checked_add(a_step.checked_mul(i128::from(a.extent - 1))?)?;
    let b_last = b_base.checked_add(b_step.checked_mul(i128::from(b.extent - 1))?)?;
    let lo = a_base.max(b_base);
    let hi = a_last.min(b_last);
    if lo > hi {
        return None;
    }
    let g = overlap_gcd(a_step, b_step);
    let diff = b_base.checked_sub(a_base)?;
    if diff.rem_euclid(g) != 0 {
        return None;
    }
    let lcm = a_step.checked_div(g)?.checked_mul(b_step)?;
    let b_reduced = b_step.checked_div(g)?;
    let k0 = if b_reduced == 1 {
        0
    } else {
        let inverse = mod_inverse((a_step / g).rem_euclid(b_reduced), b_reduced)?;
        diff.checked_div(g)?
            .rem_euclid(b_reduced)
            .checked_mul(inverse)?
            .rem_euclid(b_reduced)
    };
    let x0 = a_base.checked_add(a_step.checked_mul(k0)?)?;
    let shift = ceil_div(lo.checked_sub(x0)?, lcm)?;
    let first = x0.checked_add(lcm.checked_mul(shift)?)?;
    if first > hi {
        return None;
    }
    let count = hi.checked_sub(first)?.checked_div(lcm)?.checked_add(1)?;
    let (Ok(base), Ok(stride), Ok(extent)) = (
        i64::try_from(first),
        u64::try_from(lcm),
        u64::try_from(count),
    ) else {
        return Some(AccessOverlap::Whole);
    };
    Some(AccessOverlap::Range {
        base,
        stride,
        extent,
    })
}

fn overlap_gcd(mut a: i128, mut b: i128) -> i128 {
    a = a.abs();
    b = b.abs();
    while b != 0 {
        let next = a % b;
        a = b;
        b = next;
    }
    a
}

fn ceil_div(value: i128, divisor: i128) -> Option<i128> {
    if divisor <= 0 {
        return None;
    }
    Some(value.checked_add(divisor - 1)?.div_euclid(divisor))
}

fn mod_inverse(value: i128, modulus: i128) -> Option<i128> {
    if modulus <= 0 {
        return None;
    }
    if modulus == 1 {
        return Some(0);
    }
    let (g, x, _) = extended_gcd(value.rem_euclid(modulus), modulus);
    (g == 1).then(|| x.rem_euclid(modulus))
}

fn extended_gcd(a: i128, b: i128) -> (i128, i128, i128) {
    if b == 0 {
        return (a, 1, 0);
    }
    let (g, x, y) = extended_gcd(b, a.rem_euclid(b));
    (g, y, x - (a / b) * y)
}

/// What one callable may do to shared state, transitively.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ResourceEffects {
    /// Top-level `let`s this callable (or a callee) may write.
    pub writes: BTreeSet<String>,
    /// Top-level `let`s this callable (or a callee) may read.
    pub reads: BTreeSet<String>,
    /// Performs an **externally** observable effect: an intrinsic or foreign
    /// call (printing, a syscall, MMIO via `vol`/`Store#`), asm, or program
    /// termination — directly or through a callee.
    ///
    /// This is deliberately narrower than `analysis::purity`'s "has any
    /// effect", which also counts plain local assigns (it answers "is this
    /// callable doing anything at all?"). A write to a *disjoint* state field
    /// is not an ordering hazard between workers; reaching the outside world
    /// is. Two different questions, so two predicates.
    pub observable: bool,
    /// Needs the bump arena (transitive; mirrors `analyze_arena_need`).
    pub allocates: bool,
    /// Parameter indices whose pointee this callable may write through
    /// (`p[i] = v`, `*p = v`, or a transitive callee doing the same). The
    /// caller maps these back to its arguments so the thread gate sees the
    /// underlying state root instead of an opaque address.
    pub param_writes: BTreeSet<usize>,
    /// Parameter indices whose pointee this callable may read.
    pub param_reads: BTreeSet<usize>,
    /// A pointer write whose underlying root is not statically known. The
    /// thread gate refuses to call such a node race-free.
    pub opaque_pointer_writes: bool,
    /// Whole-root or proven affine regions this callable writes. Meaningful
    /// only when `regions_complete` is true.
    pub write_regions: BTreeSet<AccessRegion>,
    /// Whole-root or proven affine regions this callable reads.
    pub read_regions: BTreeSet<AccessRegion>,
    /// True when the region pass accounted for every global access in this
    /// callable. When false, gates fall back to the conservative name sets.
    pub regions_complete: bool,
}

impl ResourceEffects {
    /// Do these two summaries touch the same global in a way that makes
    /// concurrent execution racy? Write/write and write/read both qualify;
    /// read/read does not.
    pub fn races_with(&self, other: &ResourceEffects) -> Option<SharedAccess> {
        if self.regions_complete && other.regions_complete {
            return self.regions_race_with(other);
        }
        self.names_race_with(other)
    }

    fn names_race_with(&self, other: &ResourceEffects) -> Option<SharedAccess> {
        if let Some(name) = self.writes.intersection(&other.writes).next() {
            return Some(SharedAccess::BothWrite(name.clone()));
        }
        if let Some(name) = self.writes.intersection(&other.reads).next() {
            return Some(SharedAccess::WriteReads(name.clone()));
        }
        if let Some(name) = other.writes.intersection(&self.reads).next() {
            return Some(SharedAccess::WriteReads(name.clone()));
        }
        None
    }

    fn regions_race_with(&self, other: &ResourceEffects) -> Option<SharedAccess> {
        let roots: BTreeSet<&str> = self
            .write_regions
            .iter()
            .chain(self.read_regions.iter())
            .chain(other.write_regions.iter())
            .chain(other.read_regions.iter())
            .map(AccessRegion::root)
            .collect();
        for root in roots {
            let self_writes = regions_for(&self.write_regions, root);
            let self_reads = regions_for(&self.read_regions, root);
            let other_writes = regions_for(&other.write_regions, root);
            let other_reads = regions_for(&other.read_regions, root);
            if let Some((left, right, overlap)) = first_overlap(&self_writes, &other_writes) {
                return Some(region_shared_access(
                    root,
                    left,
                    right,
                    overlap,
                    RegionDirection::BothWrite,
                ));
            }
            if let Some((writer, reader, overlap)) = first_overlap(&self_writes, &other_reads) {
                return Some(region_shared_access(
                    root,
                    writer,
                    reader,
                    overlap,
                    RegionDirection::SelfWrites,
                ));
            }
            if let Some((writer, reader, overlap)) = first_overlap(&other_writes, &self_reads) {
                return Some(region_shared_access(
                    root,
                    writer,
                    reader,
                    overlap,
                    RegionDirection::OtherWrites,
                ));
            }
        }
        None
    }

    /// Do **both** sides perform an observable sink? One side observing is
    /// fine — only one worker then produces output, so the order is still
    /// deterministic. Two workers observing concurrently cannot be ordered (a
    /// `sync<group>` barrier joins, it does not sequence), so the interleaving
    /// would be observable nondeterminism.
    pub fn both_observe(&self, other: &ResourceEffects) -> bool {
        self.observable && other.observable
    }
}

/// How two summaries collide on one global.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SharedAccess {
    /// Both callables write the same global (name-granular fallback or a
    /// whole-root/unknown region).
    BothWrite(String),
    /// One writes what the other reads (name-granular fallback or a
    /// whole-root/unknown region).
    WriteReads(String),
    /// Two proven ranges of the same array overlap on a write/write pair.
    BothWriteRegion {
        root: String,
        left: AccessRegion,
        right: AccessRegion,
        overlap: AccessOverlap,
    },
    /// A proven write range overlaps another callable's proven read range.
    WriteReadsRegion {
        root: String,
        writer_is_self: bool,
        writer: AccessRegion,
        reader: AccessRegion,
        overlap: AccessOverlap,
    },
}

impl SharedAccess {
    /// The global involved.
    pub fn name(&self) -> &str {
        match self {
            SharedAccess::BothWrite(name)
            | SharedAccess::WriteReads(name)
            | SharedAccess::BothWriteRegion { root: name, .. }
            | SharedAccess::WriteReadsRegion { root: name, .. } => name,
        }
    }

    /// The collision in words, for a diagnostic.
    pub fn describe(&self) -> &'static str {
        match self {
            SharedAccess::BothWrite(_) => "both write it",
            SharedAccess::WriteReads(_) => "one writes what the other reads",
            SharedAccess::BothWriteRegion { .. } => "both write overlapping ranges",
            SharedAccess::WriteReadsRegion { .. } => "one writes a range the other reads",
        }
    }
}

#[derive(Clone, Copy)]
enum RegionDirection {
    BothWrite,
    SelfWrites,
    OtherWrites,
}

fn regions_for<'a>(regions: &'a BTreeSet<AccessRegion>, root: &str) -> Vec<&'a AccessRegion> {
    regions
        .iter()
        .filter(|region| region.root() == root)
        .collect()
}

fn first_overlap<'a>(
    left: &[&'a AccessRegion],
    right: &[&'a AccessRegion],
) -> Option<(&'a AccessRegion, &'a AccessRegion, AccessOverlap)> {
    for left in left {
        for right in right {
            if let Some(overlap) = (*left).overlap(*right) {
                return Some((*left, *right, overlap));
            }
        }
    }
    None
}

fn region_shared_access(
    root: &str,
    left: &AccessRegion,
    right: &AccessRegion,
    overlap: AccessOverlap,
    direction: RegionDirection,
) -> SharedAccess {
    let precise = left.is_range() && right.is_range();
    match direction {
        RegionDirection::BothWrite if precise => SharedAccess::BothWriteRegion {
            root: root.to_string(),
            left: left.clone(),
            right: right.clone(),
            overlap,
        },
        RegionDirection::SelfWrites if precise => SharedAccess::WriteReadsRegion {
            root: root.to_string(),
            writer_is_self: true,
            writer: left.clone(),
            reader: right.clone(),
            overlap,
        },
        RegionDirection::OtherWrites if precise => SharedAccess::WriteReadsRegion {
            root: root.to_string(),
            writer_is_self: false,
            writer: left.clone(),
            reader: right.clone(),
            overlap,
        },
        RegionDirection::BothWrite => SharedAccess::BothWrite(root.to_string()),
        RegionDirection::SelfWrites | RegionDirection::OtherWrites => {
            SharedAccess::WriteReads(root.to_string())
        }
    }
}

/// Every callable's summary, keyed by name, in name order.
#[derive(Debug, Clone, Default)]
pub struct ResourceMap {
    effects: BTreeMap<String, ResourceEffects>,
    fixed_arrays: BTreeSet<String>,
    constants: BTreeMap<String, i64>,
    global_types: BTreeMap<String, Option<Type>>,
}

impl ResourceMap {
    pub fn is_fixed_array(&self, name: &str) -> bool {
        self.fixed_arrays.contains(name)
    }

    /// Read regions of a guard/contract expression. `None` means the
    /// expression is outside the admitted affine fragment and the caller must
    /// retain its name-granular check.
    pub fn guard_read_regions(&self, expr: &Expr) -> Option<Vec<AccessRegion>> {
        array_regions::read_regions_of_expr(expr, &self.constants, &self.global_types)
    }

    /// Parameter indices whose pointee the callable may write through.
    pub fn param_writes(&self, name: &str) -> BTreeSet<usize> {
        self.effects
            .get(name)
            .map(|effects| effects.param_writes.clone())
            .unwrap_or_default()
    }

    /// The summary for a callable; empty when the callable is unknown (an
    /// intrinsic, an import, or a name outside this compilation unit).
    pub fn of(&self, name: &str) -> ResourceEffects {
        self.effects.get(name).cloned().unwrap_or_default()
    }

    /// Number of summarised callables (diagnostics and tests).
    pub fn len(&self) -> usize {
        self.effects.len()
    }

    /// Whether the map summarises nothing.
    pub fn is_empty(&self) -> bool {
        self.effects.is_empty()
    }
}

/// Compute the resource-effect summary for every callable.
///
/// `needs_arena` is `analyze_arena_need`'s result — already propagated through
/// the call graph — so `allocates` is taken rather than recomputed.
pub fn analyze_resource_effects(items: &[TopLevel], needs_arena: &HashSet<String>) -> ResourceMap {
    let mut resources = analyze_base_resource_effects(items, needs_arena);
    attach_regions(items, &mut resources);
    resources
}

/// Effects needed by pointer safety and parallel-loop purity. These checks
/// use parameter writes, name-level access and observability.
pub(crate) fn analyze_base_resource_effects(
    items: &[TopLevel],
    needs_arena: &HashSet<String>,
) -> ResourceMap {
    let globals = global_bindings(items);
    let global_names: HashSet<String> = globals.iter().map(|(n, _)| (*n).to_owned()).collect();
    let global_types: HashMap<String, Option<Type>> = globals
        .iter()
        .map(|(n, t)| ((*n).to_owned(), t.cloned()))
        .collect();
    let callables = callable_bodies(items);
    let user_names: HashSet<String> = callables.iter().map(|c| c.name.clone()).collect();
    let mut direct: BTreeMap<String, ResourceEffects> = BTreeMap::new();
    let mut roots_by_callable: BTreeMap<String, HashMap<String, PointerInfo>> = BTreeMap::new();
    let mut body_by_callable: BTreeMap<String, &[Statement]> = BTreeMap::new();
    let pointer_scope = PointerScope {
        globals: &global_names,
        global_types: &global_types,
    };
    for callable in &callables {
        let mut effects = direct_effects(callable.body, &global_names, &user_names);
        let roots = collect_pointer_roots(
            callable.body,
            &callable.params,
            &global_names,
            &global_types,
        );
        apply_direct_pointer_effects(&mut effects, callable.body, &roots, &pointer_scope);
        effects.allocates = needs_arena.contains(&callable.name);
        direct.insert(callable.name.clone(), effects);
        roots_by_callable.insert(callable.name.clone(), roots);
        body_by_callable.insert(callable.name.clone(), callable.body);
    }
    let graph = build_call_graph(&callables);
    let effects = propagate(
        direct,
        &graph,
        &body_by_callable,
        &roots_by_callable,
        &pointer_scope,
    );
    ResourceMap {
        effects,
        fixed_arrays: globals
            .into_iter()
            .filter(|(_, ty)| matches!(ty, Some(Type::Vector(_, _))))
            .map(|(name, _)| name.to_owned())
            .collect(),
        ..ResourceMap::default()
    }
}

fn attach_regions(items: &[TopLevel], resources: &mut ResourceMap) {
    let region_analysis = array_regions::analyze(items);
    for (name, effect) in &mut resources.effects {
        let Some(regions) = region_analysis.by_callable.get(name) else {
            effect.regions_complete = false;
            continue;
        };
        effect.write_regions = regions.writes.clone();
        effect.read_regions = regions.reads.clone();
        effect.regions_complete = regions.complete;
        // A write that the region pass missed is never silently declared
        // disjoint: fall back to the conservative name set for this callable.
        if effect.regions_complete {
            let roots: BTreeSet<&str> = effect
                .write_regions
                .iter()
                .map(AccessRegion::root)
                .collect();
            if effect
                .writes
                .iter()
                .any(|name| !roots.contains(name.as_str()))
            {
                effect.regions_complete = false;
            }
        }
    }
    resources.constants = region_analysis.constants;
    resources.global_types = region_analysis.global_types;
}

/// Every user-defined callable in the program. A call to a name outside this
/// set is an intrinsic or an import, which reaches the outside world.
fn user_callable_names(items: &[TopLevel]) -> HashSet<String> {
    callable_bodies(items).into_iter().map(|c| c.name).collect()
}

/// Top-level `let` names — the only names that can be shared across workers.
pub(crate) fn global_bindings(items: &[TopLevel]) -> Vec<(&str, Option<&Type>)> {
    items
        .iter()
        .filter_map(|item| match item {
            TopLevel::Statement(stmt) => match stmt.as_ref() {
                Statement::Let { name, ty, .. } => Some((name.as_str(), ty.as_ref())),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

/// One callable's name, declared parameter list, and body. Parameters are
/// needed to map a pointer write inside the body back to the caller's
/// argument root.
pub(crate) struct CallableInfo<'a> {
    pub(crate) name: String,
    pub(crate) params: Vec<(String, Type)>,
    pub(crate) body: &'a [crate::ast::Statement],
}

/// Every callable in program order, including cell and sync-wrapped members.
pub(crate) fn callable_bodies(items: &[TopLevel]) -> Vec<CallableInfo<'_>> {
    let mut out = Vec::new();
    for item in items {
        match item {
            TopLevel::Transaction(t) => out.push(CallableInfo {
                name: t.name.clone(),
                params: t.parameters.clone(),
                body: t.body.as_slice(),
            }),
            TopLevel::Definition(d) => out.push(CallableInfo {
                name: d.name.clone(),
                params: d.parameters.clone(),
                body: d.body.as_slice(),
            }),
            TopLevel::Cell(cell) => out.extend(cell_bodies(cell)),
            TopLevel::SyncGroup { item, .. } => {
                out.extend(callable_bodies(std::slice::from_ref(item.as_ref())));
            }
            _ => {}
        }
    }
    out
}

/// A cell owns its own transactions and definitions; index both so a call into
/// a cell member is summarised like any other callable.
fn cell_bodies(cell: &crate::ast::CellDef) -> Vec<CallableInfo<'_>> {
    cell.transactions
        .iter()
        .map(|t| CallableInfo {
            name: t.name.clone(),
            params: t.parameters.clone(),
            body: t.body.as_slice(),
        })
        .chain(cell.definitions.iter().map(|d| CallableInfo {
            name: d.name.clone(),
            params: d.parameters.clone(),
            body: d.body.as_slice(),
        }))
        .collect()
}

/// The direct (non-transitive) part of one body's summary.
fn direct_effects(
    body: &[crate::ast::Statement],
    globals: &HashSet<String>,
    user_names: &HashSet<String>,
) -> ResourceEffects {
    let writes: BTreeSet<String> = collect_assigned_identifiers(body)
        .into_iter()
        .filter(|name| globals.contains(name))
        .collect();
    let reads: BTreeSet<String> = collect_read_identifiers(body)
        .into_iter()
        .filter(|name| globals.contains(name))
        .collect();
    ResourceEffects {
        writes,
        reads,
        observable: externally_observable(body, user_names),
        allocates: false,
        ..ResourceEffects::default()
    }
}

/// Where a pointer/slice expression ultimately points. The distinction is
/// what lets the thread gate turn a callee's `p[i] = v` into a write of the
/// caller's named state array while refusing an unrooted address.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum PointerRoot {
    Global(String),
    Param(usize),
    Local,
    Heap,
    Opaque,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct PointerInfo {
    root: PointerRoot,
    slice: bool,
}

pub(crate) fn pointer_like_type(ty: &Type) -> bool {
    matches!(ty, Type::Ptr(_) | Type::PtrConst(_) | Type::Slice { .. })
}

fn heap_allocation_call(name: &str) -> bool {
    matches!(name, "Malloc#" | "Alloc#" | "Calloc#" | "Realloc#" | "New#")
}

fn is_heap_allocation_expr(expr: &Expr) -> bool {
    match expr {
        Expr::Call(name, _, _) => heap_allocation_call(name),
        Expr::Cast(inner, _) => is_heap_allocation_expr(inner),
        _ => false,
    }
}

/// A value is pointer-like when it is an address expression, a known pointer
/// local, a heap allocation, or an unannotated call whose result is later
/// coerced to Ptr/Slice (the annotation path handles the typed case).
fn expr_is_pointer_like(
    expr: &Expr,
    roots: &HashMap<String, PointerInfo>,
    global_types: &HashMap<String, Option<Type>>,
) -> bool {
    match expr {
        Expr::AddrOf(_) => true,
        Expr::Cast(inner, ty) => {
            pointer_like_type(ty) || expr_is_pointer_like(inner, roots, global_types)
        }
        Expr::Identifier(name) => {
            roots.contains_key(name)
                || global_types
                    .get(name)
                    .and_then(|ty| ty.as_ref())
                    .is_some_and(pointer_like_type)
        }
        // An unannotated binding whose initializer is a call, field, index,
        // or dereference may later be used as a pointer (the typechecker
        // decides that). Treat it as pointer-shaped here; if it never reaches
        // a pointer access, the extra root has no effect.
        Expr::Call(_, _, _) | Expr::Field(_, _) | Expr::Index(_, _) | Expr::Deref(_) => true,
        _ => false,
    }
}

fn is_slice_type(ty: &Type) -> bool {
    matches!(ty, Type::Slice { .. })
}

/// Is `expr` a value whose static type is a Slice? Only Slice exposes the
/// compiler-owned `.data` projection that keeps the same storage root.
fn expr_is_slice(
    expr: &Expr,
    roots: &HashMap<String, PointerInfo>,
    global_types: &HashMap<String, Option<Type>>,
) -> bool {
    match expr {
        Expr::Identifier(name) => {
            roots.get(name).is_some_and(|info| info.slice)
                || global_types
                    .get(name)
                    .and_then(|ty| ty.as_ref())
                    .is_some_and(is_slice_type)
        }
        Expr::Cast(inner, ty) => is_slice_type(ty) || expr_is_slice(inner, roots, global_types),
        _ => false,
    }
}

fn root_of_place(
    expr: &Expr,
    roots: &HashMap<String, PointerInfo>,
    globals: &HashSet<String>,
    global_types: &HashMap<String, Option<Type>>,
) -> PointerRoot {
    match expr {
        Expr::Identifier(name) if globals.contains(name) => PointerRoot::Global(name.clone()),
        Expr::Identifier(_) => PointerRoot::Local,
        Expr::Index(base, _) | Expr::Field(base, _) => {
            if let Expr::Identifier(name) = base.as_ref() {
                if let Some(info) = roots.get(name) {
                    return info.root.clone();
                }
            }
            root_of_place(base, roots, globals, global_types)
        }
        Expr::Deref(inner) => root_of_expr(inner, roots, globals, global_types),
        _ => PointerRoot::Opaque,
    }
}

fn root_of_expr(
    expr: &Expr,
    roots: &HashMap<String, PointerInfo>,
    globals: &HashSet<String>,
    global_types: &HashMap<String, Option<Type>>,
) -> PointerRoot {
    match expr {
        Expr::AddrOf(inner) => root_of_place(inner, roots, globals, global_types),
        Expr::Cast(inner, _) => {
            if is_heap_allocation_expr(inner) {
                PointerRoot::Heap
            } else if matches!(inner.as_ref(), Expr::Decimal(_) | Expr::TaggedLiteral(_, _)) {
                PointerRoot::Opaque
            } else {
                root_of_expr(inner, roots, globals, global_types)
            }
        }
        Expr::Call(name, _, _) if heap_allocation_call(name) => PointerRoot::Heap,
        Expr::Identifier(name) => roots
            .get(name)
            .map(|info| info.root.clone())
            .unwrap_or(PointerRoot::Opaque),
        Expr::Deref(inner) => root_of_expr(inner, roots, globals, global_types),
        Expr::Field(base, field) if field == "data" => {
            let base_root = root_of_expr(base, roots, globals, global_types);
            if expr_is_slice(base, roots, global_types)
                || matches!(base_root, PointerRoot::Local | PointerRoot::Heap)
            {
                base_root
            } else {
                PointerRoot::Opaque
            }
        }
        _ => PointerRoot::Opaque,
    }
}

fn add_pointer_access(root: PointerRoot, effects: &mut ResourceEffects, write: bool) {
    match root {
        PointerRoot::Global(name) => {
            if write {
                effects.writes.insert(name);
            } else {
                effects.reads.insert(name);
            }
        }
        PointerRoot::Param(index) => {
            if write {
                effects.param_writes.insert(index);
            } else {
                effects.param_reads.insert(index);
            }
        }
        PointerRoot::Opaque if write => effects.opaque_pointer_writes = true,
        PointerRoot::Local | PointerRoot::Heap | PointerRoot::Opaque => {}
    }
}

/// Merge two flow-insensitive pointer roots for a variable that may be
/// reassigned. Different possible targets cannot be represented by one root,
/// so they collapse to Opaque (the conservative "cannot prove disjoint" case).
fn merge_pointer_root(old: PointerRoot, new: PointerRoot) -> PointerRoot {
    if old == new { old } else { PointerRoot::Opaque }
}

/// The global bindings shared by pointer-root collection and propagation.
#[derive(Clone, Copy)]
struct PointerScope<'a> {
    globals: &'a HashSet<String>,
    global_types: &'a HashMap<String, Option<Type>>,
}

/// Collect pointer-local roots for one body. Parameters start at `Param(i)`;
/// `let p = &g_arr` and `let q = p` then carry `Global("g_arr")` through every
/// alias, which is exactly the root+offset fact call-site propagation needs.
fn collect_pointer_roots(
    body: &[Statement],
    params: &[(String, Type)],
    globals: &HashSet<String>,
    global_types: &HashMap<String, Option<Type>>,
) -> HashMap<String, PointerInfo> {
    let mut roots: HashMap<String, PointerInfo> = params
        .iter()
        .enumerate()
        .filter(|(_, (_, ty))| pointer_like_type(ty))
        .map(|(i, (name, ty))| {
            (
                name.clone(),
                PointerInfo {
                    root: PointerRoot::Param(i),
                    slice: is_slice_type(ty),
                },
            )
        })
        .collect();
    // Aliases can forward (`let a = p; let b = a;`); a tiny fixpoint reaches
    // every chain without depending on source order inside nested blocks.
    loop {
        let before = roots.clone();
        collect_roots_in_stmts(body, &mut roots, globals, global_types);
        if roots == before {
            break;
        }
    }
    roots
}

fn collect_roots_in_stmts(
    stmts: &[Statement],
    roots: &mut HashMap<String, PointerInfo>,
    globals: &HashSet<String>,
    global_types: &HashMap<String, Option<Type>>,
) {
    for stmt in stmts {
        match stmt {
            Statement::Let {
                name,
                ty,
                expr: Some(expr),
                ..
            } => {
                let declared_pointer = ty.as_ref().is_some_and(pointer_like_type);
                if declared_pointer || expr_is_pointer_like(expr, roots, global_types) {
                    let root = root_of_expr(expr, roots, globals, global_types);
                    let slice = ty.as_ref().is_some_and(is_slice_type)
                        || expr_is_slice(expr, roots, global_types);
                    roots.insert(name.clone(), PointerInfo { root, slice });
                }
            }
            Statement::Assign(Expr::Identifier(name), rhs) if roots.contains_key(name) => {
                let old = roots[name].clone();
                let root = root_of_expr(rhs, roots, globals, global_types);
                let slice = old.slice || expr_is_slice(rhs, roots, global_types);
                roots.insert(
                    name.clone(),
                    PointerInfo {
                        root: merge_pointer_root(old.root, root),
                        slice,
                    },
                );
            }
            Statement::Guarded(_, body)
            | Statement::Block(body)
            | Statement::SyncBlock(body)
            | Statement::Defer(body)
            | Statement::Mutex(body) => {
                collect_roots_in_stmts(body, roots, globals, global_types);
            }
            Statement::Foreach { body, .. } => {
                collect_roots_in_stmts(body, roots, globals, global_types);
            }
            _ => {}
        }
    }
}

fn add_base_pointer_access(
    base: &Expr,
    roots: &HashMap<String, PointerInfo>,
    scope: &PointerScope<'_>,
    effects: &mut ResourceEffects,
    write: bool,
) {
    if let Expr::Identifier(name) = base {
        if let Some(info) = roots.get(name) {
            add_pointer_access(info.root.clone(), effects, write);
        } else if scope
            .global_types
            .get(name)
            .and_then(|ty| ty.as_ref())
            .is_some_and(pointer_like_type)
        {
            // A state pointer field has no statically known pointee root.
            add_pointer_access(PointerRoot::Opaque, effects, write);
        }
        // A direct global array store (`arr[i] =`) is already in `writes`;
        // local/parameter arrays are private to this frame.
        return;
    }
    // Any non-identifier receiver being indexed is an address expression,
    // even when its root cannot be named (for example `obj.ptr[i]` or
    // `make_ptr()[i]`). Record the known root or mark the write opaque; never
    // drop it from the thread-gate inputs.
    let root = root_of_expr(base, roots, scope.globals, scope.global_types);
    add_pointer_access(root, effects, write);
}

fn apply_direct_pointer_effects(
    effects: &mut ResourceEffects,
    body: &[Statement],
    roots: &HashMap<String, PointerInfo>,
    scope: &PointerScope<'_>,
) {
    crate::ast::visit::walk_assign_pairs(body, &mut |lhs, _| match lhs {
        Expr::Index(base, _) => {
            add_base_pointer_access(base, roots, scope, effects, true);
        }
        Expr::Deref(ptr) => {
            let root = root_of_expr(ptr, roots, scope.globals, scope.global_types);
            add_pointer_access(root, effects, true);
        }
        _ => {}
    });
    // Pointer/slice reads feed the read side of the thread gate. Direct
    // array indexing is already captured by collect_read_identifiers; only
    // roots reachable through a pointer alias need adding here.
    crate::ast::visit::walk_stmts(body, &mut |expr| match expr {
        Expr::Index(base, _) => {
            add_base_pointer_access(base, roots, scope, effects, false);
        }
        Expr::Deref(ptr) => {
            let root = root_of_expr(ptr, roots, scope.globals, scope.global_types);
            add_pointer_access(root, effects, false);
        }
        _ => {}
    });
}

/// Calls through pointer parameters: map the callee's `param_writes` and
/// `param_reads` to the caller's argument roots. This is the interprocedural
/// step that turns `decode(&scratch)` into a write of `scratch`.
fn pointer_call_effects(
    body: &[Statement],
    effects: &BTreeMap<String, ResourceEffects>,
    roots: &HashMap<String, PointerInfo>,
    scope: &PointerScope<'_>,
) -> ResourceEffects {
    let mut out = ResourceEffects::default();
    crate::ast::visit::walk_stmts(body, &mut |expr| {
        let Expr::Call(callee, args, _) = expr else {
            return;
        };
        let Some(callee_effects) = effects.get(callee) else {
            return;
        };
        for &index in &callee_effects.param_writes {
            if let Some(arg) = args.get(index) {
                let root = root_of_expr(arg, roots, scope.globals, scope.global_types);
                add_pointer_access(root, &mut out, true);
            }
        }
        for &index in &callee_effects.param_reads {
            if let Some(arg) = args.get(index) {
                let root = root_of_expr(arg, roots, scope.globals, scope.global_types);
                add_pointer_access(root, &mut out, false);
            }
        }
    });
    out
}

/// Does this body reach the outside world directly?
///
/// Ordering-relevant effects only. A plain assignment to a global is *not* one:
/// two workers each bumping their own counter are deterministic. Nor is an
/// intrinsic that only touches program memory (`Alloc#`, `Sqrt#`, `Copy#`,
/// `AtomicAdd#`): those either have their own row (the arena) or are exactly
/// what makes sharing safe. What cannot be ordered is writing to something
/// outside the process — output, a syscall, MMIO, arbitrary asm, termination —
/// or handing control to host code through an import.
fn externally_observable(body: &[crate::ast::Statement], user_names: &HashSet<String>) -> bool {
    let mut observable = body.iter().any(terminating_statement);
    crate::ast::visit::walk_stmts(body, &mut |expr| {
        if let crate::ast::Expr::Call(name, _, _) = expr {
            if leaves_the_process(name, user_names.contains(name)) {
                observable = true;
            }
        }
    });
    observable
}

/// Does calling `name` write to something the process does not own?
///
/// A call to a name outside `user_names` is an import (`frgn`/stdlib) — host or
/// library code, so treat it as reaching outside. For compiler-known
/// intrinsics, only the ones that cross the process boundary qualify; the rest
/// (`Alloc#`, arithmetic, casts, atomics, `Load#`/`Store#` on program memory,
/// and read-only host inputs) stay inside the program's own state and are not
/// ordering hazards.
///
/// 2026-12-20 (#326): consult the intrinsic signature before the external-sink
/// list. Read-only inputs (`Environ#`, `Argc#`, `Args#`, `EnvGet#`,
/// `SysQuery#`, `DlSym#`) are marked `observable: false` in the registry
/// because two workers may read them concurrently. Classifying them as
/// observable sinks made every worker that called `get_env_int` look like an
/// unordered output producer, so disjoint per-worker globals were refused.
/// The signature is the source of truth; the match list stays the narrower
/// "crosses the process" subset (a memory intrinsic such as `Load#` is
/// `observable: true` for DCE but is not an ordering sink).
fn leaves_the_process(name: &str, user_defined: bool) -> bool {
    // Compiler-generated casting lanes (`Cast.Int`, `Cast.Ptr`, the protocol
    // `CastFrom`/`CastTo` helpers) are pure representation changes — they
    // allocate nothing and touch nothing outside the value being converted.
    // They are not user callables, so without this they would read as imports.
    if name.starts_with("Cast.") || name.starts_with("CastFrom.") || name.starts_with("CastTo.") {
        return false;
    }
    if !name.ends_with('#') {
        return !user_defined;
    }
    if crate::intrinsic_signatures::get_intrinsic_signature(name)
        .is_some_and(|signature| !signature.observable)
    {
        return false;
    }
    matches!(
        name,
        "Print#"
            | "Asm#"
            | "VolatileLoad#"
            | "VolatileStore#"
            | "SysCall#"
            | "SysConf#"
            | "SetEnv#"
            | "GetCwd#"
            | "ChDir#"
            | "DlOpen#"
            | "DlClose#"
            | "HttpFetch#"
            | "ShellCmd#"
            | "Backtrace#"
    )
}

/// Statements that end or escape the program's normal data flow.
fn terminating_statement(stmt: &crate::ast::Statement) -> bool {
    matches!(
        stmt,
        crate::ast::Statement::EndProgram(_)
            | crate::ast::Statement::Trap
            | crate::ast::Statement::Halt
            | crate::ast::Statement::InlineAsm { .. }
            | crate::ast::Statement::Rollback(_)
    )
}

/// Callee edges per callable (transactions and definitions alike).
fn build_call_graph(callables: &[CallableInfo<'_>]) -> BTreeMap<String, Vec<String>> {
    callables
        .iter()
        .map(|callable| {
            // 2026-12-16 (#273): walk the same bodies as the direct summary.
            // A separate top-level scan lost call edges under sync wrappers.
            let mut callees = Vec::new();
            crate::ast::visit::walk_stmts(callable.body, &mut |expr| {
                if let crate::ast::Expr::Call(callee, _, _) = expr {
                    callees.push(callee.clone());
                }
            });
            callees.sort();
            callees.dedup();
            (callable.name.clone(), callees)
        })
        .collect()
}

/// Push each callee's effects into its callers until nothing changes — the
/// same fixpoint shape as `call_graph::propagate_arena_need`, extended to the
/// full effect set.
fn propagate(
    mut effects: BTreeMap<String, ResourceEffects>,
    graph: &BTreeMap<String, Vec<String>>,
    bodies: &BTreeMap<String, &[Statement]>,
    roots: &BTreeMap<String, HashMap<String, PointerInfo>>,
    scope: &PointerScope<'_>,
) -> BTreeMap<String, ResourceEffects> {
    loop {
        if !propagate_once(&mut effects, graph, bodies, roots, scope) {
            break;
        }
    }
    effects
}

fn propagate_once(
    effects: &mut BTreeMap<String, ResourceEffects>,
    graph: &BTreeMap<String, Vec<String>>,
    bodies: &BTreeMap<String, &[Statement]>,
    roots: &BTreeMap<String, HashMap<String, PointerInfo>>,
    scope: &PointerScope<'_>,
) -> bool {
    let names: Vec<String> = effects.keys().cloned().collect();
    let mut changed = false;
    for name in &names {
        let before = effects.get(name).cloned().unwrap_or_default();
        let _ = merge_callees(name, graph, effects);
        if let (Some(body), Some(caller_roots)) = (bodies.get(name), roots.get(name)) {
            let call_effects = pointer_call_effects(body, effects, caller_roots, scope);
            if let Some(slot) = effects.get_mut(name) {
                let _ = merge_into(slot, call_effects);
            }
        }
        changed |= effects.get(name).cloned().unwrap_or_default() != before;
    }
    changed
}

/// Fold one callable's callees into its own summary. Returns whether it grew.
fn merge_callees(
    name: &str,
    graph: &BTreeMap<String, Vec<String>>,
    effects: &mut BTreeMap<String, ResourceEffects>,
) -> bool {
    let Some(callees) = graph.get(name) else {
        return false;
    };
    let merged = callees
        .iter()
        .fold(ResourceEffects::default(), |mut acc, callee| {
            let Some(e) = effects.get(callee) else {
                // Unknown callee: an intrinsic or an import. Only the ones that
                // cross the process boundary count (the same rule the direct
                // scan uses), so `Alloc#`/`Store#` do not read as output.
                if leaves_the_process(callee, false) {
                    acc.observable = true;
                }
                return acc;
            };
            acc.writes.extend(e.writes.iter().cloned());
            acc.reads.extend(e.reads.iter().cloned());
            acc.observable |= e.observable;
            acc.allocates |= e.allocates;
            acc
        });
    let Some(slot) = effects.get_mut(name) else {
        return false;
    };
    merge_into(slot, merged)
}

/// Fold a callee summary into a caller's slot. Returns whether anything grew.
fn merge_into(slot: &mut ResourceEffects, merged: ResourceEffects) -> bool {
    let before = slot.clone();
    slot.writes.extend(merged.writes);
    slot.reads.extend(merged.reads);
    slot.observable |= merged.observable;
    slot.allocates |= merged.allocates;
    slot.param_writes.extend(merged.param_writes);
    slot.param_reads.extend(merged.param_reads);
    slot.opaque_pointer_writes |= merged.opaque_pointer_writes;
    *slot != before
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Parse source into top-level items.
    fn parse(src: &str) -> Vec<TopLevel> {
        let tokens = crate::lexer::tokenize(src).unwrap();
        let mut p = crate::parser::Parser::new(tokens, src);
        p.parse_program().unwrap()
    }

    /// Summarise a program with no arena users.
    fn summarize(src: &str) -> ResourceMap {
        analyze_resource_effects(&parse(src), &HashSet::new())
    }

    #[test]
    fn attaching_regions_preserves_base_effects() {
        let items = parse(
            "let a: Int[8];
             defn fill(p: Ptr<Int>) { p[0] = 4; };
             node n [true][true] { fill(&a[2]); Print#(a[2]); term; };",
        );
        let arena = HashSet::from(["n".to_string()]);
        let base = analyze_base_resource_effects(&items, &arena);
        let full = analyze_resource_effects(&items, &arena);
        let node = base.of("n");
        assert!(node.observable && node.allocates && node.writes.contains("a"));
        assert_eq!(base.of("fill").param_writes, BTreeSet::from([0]));
        assert!(!node.regions_complete && node.write_regions.is_empty());
        assert!(full.of("n").regions_complete);
        for (name, mut effects) in full.effects {
            effects.regions_complete = false;
            effects.read_regions.clear();
            effects.write_regions.clear();
            assert_eq!(base.of(&name), effects, "{name}");
        }
    }

    #[test]
    fn direct_global_write_is_summarised_but_is_not_an_observable_sink() {
        let map = summarize(
            "let a: Int = 0;\n\
             node n [a < 1][a == 1] { a = a + 1; term; };",
        );
        let effects = map.of("n");
        assert!(effects.writes.contains("a"), "effects: {effects:?}");
        assert!(
            !effects.observable,
            "a write to disjoint state is not an ordering hazard"
        );
    }

    #[test]
    fn an_intrinsic_call_is_an_observable_sink() {
        let map = summarize("node n [true][true] { Print#(1); term; };");
        assert!(
            map.of("n").observable,
            "Print# reaches stdout, so it is an observable sink"
        );
    }

    #[test]
    fn transitive_write_through_one_defn_hop() {
        let map = summarize(
            "let a: Int = 0;\n\
             defn bump() -> Int { a = a + 1; term a; };\n\
             node n [a < 1][a == 1] { let v: Int = bump(); term; };",
        );
        let effects = map.of("n");
        assert!(
            effects.writes.contains("a"),
            "a write through a callee must be summarised, got: {effects:?}"
        );
    }

    #[test]
    fn transitive_write_through_two_hops() {
        let map = summarize(
            "let a: Int = 0;\n\
             defn inner() -> Int { a = a + 1; term a; };\n\
             defn outer() -> Int { term inner(); };\n\
             node n [a < 1][a == 1] { let v: Int = outer(); term; };",
        );
        assert!(
            map.of("n").writes.contains("a"),
            "two-hop write must propagate, got: {:?}",
            map.of("n")
        );
    }

    #[test]
    fn a_printing_callee_makes_the_caller_observable() {
        let map = summarize(
            "defn shout() -> Int { Print#(1); term 0; };\n\
             node quiet [true][true] { let v: Int = shout(); term; };",
        );
        assert!(
            map.of("quiet").observable,
            "a printing callee must make the caller observable"
        );
    }

    #[test]
    fn alloc_and_store_are_not_observable() {
        let map = summarize(
            "node n [true][true] { let p: Ptr = Alloc#(32) as Ptr; Store#(p as Int, 7, 8); term; };",
        );
        let e = map.of("n");
        assert!(!e.observable, "effects: {e:?}");
    }

    #[test]
    fn read_only_environment_intrinsic_is_not_an_observable_sink() {
        let map = summarize(
            "defn env_flag() -> Int { term Environ#(); };\n\
             node n [true][true] { let v: Int = env_flag(); term; };",
        );
        assert!(
            !map.of("n").observable,
            "read-only host input is not an ordering sink: {:?}",
            map.of("n")
        );
    }

    #[test]
    fn read_only_host_inputs_are_not_process_sinks() {
        for name in [
            "Environ#",
            "Argc#",
            "Args#",
            "EnvGet#",
            "SysQuery#",
            "DlSym#",
        ] {
            assert!(
                !leaves_the_process(name, false),
                "{name} is a read-only host input, not an observable sink"
            );
        }
        for name in ["Print#", "SysCall#", "SetEnv#", "GetCwd#"] {
            assert!(
                leaves_the_process(name, false),
                "{name} crosses the process boundary"
            );
        }
    }

    #[test]
    fn unknown_import_call_remains_an_observable_sink() {
        let map = summarize("node n [true][true] { let v: Int = host_emit(1); term; };");
        assert!(
            map.of("n").observable,
            "an unsummarised foreign call must stay observable: {:?}",
            map.of("n")
        );
    }

    #[test]
    fn locals_are_not_effects() {
        let map =
            summarize("node n [true][true] { let local: Int = 1; local = local + 1; term; };");
        let effects = map.of("n");
        assert!(
            effects.writes.is_empty(),
            "a local write is not a resource effect, got: {effects:?}"
        );
    }

    #[test]
    fn reads_are_tracked_for_write_read_overlap() {
        let map = summarize(
            "let a: Int = 0;\n\
             node writer [true][true] { a = 1; term; };\n\
             node reader [true][true] { let v: Int = a; term; };",
        );
        assert!(map.of("writer").writes.contains("a"));
        assert!(
            map.of("reader").reads.contains("a"),
            "reader must record the read, got: {:?}",
            map.of("reader")
        );
        let race = map.of("writer").races_with(&map.of("reader"));
        assert_eq!(
            race,
            Some(SharedAccess::WriteReads("a".to_string())),
            "write/read overlap must be reported"
        );
    }

    #[test]
    fn read_read_is_not_a_race() {
        let map = summarize(
            "let a: Int = 0;\n\
             node r1 [true][true] { let v: Int = a; term; };\n\
             node r2 [true][true] { let w: Int = a; term; };",
        );
        assert_eq!(map.of("r1").races_with(&map.of("r2")), None);
    }

    #[test]
    fn allocates_is_taken_from_needs_arena() {
        let items = parse("node n [true][true] { let p: Ptr = Alloc#(16) as Ptr; term; };");
        let mut needed = HashSet::new();
        needed.insert("n".to_string());
        let map = analyze_resource_effects(&items, &needed);
        assert!(
            map.of("n").allocates,
            "allocates must mirror analyze_arena_need's set"
        );
    }

    #[test]
    fn allocates_matches_analyze_arena_need_exactly() {
        // The two summaries must not drift: `allocates` IS that set.
        let mut items = parse(
            "defn grow() -> Int { let p: Ptr = Alloc#(64) as Ptr; term 0; };\n\
             node n [true][true] { let v: Int = grow(); term; };",
        );
        let needs = crate::analysis::allocation::analyze_arena_need(&mut items);
        let map = analyze_resource_effects(&items, &needs);
        for name in &needs {
            assert!(
                map.of(name).allocates,
                "'{name}' needs the arena per analyze_arena_need but the summary disagrees"
            );
        }
        assert!(
            map.of("n").allocates,
            "arena need propagates through the call graph in both summaries"
        );
    }
}
