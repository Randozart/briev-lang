// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//! Frame-inheriting allocation facts for region placement.
//!
//! A region frame is worth emitting only when at least one allocation can
//! actually adopt into it. Call-closure allocation sets over-count: an
//! ordinary child region owns its own allocations, and a barrier suspends
//! inheritance. This module evaluates the runtime ownership rule over merged
//! reclamation summaries so both frontends and the LLVM placement consumer
//! agree on when a frame is provably empty.
//!
//! Closed regions are the deliberate exception: the runtime closed-owner
//! record stays active through ordinary child regions and barriers, so those
//! allocations do adopt into the closed owner. An independently closed child
//! replaces the owner until it exits; only a transfer result it returns is
//! re-homed into the caller's frame.

use super::ReclamationPlan;
use std::collections::{BTreeMap, BTreeSet};

/// Stable allocation identity used by the frame analysis. HIR supplies an
/// expression `NodeId`; the AST parity walker supplies a deterministic
/// per-owner allocation ordinal. The identity is only compared within one
/// frontend; the emitted decision is the emptiness of the owner's set.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct FrameAllocation {
    pub(crate) owner: String,
    pub(crate) site: u32,
}

impl FrameAllocation {
    pub(crate) fn new(owner: impl Into<String>, site: u32) -> Self {
        Self {
            owner: owner.into(),
            site,
        }
    }
}

/// True when the emitter inlines the callee (a concrete member body) at the
/// call site rather than emitting an independent frame. Generic member
/// specializations carry the base member name as a `$` prefix.
pub(crate) fn is_inlined_member_target(callee: &str, targets: &BTreeSet<String>) -> bool {
    targets.iter().any(|target| {
        callee == target
            || callee
                .strip_prefix(target)
                .is_some_and(|rest| rest.starts_with('$'))
    })
}

/// Per-root graph facts needed to reconstruct frame ownership after the
/// ordered merge has settled barriers and region classifications.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct FrameSummary {
    /// Callables whose body was actually built in at least one root.
    pub(crate) owners: BTreeSet<String>,
    /// Real allocation sites owned by each callable (call images excluded).
    pub(crate) direct: BTreeMap<String, BTreeSet<FrameAllocation>>,
    /// Resolved direct call edges from each callable.
    pub(crate) calls: BTreeMap<String, BTreeSet<String>>,
    /// Calls whose concrete member body the emitter inlines into the caller.
    /// Such a body has no frame boundary of its own, so its allocations adopt
    /// into the caller's active frame.
    pub(crate) inline_calls: BTreeMap<String, BTreeSet<String>>,
    /// Real allocation roots reachable from each callable's result value.
    pub(crate) returned: BTreeMap<String, BTreeSet<FrameAllocation>>,
    /// Owners that have a real allocation without a stable site identity.
    /// Conservatively keeps their frame.
    pub(crate) unresolved: BTreeSet<String>,
}

impl FrameSummary {
    pub(crate) fn absorb(&mut self, other: Self) {
        self.owners.extend(other.owners);
        for (owner, sites) in other.direct {
            self.direct.entry(owner).or_default().extend(sites);
        }
        for (owner, callees) in other.calls {
            self.calls.entry(owner).or_default().extend(callees);
        }
        for (owner, callees) in other.inline_calls {
            self.inline_calls.entry(owner).or_default().extend(callees);
        }
        for (owner, sites) in other.returned {
            self.returned.entry(owner).or_default().extend(sites);
        }
        self.unresolved.extend(other.unresolved);
    }
}

/// Set of allocation sites proven to adopt into each owner's frame.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct FrameInheritanceEvidence {
    pub(crate) inheriting: BTreeMap<String, BTreeSet<FrameAllocation>>,
    pub(crate) unresolved: BTreeSet<String>,
    pub(crate) known_owners: BTreeSet<String>,
}

impl FrameInheritanceEvidence {
    /// True only when the owner was inspected and has no allocation that can
    /// adopt into its active frame. Missing facts remain conservative.
    pub(crate) fn proven_empty(&self, owner: &str) -> bool {
        self.known_owners.contains(owner)
            && !self.unresolved.contains(owner)
            && self.inheriting.get(owner).is_none_or(BTreeSet::is_empty)
    }
}

/// Evaluate frame inheritance against the settled plan.
pub(crate) fn analyze(summary: &FrameSummary, plan: &ReclamationPlan) -> FrameInheritanceEvidence {
    let owners: Vec<_> = summary.owners.iter().cloned().collect();
    let mut own = empty_ownership(&owners);
    let mut transferred = BTreeMap::new();
    let mut unresolved = summary.unresolved.clone();
    let mut converged = false;

    // Closed regions may own allocations below ordinary regions/barriers, and
    // transfer results move upward through nested region boundaries. Both
    // relations are monotone in `transferred`, so iterate to the least fixed
    // point instead of depending on owner-name order.
    let limit = owners.len().saturating_mul(2).saturating_add(4);
    for _ in 0..limit {
        let next = next_ownership(&owners, summary, plan, &transferred, &mut unresolved);
        let next_transferred = next_transfers(&next, summary, plan);
        if next == own && next_transferred == transferred {
            converged = true;
            break;
        }
        own = next;
        transferred = next_transferred;
    }
    if !converged {
        unresolved.extend(owners.iter().cloned());
    }

    FrameInheritanceEvidence {
        inheriting: own,
        unresolved,
        known_owners: summary.owners.clone(),
    }
}

fn empty_ownership(owners: &[String]) -> BTreeMap<String, BTreeSet<FrameAllocation>> {
    owners
        .iter()
        .map(|owner| (owner.clone(), BTreeSet::new()))
        .collect()
}

fn next_ownership(
    owners: &[String],
    summary: &FrameSummary,
    plan: &ReclamationPlan,
    transferred: &BTreeMap<String, BTreeSet<FrameAllocation>>,
    unresolved: &mut BTreeSet<String>,
) -> BTreeMap<String, BTreeSet<FrameAllocation>> {
    owners
        .iter()
        .map(|owner| {
            let sites = owner_payload(owner, summary, plan, transferred, unresolved);
            (owner.clone(), sites)
        })
        .collect()
}

fn owner_payload(
    owner: &str,
    summary: &FrameSummary,
    plan: &ReclamationPlan,
    transferred: &BTreeMap<String, BTreeSet<FrameAllocation>>,
    unresolved: &mut BTreeSet<String>,
) -> BTreeSet<FrameAllocation> {
    if !plan.regions.contains(owner) {
        return BTreeSet::new();
    }
    let mut context = PayloadContext {
        summary,
        plan,
        transferred,
        unresolved,
    };
    if plan.closed_regions.contains(owner) {
        collect_payload(owner, None, true, &mut context)
    } else {
        collect_payload(owner, Some(owner), false, &mut context)
    }
}

fn next_transfers(
    own: &BTreeMap<String, BTreeSet<FrameAllocation>>,
    summary: &FrameSummary,
    plan: &ReclamationPlan,
) -> BTreeMap<String, BTreeSet<FrameAllocation>> {
    plan.transfer_returns
        .iter()
        .map(|owner| {
            let moved = own
                .get(owner)
                .into_iter()
                .flatten()
                .filter(|site| {
                    summary
                        .returned
                        .get(owner)
                        .is_some_and(|returned| returned.contains(*site))
                })
                .cloned()
                .collect();
            (owner.clone(), moved)
        })
        .collect()
}

fn direct(owner: &str, summary: &FrameSummary) -> BTreeSet<FrameAllocation> {
    summary.direct.get(owner).cloned().unwrap_or_default()
}

struct PayloadContext<'a> {
    summary: &'a FrameSummary,
    plan: &'a ReclamationPlan,
    transferred: &'a BTreeMap<String, BTreeSet<FrameAllocation>>,
    unresolved: &'a mut BTreeSet<String>,
}

enum CalleeStep {
    Push(String),
    Include(BTreeSet<FrameAllocation>),
    Unresolved,
    Stop,
}

impl PayloadContext<'_> {
    fn known_push(&self, callee: &str) -> CalleeStep {
        if self.summary.owners.contains(callee) {
            CalleeStep::Push(callee.to_string())
        } else {
            CalleeStep::Unresolved
        }
    }

    fn transferred_step(&self, callee: &str) -> CalleeStep {
        match self.transferred.get(callee) {
            Some(moved) => CalleeStep::Include(moved.clone()),
            None if !self.summary.owners.contains(callee) => CalleeStep::Unresolved,
            None => CalleeStep::Stop,
        }
    }

    fn region_step(&self, callee: &str) -> CalleeStep {
        if self.plan.transfer_returns.contains(callee) {
            self.transferred_step(callee)
        } else {
            CalleeStep::Stop
        }
    }

    fn special_step(
        &self,
        owner: &str,
        callee: &str,
        inlined: bool,
        root_region: Option<&str>,
    ) -> Option<CalleeStep> {
        if inlined {
            // The emitter expands concrete member bodies at the call site;
            // there is no child frame to intercept their allocations.
            return Some(self.known_push(callee));
        }
        (root_region == Some(callee) || callee == owner).then(|| self.known_push(callee))
    }

    fn transparent_step(
        &self,
        owner: &str,
        callee: &str,
        inlined: bool,
        root_region: Option<&str>,
    ) -> CalleeStep {
        if let Some(step) = self.special_step(owner, callee, inlined, root_region) {
            return step;
        }
        if self.plan.regions.contains(callee) {
            return self.region_step(callee);
        }
        if self.plan.barriers.contains(callee) || !self.plan.known.contains(callee) {
            // A barrier suspends inheritance; an unknown callable is emitted
            // in barrier mode. Neither adopts into this frame.
            return CalleeStep::Stop;
        }
        if self.summary.owners.contains(callee) {
            CalleeStep::Push(callee.to_string())
        } else if self.plan.known.contains(callee) {
            CalleeStep::Unresolved
        } else {
            CalleeStep::Stop
        }
    }

    fn closed_step(&self, start: &str, callee: &str, inlined: bool) -> CalleeStep {
        if inlined || callee == start {
            return self.known_push(callee);
        }
        if self.plan.closed_regions.contains(callee) {
            return self.region_step(callee);
        }
        if self.summary.owners.contains(callee) {
            CalleeStep::Push(callee.to_string())
        } else {
            // The closed owner remains active through a barrier, so an
            // unmodeled callee could still adopt into it.
            CalleeStep::Unresolved
        }
    }
}

/// Work item for the frame-ownership walk. Edges are queued separately so
/// the traversal has one explicit loop regardless of call-graph fan-out.
enum PayloadWork {
    Enter(String),
    Edge {
        owner: String,
        callee: String,
        inlined: bool,
    },
}

/// Collect the allocations adopted by a frame. `closed` selects the
/// closed-owner rule; otherwise `root_region` marks the self-call owner whose
/// frame is being computed.
fn collect_payload(
    start: &str,
    root_region: Option<&str>,
    closed: bool,
    context: &mut PayloadContext<'_>,
) -> BTreeSet<FrameAllocation> {
    let mut sites = BTreeSet::new();
    let mut visited = BTreeSet::new();
    let mut pending = vec![PayloadWork::Enter(start.to_string())];
    while let Some(work) = pending.pop() {
        match work {
            PayloadWork::Enter(owner) => {
                if !visited.insert(owner.clone()) {
                    continue;
                }
                sites.extend(direct(&owner, context.summary));
                let inlined = context.summary.inline_calls.get(&owner);
                let edges = context
                    .summary
                    .calls
                    .get(&owner)
                    .into_iter()
                    .flatten()
                    .chain(inlined.into_iter().flatten())
                    .map(|callee| PayloadWork::Edge {
                        owner: owner.clone(),
                        callee: callee.clone(),
                        inlined: inlined.is_some_and(|set| set.contains(callee)),
                    });
                pending.extend(edges);
            }
            PayloadWork::Edge {
                owner,
                callee,
                inlined,
            } => {
                let step = if closed {
                    context.closed_step(start, &callee, inlined)
                } else {
                    context.transparent_step(&owner, &callee, inlined, root_region)
                };
                apply_step(start, step, &mut pending, &mut sites, context.unresolved);
            }
        }
    }
    sites
}

fn apply_step(
    start: &str,
    step: CalleeStep,
    pending: &mut Vec<PayloadWork>,
    sites: &mut BTreeSet<FrameAllocation>,
    unresolved: &mut BTreeSet<String>,
) {
    match step {
        CalleeStep::Push(callee) => pending.push(PayloadWork::Enter(callee)),
        CalleeStep::Include(moved) => sites.extend(moved),
        CalleeStep::Unresolved => {
            unresolved.insert(start.to_string());
        }
        CalleeStep::Stop => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn site(owner: &str, site: u32) -> FrameAllocation {
        FrameAllocation::new(owner, site)
    }

    fn plan(regions: &[&str]) -> ReclamationPlan {
        ReclamationPlan {
            known: [
                "caller", "region", "inherit", "barrier", "transfer", "closed",
            ]
            .into_iter()
            .map(str::to_string)
            .collect(),
            regions: regions.iter().map(|name| name.to_string()).collect(),
            ..Default::default()
        }
    }

    #[test]
    fn child_region_allocation_does_not_keep_the_caller_frame() {
        let mut summary = FrameSummary::default();
        summary
            .owners
            .extend(["caller", "region"].into_iter().map(str::to_string));
        summary
            .calls
            .insert("caller".into(), ["region".into()].into_iter().collect());
        summary
            .direct
            .insert("region".into(), [site("region", 1)].into_iter().collect());
        let mut plan = plan(&["caller", "region"]);
        let evidence = analyze(&summary, &plan);
        assert!(evidence.proven_empty("caller"), "{evidence:#?}");
        assert!(!evidence.proven_empty("region"), "{evidence:#?}");

        // A region-owning callee is the forced negative control: when the
        // callee stops owning a frame, its allocation inherits the caller.
        plan.regions.remove("region");
        let evidence = analyze(&summary, &plan);
        assert!(!evidence.proven_empty("caller"), "{evidence:#?}");
    }

    #[test]
    fn inlined_member_body_keeps_the_caller_frame() {
        let mut summary = FrameSummary::default();
        summary
            .owners
            .extend(["caller", "member"].into_iter().map(str::to_string));
        summary
            .calls
            .insert("caller".into(), ["member".into()].into_iter().collect());
        summary
            .inline_calls
            .insert("caller".into(), ["member".into()].into_iter().collect());
        summary
            .direct
            .insert("member".into(), [site("member", 1)].into_iter().collect());
        // Even if the standalone member was classified as a region, its body
        // is inlined into the caller and its allocation adopts there.
        let plan = plan(&["caller", "member"]);
        let evidence = analyze(&summary, &plan);
        assert!(!evidence.proven_empty("caller"), "{evidence:#?}");
    }

    #[test]
    fn barrier_suspends_inheritance_but_transparent_callee_inherits() {
        let mut summary = FrameSummary::default();
        summary.owners.extend(
            ["caller", "inherit", "barrier"]
                .into_iter()
                .map(str::to_string),
        );
        summary.calls.insert(
            "caller".into(),
            ["inherit".into(), "barrier".into()].into_iter().collect(),
        );
        summary
            .calls
            .insert("inherit".into(), ["barrier".into()].into_iter().collect());
        summary
            .direct
            .insert("barrier".into(), [site("barrier", 1)].into_iter().collect());
        let mut plan = plan(&["caller"]);
        plan.barriers.insert("barrier".into());
        let evidence = analyze(&summary, &plan);
        assert!(evidence.proven_empty("caller"), "{evidence:#?}");

        let mut summary_no_barrier = summary.clone();
        summary_no_barrier
            .direct
            .insert("inherit".into(), [site("inherit", 2)].into_iter().collect());
        let evidence = analyze(&summary_no_barrier, &plan);
        assert!(!evidence.proven_empty("caller"), "{evidence:#?}");
    }

    #[test]
    fn transferred_region_result_keeps_the_caller_frame() {
        let mut summary = FrameSummary::default();
        summary
            .owners
            .extend(["caller", "transfer"].into_iter().map(str::to_string));
        summary
            .calls
            .insert("caller".into(), ["transfer".into()].into_iter().collect());
        summary.direct.insert(
            "transfer".into(),
            [site("transfer", 7)].into_iter().collect(),
        );
        summary.returned.insert(
            "transfer".into(),
            [site("transfer", 7)].into_iter().collect(),
        );
        let mut plan = plan(&["caller", "transfer"]);
        plan.transfer_returns.insert("transfer".into());
        let evidence = analyze(&summary, &plan);
        assert!(!evidence.proven_empty("caller"), "{evidence:#?}");
    }

    #[test]
    fn closed_owner_keeps_allocations_across_barriers_and_child_regions() {
        let mut summary = FrameSummary::default();
        summary.owners.extend(
            ["closed", "barrier", "child"]
                .into_iter()
                .map(str::to_string),
        );
        summary.calls.insert(
            "closed".into(),
            ["barrier".into(), "child".into()].into_iter().collect(),
        );
        summary
            .direct
            .insert("barrier".into(), [site("barrier", 1)].into_iter().collect());
        summary
            .direct
            .insert("child".into(), [site("child", 2)].into_iter().collect());
        let mut plan = plan(&["closed", "child"]);
        plan.closed_regions.insert("closed".into());
        plan.barriers.insert("barrier".into());
        let evidence = analyze(&summary, &plan);
        assert!(!evidence.proven_empty("closed"), "{evidence:#?}");
    }

    #[test]
    fn independently_closed_child_is_not_owned_by_its_parent() {
        let mut summary = FrameSummary::default();
        summary
            .owners
            .extend(["outer", "inner"].into_iter().map(str::to_string));
        summary
            .calls
            .insert("outer".into(), ["inner".into()].into_iter().collect());
        summary
            .direct
            .insert("inner".into(), [site("inner", 1)].into_iter().collect());
        let mut plan = plan(&["outer", "inner"]);
        plan.closed_regions.extend(["outer".into(), "inner".into()]);
        let evidence = analyze(&summary, &plan);
        assert!(evidence.proven_empty("outer"), "{evidence:#?}");
        assert!(!evidence.proven_empty("inner"), "{evidence:#?}");
    }
}

impl super::Graph {
    /// Extract the frame-relevant call/allocation summary from one solved
    /// owner root. Returns are recorded per callable because a transfer-region
    /// result is re-homed into the caller's frame even though the child owned
    /// its frame while executing.
    pub(crate) fn frame_summary(&self) -> FrameSummary {
        let mut summary = FrameSummary::default();
        let targets = self
            .methods
            .values()
            .flatten()
            .cloned()
            .collect::<BTreeSet<_>>();
        for name in &self.built {
            summary.owners.insert(name.clone());
            let (direct, direct_unresolved) = self.frame_direct(name);
            if direct_unresolved {
                summary.unresolved.insert(name.clone());
            }
            if !direct.is_empty() {
                summary.direct.insert(name.clone(), direct);
            }
            let (calls, inlined) = self.frame_calls_for(name, &targets);
            if !calls.is_empty() {
                summary.calls.insert(name.clone(), calls);
            }
            if !inlined.is_empty() {
                summary.inline_calls.insert(name.clone(), inlined);
            }
            let (returned, returned_unresolved) = self.frame_returned(name);
            if returned_unresolved {
                summary.unresolved.insert(name.clone());
            }
            if !returned.is_empty() {
                summary.returned.insert(name.clone(), returned);
            }
        }
        summary
    }

    fn frame_direct(&self, name: &str) -> (BTreeSet<FrameAllocation>, bool) {
        let mut sites = BTreeSet::new();
        let mut unresolved = false;
        for node in self.owner_allocations.get(name).into_iter().flatten() {
            if self.image_nodes.contains(node) {
                continue;
            }
            match self.allocation_site.get(node) {
                Some(site) => {
                    sites.insert(FrameAllocation::new(name, *site));
                }
                None => unresolved = true,
            }
        }
        (sites, unresolved)
    }

    fn frame_calls_for(
        &self,
        name: &str,
        targets: &BTreeSet<String>,
    ) -> (BTreeSet<String>, BTreeSet<String>) {
        let mut calls = BTreeSet::new();
        let mut inlined = BTreeSet::new();
        for callee in self.frame_calls.get(name).into_iter().flatten() {
            if is_inlined_member_target(callee, targets) {
                inlined.insert(callee.clone());
            } else {
                calls.insert(callee.clone());
            }
        }
        (calls, inlined)
    }

    fn frame_returned(&self, name: &str) -> (BTreeSet<FrameAllocation>, bool) {
        let Some(callable) = self.callables.get(name) else {
            return (BTreeSet::new(), false);
        };
        let reached = self.reachable(self.points[callable.result].iter());
        let mut sites = BTreeSet::new();
        let mut unresolved = false;
        for node in &reached {
            if self.image_nodes.contains(node) {
                continue;
            }
            let Some(owner) = self.allocation_owner.get(node) else {
                continue;
            };
            match self.allocation_site.get(node) {
                Some(site) => {
                    sites.insert(FrameAllocation::new(owner, *site));
                }
                None => unresolved = true,
            }
        }
        (sites, unresolved)
    }
}
