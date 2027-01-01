// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//! PE-1 typed HIR fact layer: value versions, domains, provenance,
//! invalidation, and consumer registration.
//!
//! This is a revision-bound sidecar to the existing `HirFacts` projection. It
//! does not mutate the HIR or emit IR. The first domains are alias/effects and
//! loops; range and ownership carry the invalidation controls required by the
//! PE-1 programme (writes, unknown calls, address escape, branch joins).

use super::expr::{HirExpr, HirExprKind, HirLiteral};
use super::ids::{DefId, NodeId};
#[cfg(not(target_arch = "wasm32"))]
use super::loop_shape::build_loop_shapes;
use super::ownership::{HirOwnershipClass, HirValueKey};
use super::pattern::{HirPattern, HirPatternKind};
use super::program::{HirCallable, HirCallableKind, HirProgram};
use super::range::Interval;
use super::stmt::{HirStmt, HirStmtKind};
#[cfg(not(target_arch = "wasm32"))]
use super::transition_graph::HirReactorTransitionGraph;
#[cfg(not(target_arch = "wasm32"))]
use crate::analysis::loop_shape::Bound;
#[cfg(not(target_arch = "wasm32"))]
use crate::analysis::transition_graph::ConvergeDirection;
use crate::ast::{BinaryOpKind, UnaryOpKind};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

pub use super::range::RangeFact;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct RevisionId(pub [u8; 32]);

impl fmt::Display for RevisionId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for byte in self.0 {
            write!(f, "{byte:02x}")?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct FactContext {
    pub target: Option<String>,
    pub config: Option<String>,
    pub abi: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct ValueVersion {
    pub value: HirValueKey,
    pub generation: u32,
}

impl fmt::Display for ValueVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/g{}", self.value, self.generation)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum FactDomain {
    Alias,
    Ownership,
    Range,
    Effects,
    Loop,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum FactKey {
    Alias { value: ValueVersion },
    Ownership { value: ValueVersion },
    Range { value: ValueVersion },
    Effects { callable: DefId },
    Loop { callable: DefId },
}

impl FactKey {
    pub fn domain(&self) -> FactDomain {
        match self {
            FactKey::Alias { .. } => FactDomain::Alias,
            FactKey::Ownership { .. } => FactDomain::Ownership,
            FactKey::Range { .. } => FactDomain::Range,
            FactKey::Effects { .. } => FactDomain::Effects,
            FactKey::Loop { .. } => FactDomain::Loop,
        }
    }
}

impl fmt::Display for FactKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FactKey::Alias { value } => write!(f, "alias/{value}"),
            FactKey::Ownership { value } => write!(f, "ownership/{value}"),
            FactKey::Range { value } => write!(f, "range/{value}"),
            FactKey::Effects { callable } => write!(f, "effects/callable/{}", callable.0),
            FactKey::Loop { callable } => write!(f, "loop/callable/{}", callable.0),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct FactId {
    pub key: FactKey,
    pub revision: RevisionId,
}

impl FactId {
    pub fn new(key: FactKey, revision: RevisionId) -> Self {
        Self { key, revision }
    }
}

impl fmt::Display for FactId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}@r{}", self.key, self.revision)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum FactPremise {
    Fact(FactId),
    Atom(&'static str),
    Value(ValueVersion),
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct FactProvenance {
    pub producer: String,
    pub premises: Vec<FactPremise>,
    pub revision: RevisionId,
    pub target: Option<String>,
    pub config: Option<String>,
    pub abi: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum DefeatTerm {
    UnknownCallAt(NodeId),
    UnknownEffectAt(NodeId),
    WriteToValue(HirValueKey),
    AddressEscape(HirValueKey),
    BranchJoin(HirValueKey),
    LoopJoin(HirValueKey),
    NoBoundedPrecondition(DefId),
    NoCanonicalIncrement(DefId),
    NonCanonicalExit(DefId),
    LoopBoundWritten(DefId),
    UnresolvedLoopCounter(DefId),
    UnresolvedLoopBound(DefId),
    UnresolvedLoopValue(DefId),
    ContextMismatch,
    RevisionMismatch,
    StaleValueVersion(HirValueKey),
    UnknownFact,
}

impl fmt::Display for DefeatTerm {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DefeatTerm::UnknownCallAt(node) => write!(f, "unknown-call@{}", node.0),
            DefeatTerm::UnknownEffectAt(node) => write!(f, "unknown-effect@{}", node.0),
            DefeatTerm::WriteToValue(value) => write!(f, "write/{value}"),
            DefeatTerm::AddressEscape(value) => write!(f, "address-escape/{value}"),
            DefeatTerm::BranchJoin(value) => write!(f, "branch-join/{value}"),
            DefeatTerm::LoopJoin(value) => write!(f, "loop-join/{value}"),
            DefeatTerm::NoBoundedPrecondition(callable) => {
                write!(f, "no-bounded-precondition/callable/{}", callable.0)
            }
            DefeatTerm::NoCanonicalIncrement(callable) => {
                write!(f, "no-canonical-increment/callable/{}", callable.0)
            }
            DefeatTerm::NonCanonicalExit(callable) => {
                write!(f, "non-canonical-exit/callable/{}", callable.0)
            }
            DefeatTerm::LoopBoundWritten(callable) => {
                write!(f, "loop-bound-written/callable/{}", callable.0)
            }
            DefeatTerm::UnresolvedLoopCounter(callable) => {
                write!(f, "unresolved-loop-counter/callable/{}", callable.0)
            }
            DefeatTerm::UnresolvedLoopBound(callable) => {
                write!(f, "unresolved-loop-bound/callable/{}", callable.0)
            }
            DefeatTerm::UnresolvedLoopValue(callable) => {
                write!(f, "unresolved-loop-value/callable/{}", callable.0)
            }
            DefeatTerm::ContextMismatch => f.write_str("context-mismatch"),
            DefeatTerm::RevisionMismatch => f.write_str("revision-mismatch"),
            DefeatTerm::StaleValueVersion(value) => write!(f, "stale-value/{value}"),
            DefeatTerm::UnknownFact => f.write_str("unknown-fact"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum FactStatus<T> {
    Proven(T),
    Defeated(BTreeSet<DefeatTerm>),
    Unknown,
}

impl<T> FactStatus<T> {
    pub fn is_proven(&self) -> bool {
        matches!(self, FactStatus::Proven(_))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct FactRecord<T> {
    pub id: FactId,
    pub status: FactStatus<T>,
    pub provenance: FactProvenance,
}

impl<T> FactRecord<T> {
    pub fn value(&self) -> Option<&T> {
        match &self.status {
            FactStatus::Proven(value) => Some(value),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum AliasStatus {
    /// No other live value may share this value's storage. Emitted only for
    /// fresh, non-escaping producers in PE-1.
    Unique,
    /// This value may share storage with the listed versions.
    MayAlias(BTreeSet<ValueVersion>),
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct AliasFact {
    pub status: AliasStatus,
    pub escaped: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct OwnershipFact {
    pub class: HirOwnershipClass,
    pub escaped: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum MemoryAccess {
    Global { declaration: NodeId },
    Param { callable: DefId, index: u32 },
    Local { value: HirValueKey },
    Unknown,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct EffectSummary {
    pub reads: BTreeSet<MemoryAccess>,
    pub writes: BTreeSet<MemoryAccess>,
    pub observable: bool,
    pub may_escape: bool,
    pub unknown_effect_sites: BTreeSet<NodeId>,
}

impl EffectSummary {
    /// True only when no observable, unknown, or externally visible write is
    /// present. Reads are allowed; local writes are not in the summary.
    pub fn is_pure(&self) -> bool {
        !self.observable && self.unknown_effect_sites.is_empty()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum CallTarget {
    Callable(DefId),
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum LoopDirection {
    Increasing,
    Decreasing,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum LoopBound {
    Literal(i64),
    Global { declaration: NodeId },
    Constant { value: NodeId },
    Init { value: Option<NodeId> },
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoopFact {
    pub exit_op: crate::ast::BinaryOpKind,
    pub counter: Option<HirValueKey>,
    pub bound: LoopBound,
    pub direction: LoopDirection,
    pub counter_only_writes: bool,
    pub carried: BTreeSet<HirValueKey>,
    pub writes: BTreeSet<HirValueKey>,
    pub is_pure: bool,
    pub has_swan_song: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HirValueVersions {
    pub latest: BTreeMap<HirValueKey, u32>,
    pub expression_uses: BTreeMap<NodeId, ValueVersion>,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct ConsumerId(pub String);

impl ConsumerId {
    pub fn new(name: impl Into<String>) -> Self {
        Self(name.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum ConsumerOutcome {
    Consumed,
    EmittedAnyway { reason: String },
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct FactConsumption {
    pub fact: FactId,
    pub consumer: ConsumerId,
    pub obligation: String,
    pub outcome: ConsumerOutcome,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ConsumerRegistry {
    pub revision: RevisionId,
    allowed: BTreeMap<ConsumerId, BTreeSet<FactDomain>>,
    entries: BTreeMap<FactId, Vec<FactConsumption>>,
}

impl ConsumerRegistry {
    pub fn new(revision: RevisionId) -> Self {
        Self {
            revision,
            allowed: BTreeMap::new(),
            entries: BTreeMap::new(),
        }
    }

    pub fn register(&mut self, consumer: ConsumerId, domains: &[FactDomain]) {
        self.allowed
            .entry(consumer)
            .or_default()
            .extend(domains.iter().copied());
    }

    pub fn allows(&self, consumer: &ConsumerId, domain: FactDomain) -> bool {
        self.allowed
            .get(consumer)
            .is_some_and(|domains| domains.contains(&domain))
    }

    pub fn records(&self, fact: &FactId) -> &[FactConsumption] {
        self.entries.get(fact).map(Vec::as_slice).unwrap_or(&[])
    }

    pub fn all_records(&self) -> Vec<&FactConsumption> {
        self.entries.values().flatten().collect()
    }

    pub fn record_emitted_anyway(
        &mut self,
        fact: FactId,
        consumer: ConsumerId,
        obligation: &str,
        reason: &str,
    ) -> bool {
        if fact.revision != self.revision || !self.allows(&consumer, fact.key.domain()) {
            return false;
        }
        self.record(FactConsumption {
            fact,
            consumer,
            obligation: obligation.to_string(),
            outcome: ConsumerOutcome::EmittedAnyway {
                reason: reason.to_string(),
            },
        });
        true
    }

    fn record(&mut self, consumption: FactConsumption) {
        self.entries
            .entry(consumption.fact.clone())
            .or_default()
            .push(consumption);
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConsumeOutcome {
    Consumed,
    Stale,
    Unregistered,
    Defeated(BTreeSet<DefeatTerm>),
    Unknown,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HirFactLayer {
    pub revision: RevisionId,
    pub context: FactContext,
    pub value_versions: HirValueVersions,
    pub aliases: BTreeMap<FactKey, FactRecord<AliasFact>>,
    pub ownership: BTreeMap<FactKey, FactRecord<OwnershipFact>>,
    pub ranges: BTreeMap<FactKey, FactRecord<RangeFact>>,
    pub effects: BTreeMap<FactKey, FactRecord<EffectSummary>>,
    pub calls: BTreeMap<NodeId, CallTarget>,
    pub loops: BTreeMap<FactKey, FactRecord<LoopFact>>,
}

impl HirFactLayer {
    pub fn revision(&self) -> RevisionId {
        self.revision
    }

    pub fn context(&self) -> &FactContext {
        &self.context
    }

    pub fn alias(&self, value: &ValueVersion) -> FactStatus<&FactRecord<AliasFact>> {
        query_record(self.aliases.get(&FactKey::Alias {
            value: value.clone(),
        }))
    }

    pub fn ownership(&self, value: &ValueVersion) -> FactStatus<&FactRecord<OwnershipFact>> {
        query_record(self.ownership.get(&FactKey::Ownership {
            value: value.clone(),
        }))
    }

    pub fn range(&self, value: &ValueVersion) -> FactStatus<&FactRecord<RangeFact>> {
        query_record(self.ranges.get(&FactKey::Range {
            value: value.clone(),
        }))
    }

    pub fn effects_for_callable(&self, callable: DefId) -> FactStatus<&FactRecord<EffectSummary>> {
        query_record(self.effects.get(&FactKey::Effects { callable }))
    }

    /// Consumer-facing status query keyed by the stable callable identity.
    /// Callers obtain the `DefId` from the final HIR; names are never fact
    /// keys.
    pub fn effect_summary_for_callable(&self, callable: DefId) -> FactStatus<&EffectSummary> {
        match self.effects_for_callable(callable) {
            FactStatus::Proven(record) => match record.value() {
                Some(summary) => FactStatus::Proven(summary),
                None => FactStatus::Unknown,
            },
            FactStatus::Defeated(terms) => FactStatus::Defeated(terms),
            FactStatus::Unknown => FactStatus::Unknown,
        }
    }

    pub fn effects_for_call(&self, call: NodeId) -> FactStatus<&FactRecord<EffectSummary>> {
        match self.calls.get(&call).copied() {
            Some(CallTarget::Callable(callable)) => self.effects_for_callable(callable),
            Some(CallTarget::Unknown) | None => {
                FactStatus::Defeated(BTreeSet::from([DefeatTerm::UnknownCallAt(call)]))
            }
        }
    }

    pub fn purity_for_callable(&self, callable: DefId) -> FactStatus<bool> {
        match self.effects_for_callable(callable) {
            FactStatus::Proven(record) => match record.value() {
                Some(summary) if summary.unknown_effect_sites.is_empty() => {
                    FactStatus::Proven(summary.is_pure())
                }
                Some(summary) => FactStatus::Defeated(
                    summary
                        .unknown_effect_sites
                        .iter()
                        .map(|node| DefeatTerm::UnknownEffectAt(*node))
                        .collect(),
                ),
                None => FactStatus::Unknown,
            },
            FactStatus::Defeated(terms) => FactStatus::Defeated(terms),
            FactStatus::Unknown => FactStatus::Unknown,
        }
    }

    pub fn loop_fact(&self, callable: DefId) -> FactStatus<&FactRecord<LoopFact>> {
        query_record(self.loops.get(&FactKey::Loop { callable }))
    }

    pub fn current_version(&self, value: &HirValueKey) -> Option<ValueVersion> {
        self.value_versions
            .latest
            .get(value)
            .map(|generation| ValueVersion {
                value: value.clone(),
                generation: *generation,
            })
    }

    pub fn alias_at_current(&self, value: &HirValueKey) -> FactStatus<&FactRecord<AliasFact>> {
        let Some(version) = self.current_version(value) else {
            return FactStatus::Unknown;
        };
        self.alias(&version)
    }

    pub fn ownership_at_current(
        &self,
        value: &HirValueKey,
    ) -> FactStatus<&FactRecord<OwnershipFact>> {
        let Some(version) = self.current_version(value) else {
            return FactStatus::Unknown;
        };
        self.ownership(&version)
    }

    pub fn range_at_current(&self, value: &HirValueKey) -> FactStatus<&FactRecord<RangeFact>> {
        let Some(version) = self.current_version(value) else {
            return FactStatus::Unknown;
        };
        self.range(&version)
    }

    pub fn is_current(&self, id: &FactId) -> bool {
        if id.revision != self.revision {
            return false;
        }
        match &id.key {
            FactKey::Alias { value } | FactKey::Ownership { value } | FactKey::Range { value } => {
                self.value_versions
                    .latest
                    .get(&value.value)
                    .is_some_and(|generation| *generation == value.generation)
            }
            FactKey::Effects { .. } | FactKey::Loop { .. } => true,
        }
    }

    pub fn status_of(&self, id: &FactId) -> FactStatus<()> {
        if id.revision != self.revision {
            return FactStatus::Defeated(BTreeSet::from([DefeatTerm::RevisionMismatch]));
        }
        if !self.is_current(id) {
            let term = match &id.key {
                FactKey::Alias { value }
                | FactKey::Ownership { value }
                | FactKey::Range { value } => DefeatTerm::StaleValueVersion(value.value.clone()),
                _ => DefeatTerm::RevisionMismatch,
            };
            return FactStatus::Defeated(BTreeSet::from([term]));
        }
        self.record_status(&id.key)
    }

    /// Record status without the current-generation gate. Used only by
    /// generation-scoped consumers (e.g. a slot-lifetime width proof) that
    /// deliberately read each write generation as the evidence for the value
    /// stored by that write, never as a claim about the current value.
    fn record_status(&self, key: &FactKey) -> FactStatus<()> {
        match key {
            FactKey::Alias { .. } => query_status(self.aliases.get(key)),
            FactKey::Ownership { .. } => query_status(self.ownership.get(key)),
            FactKey::Range { .. } => query_status(self.ranges.get(key)),
            FactKey::Effects { .. } => query_status(self.effects.get(key)),
            FactKey::Loop { .. } => query_status(self.loops.get(key)),
        }
    }

    fn record_consumed(
        &self,
        registry: &mut ConsumerRegistry,
        consumer: &ConsumerId,
        id: &FactId,
        obligation: &str,
    ) -> ConsumeOutcome {
        match self.record_status(&id.key) {
            FactStatus::Proven(()) => {
                registry.record(FactConsumption {
                    fact: id.clone(),
                    consumer: consumer.clone(),
                    obligation: obligation.to_string(),
                    outcome: ConsumerOutcome::Consumed,
                });
                ConsumeOutcome::Consumed
            }
            FactStatus::Defeated(terms) => ConsumeOutcome::Defeated(terms),
            FactStatus::Unknown => ConsumeOutcome::Unknown,
        }
    }

    pub fn consume(
        &self,
        registry: &mut ConsumerRegistry,
        consumer: &ConsumerId,
        id: &FactId,
        obligation: &str,
    ) -> ConsumeOutcome {
        if registry.revision != self.revision || id.revision != self.revision {
            return ConsumeOutcome::Stale;
        }
        if !registry.allows(consumer, id.key.domain()) {
            return ConsumeOutcome::Unregistered;
        }
        match self.status_of(id) {
            FactStatus::Proven(()) => {
                registry.record(FactConsumption {
                    fact: id.clone(),
                    consumer: consumer.clone(),
                    obligation: obligation.to_string(),
                    outcome: ConsumerOutcome::Consumed,
                });
                ConsumeOutcome::Consumed
            }
            FactStatus::Defeated(terms) => ConsumeOutcome::Defeated(terms),
            FactStatus::Unknown => ConsumeOutcome::Unknown,
        }
    }

    /// Consume a fact tied to a specific historical generation (PE-5 C3 slot
    /// width). The current-value `consume` rejects any version superseded by a
    /// later write (`StaleValueVersion`); a slot-lifetime proof must account
    /// for every value ever stored, so each generation is consumed as the
    /// evidence for that write. Revision, domain registration, and the
    /// record's own Proven status are still enforced; defeated/unknown records
    /// never consume. Undo: remove once the range domain exposes a first-class
    /// slot-lifetime fact.
    pub fn consume_generation_scoped(
        &self,
        registry: &mut ConsumerRegistry,
        consumer: &ConsumerId,
        id: &FactId,
        obligation: &str,
    ) -> ConsumeOutcome {
        if registry.revision != self.revision || id.revision != self.revision {
            return ConsumeOutcome::Stale;
        }
        if !registry.allows(consumer, id.key.domain()) {
            return ConsumeOutcome::Unregistered;
        }
        self.record_consumed(registry, consumer, id, obligation)
    }
}

fn query_record<T>(record: Option<&FactRecord<T>>) -> FactStatus<&FactRecord<T>> {
    match record {
        Some(record) => match &record.status {
            FactStatus::Proven(_) => FactStatus::Proven(record),
            FactStatus::Defeated(terms) => FactStatus::Defeated(terms.clone()),
            FactStatus::Unknown => FactStatus::Unknown,
        },
        None => FactStatus::Unknown,
    }
}

fn query_status<T>(record: Option<&FactRecord<T>>) -> FactStatus<()> {
    match record {
        Some(record) => match &record.status {
            FactStatus::Proven(_) => FactStatus::Proven(()),
            FactStatus::Defeated(terms) => FactStatus::Defeated(terms.clone()),
            FactStatus::Unknown => FactStatus::Unknown,
        },
        None => FactStatus::Unknown,
    }
}

impl HirFactLayer {
    /// Deterministic line-oriented snapshot for evidence and tests. All maps
    /// are `BTreeMap`s; the final sort makes domain grouping order irrelevant.
    pub fn stable_lines(&self) -> Vec<String> {
        let mut lines = Vec::new();
        for record in self.aliases.values() {
            push_stable_line(&mut lines, record);
        }
        for record in self.ownership.values() {
            push_stable_line(&mut lines, record);
        }
        for record in self.ranges.values() {
            push_stable_line(&mut lines, record);
        }
        for record in self.effects.values() {
            push_stable_line(&mut lines, record);
        }
        for record in self.loops.values() {
            push_stable_line(&mut lines, record);
        }
        lines.sort();
        lines
    }
}

fn push_stable_line<T>(lines: &mut Vec<String>, record: &FactRecord<T>) {
    let status = match &record.status {
        FactStatus::Proven(_) => "proven".to_string(),
        FactStatus::Defeated(terms) => format!(
            "defeated:{}",
            terms
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(",")
        ),
        FactStatus::Unknown => "unknown".to_string(),
    };
    lines.push(format!("{} {}", record.id, status));
}

#[cfg(not(target_arch = "wasm32"))]
pub fn build_fact_layer(program: &HirProgram, context: FactContext) -> HirFactLayer {
    build_fact_layer_with_universe(program, context, None)
}

/// Build the revision-bound fact layer with the same resolved type universe
/// the backend emits against.  The universe is evidence only: when it is
/// absent (detached projections and untyped audits), the default seeded
/// primordial universe proves bootstrap types and leaves every user-defined
/// type conservative rather than guessing whether an operation lowered to a
/// runtime helper.
#[cfg(not(target_arch = "wasm32"))]
pub fn build_fact_layer_with_universe(
    program: &HirProgram,
    context: FactContext,
    universe: Option<&crate::type_universe::TypeUniverse>,
) -> HirFactLayer {
    let revision = revision_id(program, &context);
    let mut layer = HirFactLayer {
        revision,
        context: context.clone(),
        ..HirFactLayer::default()
    };
    let default_universe = universe
        .is_none()
        .then(crate::type_universe::TypeUniverse::new);
    build_value_and_effect_domains(program, &mut layer, universe.or(default_universe.as_ref()));
    build_loop_domain(program, &mut layer);
    layer
}

#[cfg(not(target_arch = "wasm32"))]
pub fn revision_id(program: &HirProgram, context: &FactContext) -> RevisionId {
    let mut hasher = blake3::Hasher::new();
    hasher.update(b"briev-hir-fact-layer-v1|");
    hasher.update(format!("{program:?}").as_bytes());
    hasher.update(b"|target=");
    hasher.update(context.target.as_deref().unwrap_or("").as_bytes());
    hasher.update(b"|config=");
    hasher.update(context.config.as_deref().unwrap_or("").as_bytes());
    hasher.update(b"|abi=");
    hasher.update(context.abi.as_deref().unwrap_or("").as_bytes());
    RevisionId(*hasher.finalize().as_bytes())
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct AffineSource {
    version: ValueVersion,
    offset: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ExprInfo {
    alias: AliasStatus,
    ownership: HirOwnershipClass,
    escaped: bool,
    range: Option<RangeFact>,
    /// When the expression is provably a value version plus a constant
    /// offset, carry that relation to the producing statement so the new
    /// version can record a difference constraint. Offsets are only attached
    /// after a checked, non-overflowing interval translation.
    affine: Option<AffineSource>,
}

impl ExprInfo {
    fn unknown() -> Self {
        Self {
            alias: AliasStatus::Unknown,
            ownership: HirOwnershipClass::Unknown,
            escaped: false,
            range: None,
            affine: None,
        }
    }

    fn fresh(range: Option<RangeFact>) -> Self {
        Self {
            alias: AliasStatus::Unique,
            ownership: HirOwnershipClass::Owned,
            escaped: false,
            range,
            affine: None,
        }
    }

    fn point_value(&self) -> Option<i64> {
        self.range.as_ref()?.point_value()
    }
}

// 2026-12-28: keep writes through formal pointers separate from
// assignments to the parameters themselves. Only value invalidation
// understands this distinction. Other consumers get an unknown write.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct CallEffects {
    summary: EffectSummary,
    through: BTreeSet<u32>,
}

impl CallEffects {
    fn requires_full_invalidation(&self, arity: usize) -> bool {
        self.summary.may_escape
            || !self.summary.unknown_effect_sites.is_empty()
            || self.summary.writes.contains(&MemoryAccess::Unknown)
            || self.through.iter().any(|&i| i as usize >= arity)
    }

    fn published(&self) -> EffectSummary {
        let mut summary = self.summary.clone();
        if !self.through.is_empty() {
            summary.writes.insert(MemoryAccess::Unknown);
        }
        summary
    }
}

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
struct ActualStorage {
    binding: MemoryAccess,
    pointee: Option<u32>,
}

#[derive(Debug)]
struct LocalEffect {
    through: BTreeSet<u32>,
    reads: BTreeSet<MemoryAccess>,
    writes: BTreeSet<MemoryAccess>,
    observable: bool,
    may_escape: bool,
    unknown_effect_sites: BTreeSet<NodeId>,
    // 2026-12-28: effects on parameters are relative to the declaring
    // callable. Preserve each distinct substitution, including self calls.
    callees: BTreeMap<DefId, BTreeSet<Vec<ActualStorage>>>,
}

impl Default for LocalEffect {
    fn default() -> Self {
        Self {
            through: BTreeSet::new(),
            reads: BTreeSet::new(),
            writes: BTreeSet::new(),
            observable: false,
            may_escape: false,
            unknown_effect_sites: BTreeSet::new(),
            callees: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Default)]
struct AnalysisState {
    scopes: Vec<BTreeMap<String, HirValueKey>>,
    current: BTreeMap<HirValueKey, u32>,
    next: BTreeMap<HirValueKey, u32>,
    escaped_versions: BTreeSet<ValueVersion>,
    // 2026-12-28: overwriting contents cannot recall an address. This
    // set spans all arms. Only a closed borrow proof can retire a root.
    exposed: BTreeSet<HirValueKey>,
    // 2026-12-28: effect pass only. A copy shares its formal's pointee,
    // never its binding. Any rebind defeats the whole summary, including
    // earlier uses reached again by a backedge.
    copied_formals: BTreeMap<HirValueKey, u32>,
    effect: LocalEffect,
}

impl AnalysisState {
    fn push_scope(&mut self) {
        self.scopes.push(BTreeMap::new());
    }

    fn pop_scope(&mut self) {
        self.scopes.pop();
    }

    fn bind(&mut self, name: &str, key: HirValueKey) {
        if let Some(scope) = self.scopes.last_mut() {
            scope.insert(name.to_string(), key);
        }
    }

    fn lookup(&self, name: &str) -> Option<HirValueKey> {
        self.scopes
            .iter()
            .rev()
            .find_map(|scope| scope.get(name).cloned())
    }

    fn allocate_generation(&mut self, key: &HirValueKey) -> u32 {
        let next = self.next.entry(key.clone()).or_insert(0);
        let generation = *next;
        *next += 1;
        self.current.insert(key.clone(), generation);
        generation
    }

    fn generation(&self, key: &HirValueKey) -> Option<u32> {
        self.current.get(key).copied()
    }
}

struct EffectSemantics<'a> {
    globals: &'a BTreeMap<String, NodeId>,
    callables_by_name: &'a BTreeMap<String, Vec<DefId>>,
    /// Atomic field identities come from declared type metadata, never from
    /// a built-in type name. Kept as (owner, field) pairs; an untyped
    /// receiver falls back to the field name and therefore over-defeats.
    atomic_fields: &'a BTreeSet<(String, String)>,
    /// Call spellings that the backend lowers without a direct user-call
    /// target: constructors, enum variants, foreign bindings, and opaque
    /// asm/bad functions.  A same-named top-level defn must not be mistaken
    /// for the actual callee.
    opaque_call_names: &'a BTreeSet<String>,
    /// Types whose `op Count`/`op At` surface can inline a user-defined
    /// method under `Index`/`Foreach`.  Their lowered reads/writes are not
    /// represented as HIR calls, so consumers must stay conservative.
    user_tier2_types: &'a BTreeSet<String>,
    universe: Option<&'a crate::type_universe::TypeUniverse>,
}

struct Analyzer<'a, 'b> {
    semantics: &'a EffectSemantics<'a>,
    layer: &'b mut HirFactLayer,
    callable: Option<DefId>,
    effects: Option<&'a BTreeMap<DefId, CallEffects>>,
    state: AnalysisState,
    body_projection: Option<BodyBindings>,
    discover_loop_headers: bool,
}

impl<'a, 'b> Analyzer<'a, 'b> {
    fn new(
        semantics: &'a EffectSemantics<'a>,
        layer: &'b mut HirFactLayer,
        callable: Option<DefId>,
        effects: Option<&'a BTreeMap<DefId, CallEffects>>,
    ) -> Self {
        Self {
            semantics,
            layer,
            callable,
            effects,
            state: AnalysisState::default(),
            body_projection: None,
            discover_loop_headers: effects.is_some(),
        }
    }

    fn provenance(&self, producer: &str, premises: Vec<FactPremise>) -> FactProvenance {
        FactProvenance {
            producer: producer.to_string(),
            premises,
            revision: self.layer.revision,
            target: self.layer.context.target.clone(),
            config: self.layer.context.config.clone(),
            abi: self.layer.context.abi.clone(),
        }
    }

    fn add_alias_record(
        &mut self,
        version: ValueVersion,
        status: AliasStatus,
        escaped: bool,
        producer: &str,
    ) {
        let key = FactKey::Alias {
            value: version.clone(),
        };
        let id = FactId::new(key.clone(), self.layer.revision);
        let provenance = self.provenance(producer, vec![FactPremise::Value(version)]);
        self.layer.aliases.insert(
            key,
            FactRecord {
                id,
                status: FactStatus::Proven(AliasFact { status, escaped }),
                provenance,
            },
        );
    }

    fn add_ownership_record(
        &mut self,
        version: ValueVersion,
        class: HirOwnershipClass,
        escaped: bool,
        producer: &str,
    ) {
        let key = FactKey::Ownership {
            value: version.clone(),
        };
        let id = FactId::new(key.clone(), self.layer.revision);
        let provenance = self.provenance(producer, vec![FactPremise::Value(version)]);
        self.layer.ownership.insert(
            key,
            FactRecord {
                id,
                status: FactStatus::Proven(OwnershipFact { class, escaped }),
                provenance,
            },
        );
    }

    fn add_range_record(&mut self, version: ValueVersion, fact: RangeFact, producer: &str) {
        let key = FactKey::Range {
            value: version.clone(),
        };
        let id = FactId::new(key.clone(), self.layer.revision);
        let provenance = self.provenance(producer, vec![FactPremise::Value(version)]);
        self.layer.ranges.insert(
            key,
            FactRecord {
                id,
                status: FactStatus::Proven(fact),
                provenance,
            },
        );
    }

    fn add_range_defeated(&mut self, version: ValueVersion, terms: BTreeSet<DefeatTerm>) {
        let key = FactKey::Range {
            value: version.clone(),
        };
        let id = FactId::new(key.clone(), self.layer.revision);
        let provenance = self.provenance("hir.range.join.v1", vec![FactPremise::Value(version)]);
        self.layer.ranges.insert(
            key,
            FactRecord {
                id,
                status: FactStatus::Defeated(terms),
                provenance,
            },
        );
    }

    fn add_value_generation(
        &mut self,
        key: HirValueKey,
        mut info: ExprInfo,
        producer: &str,
    ) -> ValueVersion {
        let generation = self.state.allocate_generation(&key);
        let version = ValueVersion {
            value: key.clone(),
            generation,
        };
        if self.state.exposed.contains(&key) {
            info = ExprInfo {
                escaped: true,
                ownership: HirOwnershipClass::Shared,
                ..ExprInfo::unknown()
            };
            self.add_range_defeated(
                version.clone(),
                BTreeSet::from([DefeatTerm::AddressEscape(key.clone())]),
            );
        }
        let escaped = info.escaped;
        if escaped {
            self.state.escaped_versions.insert(version.clone());
        }
        self.add_alias_record(version.clone(), info.alias, escaped, producer);
        self.add_ownership_record(version.clone(), info.ownership, escaped, producer);
        if let Some(affine) = info.affine.take() {
            let range = info.range.get_or_insert_with(RangeFact::unknown);
            // Keep only the immediate difference for the new version. Older
            // relations remain reachable through the source version's own
            // fact, so copying them into every generation would make a long
            // assignment chain quadratic without adding proof power.
            range.differences.clear();
            range.add_exact_difference(affine.version, affine.offset);
        }
        if let Some(range) = info.range.as_ref().filter(|range| !range.is_unknown()) {
            self.add_range_record(version.clone(), range.clone(), producer);
        }
        self.layer.value_versions.latest.insert(key, generation);
        version
    }

    fn current_version(&self, key: &HirValueKey) -> Option<ValueVersion> {
        self.state.generation(key).map(|generation| ValueVersion {
            value: key.clone(),
            generation,
        })
    }

    fn current_alias_status(&self, key: &HirValueKey) -> AliasStatus {
        let Some(version) = self.current_version(key) else {
            return AliasStatus::Unknown;
        };
        match self.layer.alias(&version) {
            FactStatus::Proven(record) => record
                .value()
                .map(|fact| fact.status.clone())
                .unwrap_or(AliasStatus::Unknown),
            _ => AliasStatus::Unknown,
        }
    }

    fn current_ownership(&self, key: &HirValueKey) -> HirOwnershipClass {
        let Some(version) = self.current_version(key) else {
            return HirOwnershipClass::Unknown;
        };
        match self.layer.ownership(&version) {
            FactStatus::Proven(record) => record
                .value()
                .map(|fact| fact.class)
                .unwrap_or(HirOwnershipClass::Unknown),
            _ => HirOwnershipClass::Unknown,
        }
    }

    fn current_escaped(&self, key: &HirValueKey) -> bool {
        let Some(version) = self.current_version(key) else {
            return false;
        };
        self.state.escaped_versions.contains(&version)
    }

    fn escape_value(&mut self, key: &HirValueKey) -> Option<ValueVersion> {
        let previous_ownership = self.current_ownership(key);
        self.state.effect.may_escape = true;
        let generation = self.state.allocate_generation(key);
        let version = ValueVersion {
            value: key.clone(),
            generation,
        };
        self.state.escaped_versions.insert(version.clone());
        let class = if previous_ownership == HirOwnershipClass::Owned {
            HirOwnershipClass::Shared
        } else {
            previous_ownership
        };
        // Address-of creates an alias even when the value was fresh; a
        // Unique claim cannot survive escape.
        self.add_alias_record(
            version.clone(),
            AliasStatus::Unknown,
            true,
            "hir.alias.escape.v1",
        );
        self.add_ownership_record(version.clone(), class, true, "hir.ownership.escape.v1");
        self.add_range_defeated(
            version.clone(),
            BTreeSet::from([DefeatTerm::AddressEscape(key.clone())]),
        );
        self.layer
            .value_versions
            .latest
            .insert(key.clone(), generation);
        Some(version)
    }

    fn invalidate_released_binding(&mut self, name: &str) {
        let Some(key) = self.state.lookup(name) else {
            return;
        };
        let generation = self.state.allocate_generation(&key);
        let version = ValueVersion {
            value: key.clone(),
            generation,
        };
        self.state.escaped_versions.insert(version.clone());
        self.add_alias_record(
            version.clone(),
            AliasStatus::Unknown,
            true,
            "hir.alias.release.v1",
        );
        self.add_ownership_record(
            version.clone(),
            HirOwnershipClass::Consumed,
            true,
            "hir.ownership.release.v1",
        );
        self.add_range_defeated(
            version,
            BTreeSet::from([DefeatTerm::WriteToValue(key.clone())]),
        );
        self.layer.value_versions.latest.insert(key, generation);
    }

    fn join_versions(
        &mut self,
        snapshot: BTreeMap<HirValueKey, u32>,
        changed: BTreeSet<HirValueKey>,
        loop_join: bool,
    ) {
        if changed.is_empty() {
            self.state.current = snapshot;
            return;
        }
        let escaped = self.escaped_join_keys(&snapshot, &changed);
        self.state.current = snapshot;
        for key in changed {
            let is_escaped = escaped.contains(&key);
            self.insert_join_generation(key, is_escaped, loop_join);
        }
    }

    fn escaped_join_keys(
        &self,
        snapshot: &BTreeMap<HirValueKey, u32>,
        changed: &BTreeSet<HirValueKey>,
    ) -> BTreeSet<HirValueKey> {
        changed
            .iter()
            .filter(|key| self.join_key_was_escaped(snapshot, key))
            .cloned()
            .collect()
    }

    fn join_key_was_escaped(
        &self,
        snapshot: &BTreeMap<HirValueKey, u32>,
        key: &HirValueKey,
    ) -> bool {
        let branch_escaped = self
            .current_version(key)
            .is_some_and(|version| self.state.escaped_versions.contains(&version));
        let snapshot_escaped = snapshot.get(key).is_some_and(|generation| {
            self.state.escaped_versions.contains(&ValueVersion {
                value: key.clone(),
                generation: *generation,
            })
        });
        self.state.exposed.contains(key) || branch_escaped || snapshot_escaped
    }

    fn insert_join_generation(&mut self, key: HirValueKey, is_escaped: bool, loop_join: bool) {
        let generation = self.state.allocate_generation(&key);
        let version = ValueVersion {
            value: key.clone(),
            generation,
        };
        let term = if loop_join {
            DefeatTerm::LoopJoin(key.clone())
        } else {
            DefeatTerm::BranchJoin(key.clone())
        };
        if is_escaped {
            self.state.escaped_versions.insert(version.clone());
        }
        self.add_alias_record(
            version.clone(),
            AliasStatus::Unknown,
            is_escaped,
            "hir.alias.join.v1",
        );
        self.add_ownership_record(
            version.clone(),
            if is_escaped {
                HirOwnershipClass::Shared
            } else {
                HirOwnershipClass::Unknown
            },
            is_escaped,
            "hir.ownership.join.v1",
        );
        self.add_range_defeated(version, BTreeSet::from([term]));
        self.layer.value_versions.latest.insert(key, generation);
    }

    fn changed_since(&self, snapshot: &BTreeMap<HirValueKey, u32>) -> BTreeSet<HirValueKey> {
        self.state
            .current
            .iter()
            .filter_map(|(key, generation)| {
                snapshot
                    .get(key)
                    .filter(|old| *old != generation)
                    .map(|_| key.clone())
            })
            .collect()
    }

    fn visit_branch_body(&mut self, body: impl FnOnce(&mut Self), loop_join: bool) {
        let snapshot = self.state.current.clone();
        self.state.push_scope();
        body(self);
        self.state.pop_scope();
        let changed = self.changed_since(&snapshot);
        self.join_versions(snapshot, changed, loop_join);
    }

    fn bind_local(&mut self, name: &str, key: HirValueKey) {
        if let Some(projection) = &mut self.body_projection {
            projection.bound_names.insert(name.to_owned());
        }
        self.state.bind(name, key);
    }

    fn bind_params(&mut self, callable: &HirCallable) {
        let contract_ranges = contract_param_intervals(callable);
        for (index, param) in callable.params.iter().enumerate() {
            let key = body_parameter(callable, index);
            if let Some(projection) = &mut self.body_projection {
                projection.record_owner(key.clone(), &param.ty);
            }
            self.bind_local(&param.name, key.clone());
            let generation = self.state.allocate_generation(&key);
            let version = ValueVersion {
                value: key.clone(),
                generation,
            };
            self.add_alias_record(
                version.clone(),
                AliasStatus::Unknown,
                false,
                "hir.alias.param.v1",
            );
            self.add_ownership_record(
                version.clone(),
                HirOwnershipClass::Unknown,
                false,
                "hir.ownership.param.v1",
            );
            if let Some(interval) = contract_ranges.get(&param.name) {
                self.add_range_record(
                    version,
                    RangeFact::from_interval(*interval),
                    "hir.range.contract.pre.v1",
                );
            }
            self.layer.value_versions.latest.insert(key, generation);
        }
    }

    fn visit_value_body(&mut self, callable: &HirCallable) {
        let retirements = borrow_retirements(callable);
        if retirements.is_empty() {
            return self.visit_stmts(&callable.body.statements);
        }
        for stmt in &callable.body.statements {
            self.visit_stmt(stmt);
            if let Some(roots) = retirements.get(&stmt.id) {
                self.retire_borrows(roots);
            }
        }
    }

    fn retire_borrows(&mut self, roots: &BTreeSet<HirValueKey>) {
        // Last use cannot resurrect a previously defeated version. Only a
        // subsequent assignment can establish a fresh value fact.
        for root in roots {
            self.state.exposed.remove(root);
        }
    }

    fn visit_stmts(&mut self, stmts: &[HirStmt]) {
        for stmt in stmts {
            self.visit_stmt(stmt);
        }
    }

    fn visit_callable_contract(&mut self, contract: Option<&super::program::HirContract>) {
        let Some(contract) = contract else {
            return;
        };
        self.visit_expr(&contract.pre);
        self.visit_expr(&contract.post);
        if let Some(watchdog) = &contract.watchdog {
            self.visit_expr(&watchdog.condition);
            if let Some(fallback) = &watchdog.fallback {
                self.visit_expr(fallback);
            }
        }
    }

    fn atomic_field_access(&self, receiver: &HirExpr, field: &str) -> bool {
        let owner = receiver.ty.as_ref().and_then(|ty| match ty {
            crate::ast::Type::Custom(name) | crate::ast::Type::Applied(name, _) => {
                Some(name.as_str())
            }
            _ => None,
        });
        match owner {
            Some(owner) => self
                .semantics
                .atomic_fields
                .contains(&(owner.to_string(), field.to_string())),
            None => self
                .semantics
                .atomic_fields
                .iter()
                .any(|(_, name)| name == field),
        }
    }

    fn mark_observable_unknown(&mut self, site: NodeId) {
        self.state.effect.observable = true;
        self.state.effect.unknown_effect_sites.insert(site);
    }

    fn project_let_owner(&mut self, stmt: &HirStmt) {
        let Some(projection) = &mut self.body_projection else {
            return;
        };
        let HirStmtKind::Let {
            ty, names, expr, ..
        } = &stmt.kind
        else {
            return;
        };
        if names.len() > 1 {
            return;
        }
        let key = HirValueKey::Let {
            statement: stmt.id,
            binding: 0,
        };
        if let Some(ty) = ty {
            projection.record_owner(key, ty);
            return;
        }
        // 2026-12-29: the initializer use still names the outer declaration
        // after rebinding. Retire when every let has a checked HIR signature.
        if let Some(source) = expr
            .as_ref()
            .and_then(|e| self.layer.value_versions.expression_uses.get(&e.id))
            && let Some(params) = projection.functions.get(&source.value)
        {
            projection.functions.insert(key, params.clone());
        }
    }

    fn visit_stmt(&mut self, stmt: &HirStmt) {
        if let Some(projection) = &mut self.body_projection {
            projection.opaque |= matches!(
                stmt.kind,
                HirStmtKind::Other(_)
                    | HirStmtKind::InlineDefn(_)
                    | HirStmtKind::InlineAsm { .. }
                    | HirStmtKind::Rollback(_)
                    | HirStmtKind::FreeHint(_)
                    | HirStmtKind::KeepHint(_)
            );
        }
        match &stmt.kind {
            HirStmtKind::Let {
                name,
                names,
                expr,
                modifiers,
                ..
            } => {
                if modifiers
                    .iter()
                    .any(|m| matches!(m.name.as_str(), "vol" | "atomic"))
                {
                    self.mark_observable_unknown(stmt.id);
                }
                self.visit_let_stmt(stmt.id, name, names, expr.as_ref());
                self.project_let_owner(stmt);
            }
            HirStmtKind::Assign(lhs, rhs) => self.visit_assign_stmt(lhs, rhs),
            HirStmtKind::ArrowAssign { target, value, .. } => {
                self.visit_arrow_assign(target.as_ref(), value);
            }
            HirStmtKind::Term(expr) => self.visit_optional_expr(expr.as_ref()),
            HirStmtKind::Tail(expr)
            | HirStmtKind::Check(expr)
            | HirStmtKind::Expression(expr)
            | HirStmtKind::Gate(expr) => {
                self.visit_expr(expr);
            }
            HirStmtKind::Wait(expr) => {
                self.visit_expr(expr);
                self.mark_observable_unknown(stmt.id);
            }
            HirStmtKind::Guarded(condition, body) => {
                self.visit_guarded_stmt(condition, body);
            }
            HirStmtKind::Block(body) | HirStmtKind::SyncBlock(body) => {
                self.visit_scoped_stmts(body);
            }
            HirStmtKind::Mutex(body) => {
                self.mark_observable_unknown(stmt.id);
                self.visit_branch_body(|analyzer| analyzer.visit_stmts(body), false);
            }
            HirStmtKind::Defer(body) => {
                self.visit_branch_body(|analyzer| analyzer.visit_stmts(body), false);
            }
            HirStmtKind::Foreach {
                item, list, body, ..
            } => self.visit_foreach_stmt(stmt.id, item, list, body),
            HirStmtKind::Match { expr, arms } => self.visit_match_stmt(expr, arms),
            HirStmtKind::EndProgram(expr) => {
                self.visit_optional_expr(expr.as_ref());
                self.state.effect.observable = true;
            }
            HirStmtKind::Trap
            | HirStmtKind::Halt
            | HirStmtKind::KeepHint(_)
            | HirStmtKind::MetadataAssignment(_, _) => {
                self.state.effect.observable = true;
            }
            HirStmtKind::Rollback(_) | HirStmtKind::Yield | HirStmtKind::FreeHint(_) => {
                // Scheduler/allocator boundaries: no straight-line state fact
                // survives them.
                self.mark_observable_unknown(stmt.id);
            }
            HirStmtKind::ReleaseOwned { name, .. } => {
                self.mark_observable_unknown(stmt.id);
                self.invalidate_released_binding(name);
            }
            HirStmtKind::Break => {}
            HirStmtKind::LetInsert { name, expr, .. } => {
                self.visit_insert_stmt(stmt.id, name, expr, "hir.value.letinsert.v1");
            }
            HirStmtKind::TempTransfer { name, expr, .. } => {
                // The trailing releases are emitted frees.
                self.mark_observable_unknown(stmt.id);
                self.visit_insert_stmt(stmt.id, name, expr, "hir.value.temptransfer.v1");
            }
            HirStmtKind::Open(instance, value) => self.visit_open_stmt(instance, value),
            HirStmtKind::TrgBinding { instance, .. } => {
                self.visit_expr(instance);
                self.mark_observable_unknown(stmt.id);
            }
            HirStmtKind::InlineAsm { .. } => self.mark_observable_unknown(stmt.id),
            HirStmtKind::InlineDefn(_) | HirStmtKind::Other(_) => {
                self.state.effect.unknown_effect_sites.insert(stmt.id);
            }
        }
    }

    fn visit_optional_expr(&mut self, expr: Option<&HirExpr>) {
        if let Some(expr) = expr {
            self.visit_expr(expr);
        }
    }

    fn visit_let_stmt(
        &mut self,
        statement: NodeId,
        name: &str,
        names: &[String],
        expr: Option<&HirExpr>,
    ) {
        let info = expr
            .map(|expr| self.visit_expr(expr))
            .unwrap_or_else(ExprInfo::unknown);
        let count = if names.is_empty() { 1 } else { names.len() };
        if count == 1 && self.effects.is_none() {
            if let Some(index) = expr.and_then(|e| self.pointer_formal(e)) {
                self.state.copied_formals.insert(
                    HirValueKey::Let {
                        statement,
                        binding: 0,
                    },
                    index,
                );
            }
        }
        for binding in 0..count {
            let key = HirValueKey::Let {
                statement,
                binding: binding as u32,
            };
            let bound = if count == 1 {
                info.clone()
            } else {
                ExprInfo::unknown()
            };
            self.add_value_generation(key.clone(), bound, "hir.value.let.v1");
            let bound_name = names.get(binding).map(String::as_str).unwrap_or(name);
            self.bind_local(bound_name, key);
        }
    }

    fn visit_assign_stmt(&mut self, lhs: &HirExpr, rhs: &HirExpr) {
        self.visit_lvalue_reads(lhs);
        let info = self.visit_expr(rhs);
        self.assign_to(lhs, info);
    }

    fn visit_arrow_assign(&mut self, target: Option<&HirExpr>, value: &HirExpr) {
        let info = self.visit_expr(value);
        // `<-`/`~<-` can lower to a collection operator method (`op InsertAt`,
        // `op ExtractFrom`) whose body is not a HIR call edge.
        self.state.effect.unknown_effect_sites.insert(value.id);
        if let Some(target) = target {
            self.visit_lvalue_reads(target);
            self.assign_to(target, info);
        }
    }

    fn visit_guarded_stmt(&mut self, condition: &HirExpr, body: &[HirStmt]) {
        self.visit_expr(condition);
        self.visit_branch_body(|analyzer| analyzer.visit_stmts(body), false);
    }

    fn visit_scoped_stmts(&mut self, body: &[HirStmt]) {
        self.state.push_scope();
        self.visit_stmts(body);
        self.state.pop_scope();
    }

    fn visit_foreach_stmt(
        &mut self,
        statement: NodeId,
        item: &str,
        list: &HirExpr,
        body: &[HirStmt],
    ) {
        self.visit_expr(list);
        let is_range = matches!(list.kind, HirExprKind::Range { .. });
        let lowered_ops = !is_range
            && (type_may_be_protocol(self.semantics.universe, list.ty.as_ref(), "String")
                || list.ty.is_none()
                || list
                    .ty
                    .as_ref()
                    .and_then(nominal_type_name)
                    .is_some_and(|name| self.semantics.user_tier2_types.contains(name)));
        if lowered_ops {
            self.state.effect.unknown_effect_sites.insert(statement);
        }
        let snapshot = self.state.current.clone();
        let header_escapes = self.qualify_foreach_header(statement, item, body);
        self.visit_foreach_body(statement, item, body);
        let changed = self.changed_since(&snapshot);
        let mut escaped = self.escaped_join_keys(&snapshot, &changed);
        escaped.extend(header_escapes);
        self.state.current = snapshot;
        // The exit joins the zero-trip preheader with the loop body's writes.
        for key in changed {
            let is_escaped = escaped.contains(&key);
            self.insert_join_generation(key, is_escaped, true);
        }
    }

    /// The published body use must cover the first iteration and the
    /// backedge. Discover version changes with the same scoped transfers,
    /// but leave the discovery's first-iteration records in its own layer.
    /// No recursive discovery is needed to find writes inside nested loops.
    fn qualify_foreach_header(
        &mut self,
        statement: NodeId,
        item: &str,
        body: &[HirStmt],
    ) -> BTreeSet<HirValueKey> {
        let Some(effects) = self.effects else {
            return BTreeSet::new();
        };
        if !self.discover_loop_headers || self.state.current.is_empty() {
            return BTreeSet::new();
        }
        let mut scratch = HirFactLayer {
            revision: self.layer.revision,
            context: self.layer.context.clone(),
            ..HirFactLayer::default()
        };
        let mut probe = Analyzer::new(self.semantics, &mut scratch, self.callable, Some(effects));
        probe.state.scopes.clone_from(&self.state.scopes);
        probe.state.current.clone_from(&self.state.current);
        probe.state.next.clone_from(&self.state.next);
        probe
            .state
            .escaped_versions
            .clone_from(&self.state.escaped_versions);
        probe.state.exposed.clone_from(&self.state.exposed);
        probe.discover_loop_headers = false;
        probe.visit_foreach_body(statement, item, body);
        let changed = probe.changed_since(&self.state.current);
        self.state.exposed.extend(probe.state.exposed);
        let mut escaped = self.escaped_join_keys(&self.state.current, &changed);
        // Keep exposure on any path even when a later assignment has
        // replaced the escaped generation at the end of the scratch walk.
        escaped.extend(
            probe
                .state
                .escaped_versions
                .difference(&self.state.escaped_versions)
                .filter(|version| changed.contains(&version.value))
                .map(|version| version.value.clone()),
        );
        for key in changed {
            let is_escaped = escaped.contains(&key);
            self.insert_join_generation(key, is_escaped, true);
        }
        escaped
    }

    fn visit_foreach_body(&mut self, statement: NodeId, item: &str, body: &[HirStmt]) {
        self.state.push_scope();
        let key = HirValueKey::ForeachItem { statement };
        self.bind_local(item, key.clone());
        let generation = self.state.allocate_generation(&key);
        let version = ValueVersion {
            value: key,
            generation,
        };
        self.add_alias_record(
            version.clone(),
            AliasStatus::Unknown,
            false,
            "hir.alias.foreach.v1",
        );
        self.add_ownership_record(
            version,
            HirOwnershipClass::Unknown,
            false,
            "hir.ownership.foreach.v1",
        );
        self.visit_stmts(body);
        self.state.pop_scope();
    }

    fn visit_match_stmt(&mut self, expr: &HirExpr, arms: &[super::stmt::HirStmtMatchArm]) {
        self.visit_expr(expr);
        let arm_refs: Vec<(&[HirPattern], &[HirStmt])> = arms
            .iter()
            .map(|arm| (arm.patterns.as_slice(), arm.body.as_slice()))
            .collect();
        self.visit_match_arms(&arm_refs);
    }

    fn visit_insert_stmt(&mut self, statement: NodeId, name: &str, expr: &HirExpr, producer: &str) {
        let info = self.visit_expr(expr);
        let key = HirValueKey::Let {
            statement,
            binding: 0,
        };
        self.add_value_generation(key.clone(), info, producer);
        self.bind_local(name, key);
    }

    fn visit_open_stmt(&mut self, instance: &HirExpr, value: &HirExpr) {
        self.visit_expr(instance);
        self.visit_expr(value);
        self.mark_observable_unknown(instance.id);
    }

    fn visit_match_arms(&mut self, arms: &[(&[HirPattern], &[HirStmt])]) {
        let base = self.state.current.clone();
        let mut changed = BTreeSet::new();
        for (patterns, body) in arms {
            self.state.current = base.clone();
            self.state.push_scope();
            self.bind_patterns(patterns);
            self.visit_stmts(body);
            self.state.pop_scope();
            changed.extend(self.changed_since(&base));
            self.state.current.retain(|key, _| base.contains_key(key));
        }
        self.join_versions(base, changed, false);
    }

    fn visit_bounds(&mut self, pattern: &HirPattern) {
        use HirPatternKind as K;
        match &pattern.kind {
            K::Range(lo, hi) | K::RangeInclusive(lo, hi) => {
                self.visit_expr(lo);
                self.visit_expr(hi);
            }
            K::EnumVariant(_, ps) | K::Multi(ps) | K::Tuple(ps) => {
                for p in ps {
                    self.visit_bounds(p);
                }
            }
            _ => {}
        }
    }

    fn bind_patterns(&mut self, patterns: &[HirPattern]) {
        for p in patterns {
            self.visit_bounds(p);
        }
        for pattern in patterns {
            self.bind_pattern(pattern);
        }
    }

    fn bind_pattern(&mut self, pattern: &HirPattern) {
        match &pattern.kind {
            HirPatternKind::Binding(name) | HirPatternKind::TypedBinding(name, _) => {
                let key = HirValueKey::PatternBinding {
                    pattern: pattern.id,
                    binding: 0,
                };
                self.bind_local(name, key.clone());
                let generation = self.state.allocate_generation(&key);
                let version = ValueVersion {
                    value: key.clone(),
                    generation,
                };
                self.add_alias_record(
                    version.clone(),
                    AliasStatus::Unknown,
                    false,
                    "hir.alias.pattern.v1",
                );
                self.add_ownership_record(
                    version,
                    HirOwnershipClass::Unknown,
                    false,
                    "hir.ownership.pattern.v1",
                );
            }
            HirPatternKind::EnumVariant(_, patterns)
            | HirPatternKind::Tuple(patterns)
            | HirPatternKind::Multi(patterns) => {
                for pattern in patterns {
                    self.bind_pattern(pattern);
                }
            }
            HirPatternKind::Wildcard
            | HirPatternKind::Literal(_)
            | HirPatternKind::Range(_, _)
            | HirPatternKind::RangeInclusive(_, _) => {}
        }
    }

    fn visit_lvalue_reads(&mut self, expr: &HirExpr) {
        match &expr.kind {
            HirExprKind::Identifier(_) => {}
            HirExprKind::Field { receiver, .. } => {
                self.visit_expr(receiver);
            }
            HirExprKind::Index(base, index) => {
                self.visit_expr(base);
                self.visit_expr(index);
            }
            HirExprKind::Deref(inner) => {
                self.visit_expr(inner);
            }
            _ => {
                self.visit_expr(expr);
            }
        };
    }

    fn assign_to(&mut self, lhs: &HirExpr, info: ExprInfo) {
        // 2026-12-29: keep the place occurrence through lexical resolution,
        // including writes nested in expression blocks. Resolve aliases later.
        if let Some(projection) = &mut self.body_projection {
            projection.write_targets.insert(lhs.id);
        }
        let HirExprKind::Identifier(name) = &lhs.kind else {
            self.record_composite_assignment(lhs);
            return;
        };
        if let Some(key) = self.state.lookup(name) {
            if self.state.copied_formals.contains_key(&key) {
                self.state.effect.writes.insert(MemoryAccess::Unknown);
            }
            if let Some(version) = self.current_version(&key) {
                self.layer
                    .value_versions
                    .expression_uses
                    .insert(lhs.id, version);
            }
            match &key {
                HirValueKey::Global { declaration } => {
                    self.state.effect.writes.insert(MemoryAccess::Global {
                        declaration: *declaration,
                    });
                    self.state.effect.observable = true;
                }
                HirValueKey::Param { callable, index } => {
                    self.state.effect.writes.insert(MemoryAccess::Param {
                        callable: *callable,
                        index: *index,
                    });
                    self.state.effect.observable = true;
                    self.add_value_generation(key, info, "hir.value.assign.v1");
                }
                _ => {
                    self.add_value_generation(key, info, "hir.value.assign.v1");
                }
            }
            return;
        }
        if let Some(declaration) = self.semantics.globals.get(name).copied() {
            self.record_global_use(lhs.id, declaration);
            self.state
                .effect
                .writes
                .insert(MemoryAccess::Global { declaration });
            self.state.effect.observable = true;
            return;
        }
        self.state.effect.writes.insert(MemoryAccess::Unknown);
        self.state.effect.observable = true;
    }

    // 2026-12-28: globals share a declaration identity across callables.
    // Generation zero is an identity only. Effects govern mutation.
    fn record_global_use(&mut self, node: NodeId, declaration: NodeId) {
        self.layer.value_versions.expression_uses.insert(
            node,
            ValueVersion {
                value: HirValueKey::Global { declaration },
                generation: 0,
            },
        );
    }

    fn formal_pointee(&self, lhs: &HirExpr) -> Option<u32> {
        let base = match &lhs.kind {
            HirExprKind::Deref(base) | HirExprKind::Index(base, _) => base,
            _ => return None,
        };
        self.pointer_formal(base)
    }

    fn pointer_formal(&self, base: &HirExpr) -> Option<u32> {
        if !matches!(base.ty, Some(crate::ast::Type::Ptr(_))) {
            return None;
        }
        let HirExprKind::Identifier(name) = &base.kind else {
            return None;
        };
        match self.state.lookup(name)? {
            HirValueKey::Param { index, .. } => Some(index),
            key => self.state.copied_formals.get(&key).copied(),
        }
    }

    fn record_composite_assignment(&mut self, lhs: &HirExpr) {
        if let Some(index) = self.formal_pointee(lhs) {
            self.state.effect.through.insert(index);
            self.state.effect.observable = true;
            return;
        }
        if let Some(declaration) = self.global_root_declaration(lhs) {
            self.state
                .effect
                .writes
                .insert(MemoryAccess::Global { declaration });
            self.state.effect.observable = true;
            return;
        }
        self.state.effect.writes.insert(MemoryAccess::Unknown);
        self.state.effect.observable = true;
    }

    /// A field/index write whose storage root is a state global is a known
    /// write to that global. Pointer dereferences and local/parameter storage
    /// stay unresolved and therefore remain `MemoryAccess::Unknown`.
    fn global_root_declaration(&self, expr: &HirExpr) -> Option<NodeId> {
        self.lookup_global_declaration(Self::storage_root(expr)?)
    }

    fn storage_root(expr: &HirExpr) -> Option<&str> {
        match &expr.kind {
            HirExprKind::Identifier(name) => Some(name),
            HirExprKind::Index(base, _) | HirExprKind::Field { receiver: base, .. }
                if !Self::indirect_base(base) =>
            {
                Self::storage_root(base)
            }
            _ => None,
        }
    }

    fn lookup_global_declaration(&self, name: &str) -> Option<NodeId> {
        if let Some(key) = self.state.lookup(name) {
            return match key {
                HirValueKey::Global { declaration } => Some(declaration),
                _ => None,
            };
        }
        self.semantics.globals.get(name).copied()
    }

    fn visit_expr(&mut self, expr: &HirExpr) -> ExprInfo {
        match &expr.kind {
            HirExprKind::Literal(literal) => {
                if matches!(literal, HirLiteral::BeginProgram) {
                    // Reads the reactor's per-node begin flag global, which is
                    // outside the function's parameter arguments. It is a read,
                    // not an unknown write: loop-bound safety must not lose the
                    // counted loop merely because the node has a beginprogram
                    // precondition.
                    self.state.effect.reads.insert(MemoryAccess::Unknown);
                }
                let mut info = literal_info(literal);
                if !self.is_integer_type(expr.ty.as_ref()) {
                    info.range = None;
                }
                info
            }
            HirExprKind::Identifier(name) => {
                let mut info = self.visit_identifier(expr.id, name);
                if !self.is_integer_type(expr.ty.as_ref()) {
                    info.range = None;
                    info.affine = None;
                }
                info
            }
            HirExprKind::Call { callee, args, .. } => self.visit_call_expr(expr.id, callee, args),
            HirExprKind::Binary { op, left, right } => self.visit_binary_expr(*op, left, right),
            HirExprKind::Unary { op, inner } => self.visit_unary_expr(*op, inner),
            HirExprKind::Field { receiver, name } => self.visit_field_expr(expr.id, receiver, name),
            HirExprKind::Cast { inner, via, .. } => self.visit_cast_expr(expr.id, inner, via),
            HirExprKind::Reflect { receiver, name, .. } => {
                self.visit_reflect_expr(expr.id, receiver, name)
            }
            HirExprKind::Deref(receiver) => self.visit_deref(receiver),
            HirExprKind::IsType {
                inner: receiver, ..
            } => {
                self.visit_expr(receiver);
                ExprInfo::unknown()
            }
            HirExprKind::MethodCall { receiver, args, .. } => {
                self.visit_method_call(expr.id, receiver, args)
            }
            HirExprKind::Index(base, index) => self.visit_index_expr(expr.id, base, index),
            HirExprKind::Wildcard | HirExprKind::UnitLiteral { .. } => ExprInfo::unknown(),
            HirExprKind::Slice {
                array,
                start,
                end,
                stride,
            } => self.visit_slice_expr(
                expr.id,
                array,
                [start.as_deref(), end.as_deref(), stride.as_deref()],
            ),
            HirExprKind::Range { start, end, .. } => {
                self.visit_expr(start);
                self.visit_expr(end);
                ExprInfo::unknown()
            }
            HirExprKind::Spawn { args, .. } => self.visit_spawn_expr(expr.id, args),
            HirExprKind::If {
                condition,
                then_branch,
                else_branch,
            } => self.visit_if_expr(condition, then_branch, else_branch.as_deref()),
            HirExprKind::Lambda { .. } | HirExprKind::Other(_) => self.visit_opaque_expr(expr.id),
            HirExprKind::AddrOf(inner) => self.visit_addr_of_expr(inner),
            HirExprKind::Consume(inner) => self.visit_consume_expr(inner, false),
            HirExprKind::Await(inner) => {
                let info = self.visit_consume_expr(inner, true);
                self.state.effect.unknown_effect_sites.insert(expr.id);
                info
            }
            HirExprKind::Tuple(items) | HirExprKind::List(items) => {
                self.visit_sequence_alloc_expr(expr.id, items)
            }
            HirExprKind::PluginIntercept { args, .. } => {
                self.visit_unknown_call_expr(expr.id, args)
            }
            HirExprKind::StructLiteral { fields, specs, .. } => {
                self.visit_struct_literal_expr(expr.id, fields, specs)
            }
            HirExprKind::Match { scrutinee, arms } => self.visit_match_expr(scrutinee, arms),
            HirExprKind::Block(stmts) => {
                self.state.push_scope();
                self.visit_stmts(stmts);
                self.state.pop_scope();
                ExprInfo::unknown()
            }
            HirExprKind::Within(left, right) => {
                self.visit_expr(left);
                self.visit_expr(right);
                ExprInfo::unknown()
            }
            HirExprKind::Exists(_) | HirExprKind::FormattingAnnotation(_) => ExprInfo::unknown(),
        }
    }

    fn visit_field_expr(&mut self, expr_id: NodeId, receiver: &HirExpr, name: &str) -> ExprInfo {
        if Self::indirect_base(receiver) {
            self.state.effect.reads.insert(MemoryAccess::Unknown);
        }
        if self.atomic_field_access(receiver, name) {
            self.mark_observable_unknown(expr_id);
        }
        // A field on an untyped receiver (for example an MMIO device name
        // that is not a HIR value binding) can lower to a volatile hardware
        // access; never claim it as an ordinary struct load.
        if receiver.ty.is_none() {
            self.state.effect.unknown_effect_sites.insert(expr_id);
        }
        self.visit_expr(receiver);
        ExprInfo::unknown()
    }

    fn visit_cast_expr(
        &mut self,
        expr_id: NodeId,
        inner: &HirExpr,
        via: &Option<Vec<crate::casting::graph::CastStep>>,
    ) -> ExprInfo {
        self.visit_expr(inner);
        if cast_may_call(via) {
            self.state.effect.unknown_effect_sites.insert(expr_id);
        }
        ExprInfo::unknown()
    }

    fn visit_reflect_expr(&mut self, expr_id: NodeId, receiver: &HirExpr, name: &str) -> ExprInfo {
        if name == "Ptr" {
            return self.visit_addr_of_expr(receiver);
        }
        self.visit_expr(receiver);
        let compile_time_only = matches!(
            name,
            "Size" | "Bytes" | "Alignment" | "StorageClass" | "Length" | "Type" | "Element"
        );
        if !compile_time_only {
            // `::Available` / `::Ready` call runtime probe helpers and any
            // future target is not proven side-effect-free here.
            self.mark_observable_unknown(expr_id);
        }
        ExprInfo::unknown()
    }

    fn visit_deref(&mut self, receiver: &HirExpr) -> ExprInfo {
        self.visit_expr(receiver);
        // 2026-12-28: the binding identifies the address. Retain the
        // separate read until a proof identifies the memory behind it.
        self.state.effect.reads.insert(MemoryAccess::Unknown);
        ExprInfo::unknown()
    }

    fn indirect_base(base: &HirExpr) -> bool {
        use crate::ast::Type;
        matches!(
            base.ty.as_ref(),
            None | Some(Type::Ptr(_) | Type::PtrConst(_))
        )
    }

    fn visit_index_expr(&mut self, expr_id: NodeId, base: &HirExpr, index: &HirExpr) -> ExprInfo {
        self.visit_expr(base);
        self.visit_expr(index);
        if Self::indirect_base(base) {
            self.state.effect.reads.insert(MemoryAccess::Unknown);
        }
        // A Tier-2 collection index inlines its user `op At` body. The body
        // is not a HIR call edge, so an untyped receiver or a user-operator
        // collection defeats the summary.
        let unknown_tier2 = base.ty.is_none()
            || base
                .ty
                .as_ref()
                .and_then(nominal_type_name)
                .is_some_and(|name| self.semantics.user_tier2_types.contains(name));
        if unknown_tier2 {
            self.state.effect.unknown_effect_sites.insert(expr_id);
        }
        ExprInfo::unknown()
    }

    fn visit_slice_expr(
        &mut self,
        expr_id: NodeId,
        array: &HirExpr,
        parts: [Option<&HirExpr>; 3],
    ) -> ExprInfo {
        self.visit_expr(array);
        for part in parts.into_iter().flatten() {
            self.visit_expr(part);
        }
        // Slicing a String or dynamic collection lowers to a runtime
        // gather/allocate helper, not a pure register transform.
        self.state.effect.unknown_effect_sites.insert(expr_id);
        ExprInfo::unknown()
    }

    fn visit_sequence_alloc_expr(&mut self, expr_id: NodeId, items: &[HirExpr]) -> ExprInfo {
        // Tuple/list materialization can allocate heap storage or write
        // through a hidden sret destination; it is not a pure register tuple
        // in the emitted ABI.
        let info = self.visit_sequence_expr(items);
        self.state.effect.unknown_effect_sites.insert(expr_id);
        info
    }

    fn visit_struct_literal_expr(
        &mut self,
        expr_id: NodeId,
        fields: &[(String, HirExpr)],
        specs: &[(String, HirExpr)],
    ) -> ExprInfo {
        for (_, value) in fields.iter().chain(specs.iter()) {
            self.visit_expr(value);
        }
        self.state.effect.unknown_effect_sites.insert(expr_id);
        ExprInfo::fresh(None)
    }

    fn visit_identifier(&mut self, node: NodeId, name: &str) -> ExprInfo {
        if let Some(key) = self.state.lookup(name) {
            if let Some(version) = self.current_version(&key) {
                self.layer
                    .value_versions
                    .expression_uses
                    .insert(node, version.clone());
                let escaped = self.current_escaped(&key);
                let range = match self.layer.range(&version) {
                    FactStatus::Proven(record) => record.value().cloned(),
                    _ => None,
                };
                self.record_read(&key);
                return ExprInfo {
                    // Reading an identifier may copy or share storage; only a
                    // fresh producer is allowed to claim Unique.
                    alias: AliasStatus::MayAlias(BTreeSet::from([version.clone()])),
                    ownership: HirOwnershipClass::Unknown,
                    escaped,
                    range,
                    affine: Some(AffineSource { version, offset: 0 }),
                };
            }
        }
        if let Some(declaration) = self.semantics.globals.get(name).copied() {
            self.record_global_use(node, declaration);
            self.state
                .effect
                .reads
                .insert(MemoryAccess::Global { declaration });
        }
        ExprInfo::unknown()
    }

    fn visit_call_expr(&mut self, node: NodeId, callee: &str, args: &[HirExpr]) -> ExprInfo {
        for arg in args {
            self.visit_expr(arg);
        }
        self.resolve_call(node, callee, args);
        match self.layer.calls.get(&node).copied() {
            Some(CallTarget::Unknown) => self.escape_arguments(args),
            Some(CallTarget::Callable(target)) => self.apply_callee_effects(target, args),
            None => {}
        }
        ExprInfo::unknown()
    }

    fn apply_callee_effects(&mut self, callee: DefId, args: &[HirExpr]) {
        let Some(effects) = self.effects.and_then(|effects| effects.get(&callee)) else {
            return;
        };
        if effects.requires_full_invalidation(args.len()) {
            self.escape_arguments(args);
            return;
        }
        for (index, arg) in args.iter().enumerate() {
            let index = index as u32;
            let written = effects.summary.writes.contains(&MemoryAccess::Param {
                callable: callee,
                index,
            });
            // A relative store preserves only independently tracked scalar
            // values. Pointer and aggregate actuals may alias each other.
            let indirect = !effects.through.is_empty()
                && (effects.through.contains(&index)
                    || type_is_protocol(self.semantics.universe, arg.ty.as_ref(), "Int")
                        != Some(true));
            if written || indirect {
                self.escape_argument(arg);
            }
        }
    }

    fn escape_argument(&mut self, arg: &HirExpr) {
        let HirExprKind::Identifier(name) = &arg.kind else {
            return;
        };
        if let Some(key) = self.state.lookup(name) {
            self.escape_value(&key);
        }
    }

    fn escape_arguments(&mut self, args: &[HirExpr]) {
        for arg in args {
            self.escape_argument(arg);
        }
    }

    fn visit_binary_expr(&mut self, op: BinaryOpKind, left: &HirExpr, right: &HirExpr) -> ExprInfo {
        let left_info = self.visit_expr(left);
        let right_info = self.visit_expr(right);
        if binary_may_call(
            op,
            left.ty.as_ref(),
            right.ty.as_ref(),
            self.semantics.universe,
        ) {
            // String concat/equality/bitwise ops and unresolved generic
            // arithmetic lower to runtime helpers (allocation or calls) that
            // are not HIR call edges.
            self.state.effect.unknown_effect_sites.insert(left.id);
        }
        let (range, affine) =
            if self.is_integer_type(left.ty.as_ref()) && self.is_integer_type(right.ty.as_ref()) {
                arithmetic_range_and_affine(op, &left_info, &right_info)
            } else {
                (None, None)
            };
        ExprInfo {
            range,
            affine,
            ..ExprInfo::unknown()
        }
    }

    fn is_integer_type(&self, ty: Option<&crate::ast::Type>) -> bool {
        let Some(ty) = ty else {
            return true;
        };
        let Some(universe) = self.semantics.universe else {
            return true;
        };
        matches!(
            crate::type_universe::protocol_category(universe, ty).as_deref(),
            Some("Int")
        )
    }

    fn visit_unary_expr(&mut self, op: UnaryOpKind, inner: &HirExpr) -> ExprInfo {
        let inner_info = self.visit_expr(inner);
        if matches!(op, UnaryOpKind::BitNot)
            && type_may_be_protocol(self.semantics.universe, inner.ty.as_ref(), "String")
        {
            self.state.effect.unknown_effect_sites.insert(inner.id);
        }
        let range = match op {
            UnaryOpKind::Neg if self.is_integer_type(inner.ty.as_ref()) => inner_info
                .range
                .as_ref()
                .map(RangeFact::neg)
                .filter(|range| !range.is_unknown()),
            _ => None,
        };
        ExprInfo {
            range,
            ..ExprInfo::unknown()
        }
    }

    fn visit_method_call(
        &mut self,
        node: NodeId,
        receiver: &HirExpr,
        args: &[HirExpr],
    ) -> ExprInfo {
        self.visit_expr(receiver);
        for arg in args {
            self.visit_expr(arg);
        }
        self.layer.calls.insert(node, CallTarget::Unknown);
        self.state.effect.unknown_effect_sites.insert(node);
        self.state.effect.writes.insert(MemoryAccess::Unknown);
        if let HirExprKind::Identifier(name) = &receiver.kind {
            if let Some(key) = self.state.lookup(name) {
                self.escape_value(&key);
            }
        }
        self.escape_arguments(args);
        ExprInfo::unknown()
    }

    fn visit_spawn_expr(&mut self, node: NodeId, args: &[HirExpr]) -> ExprInfo {
        for arg in args {
            self.visit_expr(arg);
        }
        self.layer.calls.insert(node, CallTarget::Unknown);
        self.state.effect.unknown_effect_sites.insert(node);
        self.state.effect.writes.insert(MemoryAccess::Unknown);
        self.state.effect.observable = true;
        self.escape_arguments(args);
        ExprInfo::unknown()
    }

    fn visit_if_expr(
        &mut self,
        condition: &HirExpr,
        then_branch: &HirExpr,
        else_branch: Option<&HirExpr>,
    ) -> ExprInfo {
        self.visit_expr(condition);
        let snapshot = self.state.current.clone();
        let mut changed = self.visit_expression_branch(then_branch, &snapshot);
        if let Some(else_branch) = else_branch {
            changed.extend(self.visit_expression_branch(else_branch, &snapshot));
        }
        self.join_versions(snapshot, changed, false);
        ExprInfo::unknown()
    }

    fn visit_expression_branch(
        &mut self,
        branch: &HirExpr,
        snapshot: &BTreeMap<HirValueKey, u32>,
    ) -> BTreeSet<HirValueKey> {
        self.state.current = snapshot.clone();
        self.state.push_scope();
        self.visit_expr(branch);
        self.state.pop_scope();
        let changed = self.changed_since(snapshot);
        self.state
            .current
            .retain(|key, _| snapshot.contains_key(key));
        changed
    }

    fn visit_addr_of_expr(&mut self, inner: &HirExpr) -> ExprInfo {
        self.visit_expr(inner);
        self.state.effect.may_escape = true;
        let mut aliases = BTreeSet::new();
        if let Some(key) = Self::storage_root(inner).and_then(|name| self.state.lookup(name)) {
            self.state.exposed.insert(key.clone());
            if let Some(version) = self.escape_value(&key) {
                aliases.insert(version);
            }
        }
        ExprInfo {
            alias: if aliases.is_empty() {
                AliasStatus::Unknown
            } else {
                AliasStatus::MayAlias(aliases)
            },
            ownership: HirOwnershipClass::Borrowed,
            escaped: false,
            range: None,
            affine: None,
        }
    }

    fn visit_consume_expr(&mut self, inner: &HirExpr, awaited: bool) -> ExprInfo {
        let info = self.visit_expr(inner);
        self.state.effect.observable = true;
        ExprInfo {
            alias: AliasStatus::Unknown,
            ownership: if awaited {
                HirOwnershipClass::Unknown
            } else {
                info.ownership
            },
            escaped: info.escaped,
            range: info.range,
            affine: info.affine,
        }
    }

    fn visit_sequence_expr(&mut self, items: &[HirExpr]) -> ExprInfo {
        for item in items {
            self.visit_expr(item);
        }
        ExprInfo::fresh(None)
    }

    fn visit_unknown_call_expr(&mut self, node: NodeId, args: &[HirExpr]) -> ExprInfo {
        for arg in args {
            self.visit_expr(arg);
        }
        self.layer.calls.insert(node, CallTarget::Unknown);
        self.state.effect.unknown_effect_sites.insert(node);
        self.state.effect.writes.insert(MemoryAccess::Unknown);
        self.escape_arguments(args);
        ExprInfo::unknown()
    }

    fn visit_match_expr(
        &mut self,
        scrutinee: &HirExpr,
        arms: &[super::expr::HirMatchArm],
    ) -> ExprInfo {
        self.visit_expr(scrutinee);
        let base = self.state.current.clone();
        let mut changed = BTreeSet::new();
        for arm in arms {
            self.state.current = base.clone();
            self.state.push_scope();
            self.visit_bounds(&arm.pattern);
            self.bind_pattern(&arm.pattern);
            if let Some(guard) = &arm.guard {
                self.visit_expr(guard);
            }
            self.visit_expr(&arm.body);
            self.state.pop_scope();
            changed.extend(self.changed_since(&base));
            self.state.current.retain(|key, _| base.contains_key(key));
        }
        self.join_versions(base, changed, false);
        ExprInfo::unknown()
    }

    fn visit_opaque_expr(&mut self, node: NodeId) -> ExprInfo {
        self.state.effect.unknown_effect_sites.insert(node);
        self.state.effect.writes.insert(MemoryAccess::Unknown);
        ExprInfo::unknown()
    }

    fn record_read(&mut self, key: &HirValueKey) {
        match key {
            HirValueKey::Global { declaration } => {
                self.state.effect.reads.insert(MemoryAccess::Global {
                    declaration: *declaration,
                });
            }
            HirValueKey::Param { callable, index } => {
                self.state.effect.reads.insert(MemoryAccess::Param {
                    callable: *callable,
                    index: *index,
                });
            }
            _ => {}
        }
    }

    fn argument_storage(&self, arg: &HirExpr) -> MemoryAccess {
        let HirExprKind::Identifier(name) = &arg.kind else {
            return MemoryAccess::Unknown;
        };
        if let Some(HirValueKey::Param { callable, index }) = self.state.lookup(name) {
            return MemoryAccess::Param { callable, index };
        }
        // A local may alias an incoming argument. Without a storage proof
        // we cannot turn its write into a private, non-escaping effect.
        self.lookup_global_declaration(name)
            .map(|declaration| MemoryAccess::Global { declaration })
            .unwrap_or(MemoryAccess::Unknown)
    }

    fn resolve_call(&mut self, call: NodeId, callee: &str, args: &[HirExpr]) {
        // Only an unshadowed spelling that the backend will lower as a
        // direct user call may inherit one callee summary.  Intrinsics,
        // constructors, foreign/asm names and local/param/global values are
        // resolved by other emission paths and stay opaque.
        let shadowed =
            self.state.lookup(callee).is_some() || self.semantics.globals.contains_key(callee);
        if shadowed && let Some(projection) = &mut self.body_projection {
            projection.shadowed.insert(call, self.state.lookup(callee));
        }
        let opaque = callee.ends_with('#') || self.semantics.opaque_call_names.contains(callee);
        let targets = self
            .semantics
            .callables_by_name
            .get(callee)
            .map(Vec::as_slice);
        let Some([target]) = targets.filter(|_| !shadowed && !opaque) else {
            self.layer.calls.insert(call, CallTarget::Unknown);
            self.state.effect.unknown_effect_sites.insert(call);
            self.state.effect.writes.insert(MemoryAccess::Unknown);
            return;
        };
        self.layer.calls.insert(call, CallTarget::Callable(*target));
        if self.effects.is_some() {
            return;
        }
        let actuals = args
            .iter()
            .map(|arg| ActualStorage {
                binding: self.argument_storage(arg),
                pointee: self.pointer_formal(arg),
            })
            .collect();
        self.state
            .effect
            .callees
            .entry(*target)
            .or_default()
            .insert(actuals);
    }

    fn finish(mut self) -> LocalEffect {
        for (key, generation) in &self.state.current {
            self.layer
                .value_versions
                .latest
                .insert(key.clone(), *generation);
        }
        self.state.effect
    }
}

fn literal_info(literal: &HirLiteral) -> ExprInfo {
    match literal {
        HirLiteral::Int(value) => ExprInfo::fresh(Some(RangeFact::point(*value))),
        HirLiteral::Char(value) => {
            let value = *value as i64;
            ExprInfo::fresh(Some(RangeFact::point(value)))
        }
        HirLiteral::Bool(_)
        | HirLiteral::Float(_)
        | HirLiteral::Bytes(_)
        | HirLiteral::TaggedInt(_, _)
        | HirLiteral::TaggedBytes(_, _) => ExprInfo::fresh(None),
        HirLiteral::BeginProgram => ExprInfo::unknown(),
    }
}

fn arithmetic_range_and_affine(
    op: BinaryOpKind,
    left: &ExprInfo,
    right: &ExprInfo,
) -> (Option<RangeFact>, Option<AffineSource>) {
    let left_range = left.range.clone().unwrap_or_else(RangeFact::unknown);
    let right_range = right.range.clone().unwrap_or_else(RangeFact::unknown);
    let range = match op {
        BinaryOpKind::Add => Some(left_range.add(&right_range)),
        BinaryOpKind::Sub => Some(left_range.sub(&right_range)),
        BinaryOpKind::Mul => Some(left_range.mul(&right_range)),
        BinaryOpKind::Div => right_range
            .point_value()
            .map(|divisor| left_range.div_const(divisor)),
        BinaryOpKind::Mod => right_range
            .point_value()
            .map(|divisor| left_range.rem_const(divisor)),
        BinaryOpKind::BitAnd => right_range
            .point_value()
            .map(|mask| left_range.bitand_const(mask)),
        BinaryOpKind::Shl => right_range
            .point_value()
            .and_then(|shift| u32::try_from(shift).ok())
            .map(|shift| left_range.shl_const(shift)),
        _ => None,
    }
    .filter(|range| !range.is_unknown());

    let affine = match op {
        BinaryOpKind::Add => right
            .point_value()
            .and_then(|delta| affine_shifted(left, delta))
            .or_else(|| {
                left.point_value()
                    .and_then(|delta| affine_shifted(right, delta))
            }),
        BinaryOpKind::Sub => right
            .point_value()
            .and_then(|value| value.checked_neg())
            .and_then(|delta| affine_shifted(left, delta)),
        _ => None,
    };
    (range, affine)
}

/// Preserve `expr = source + offset` only when the interval arithmetic proves
/// that adding `delta` cannot overflow. `delta == 0` is always safe (the
/// expression is unchanged), even for an unbounded source.
fn affine_shifted(info: &ExprInfo, delta: i64) -> Option<AffineSource> {
    let affine = info.affine.as_ref()?;
    if delta == 0 {
        return Some(affine.clone());
    }
    let interval = info.range.as_ref()?.interval;
    if interval.lower.is_none() || interval.upper.is_none() {
        return None;
    }
    interval.add(&Interval::point(delta))?;
    let offset = affine.offset.checked_add(delta)?;
    Some(AffineSource {
        version: affine.version.clone(),
        offset,
    })
}

fn contract_param_intervals(callable: &HirCallable) -> BTreeMap<String, Interval> {
    if !matches!(
        callable.kind,
        HirCallableKind::Transaction
            | HirCallableKind::MemberTransaction
            | HirCallableKind::CompileTimeTxn
    ) {
        return BTreeMap::new();
    }
    let Some(contract) = callable.contract.as_ref() else {
        return BTreeMap::new();
    };
    let mut state: BTreeMap<String, Option<Interval>> = callable
        .params
        .iter()
        .map(|param| (param.name.clone(), Some(Interval::UNBOUNDED)))
        .collect();
    apply_contract_bounds(&contract.pre, &mut state);
    state
        .into_iter()
        .filter_map(|(name, interval)| {
            interval
                .filter(Interval::has_bound)
                .map(|interval| (name, interval))
        })
        .collect()
}

fn apply_contract_bounds(expr: &HirExpr, state: &mut BTreeMap<String, Option<Interval>>) {
    match &expr.kind {
        HirExprKind::Binary {
            op: BinaryOpKind::And,
            left,
            right,
        } => {
            apply_contract_bounds(left, state);
            apply_contract_bounds(right, state);
        }
        HirExprKind::Binary { op, left, right }
            if matches!(
                op,
                BinaryOpKind::Gt
                    | BinaryOpKind::Ge
                    | BinaryOpKind::Lt
                    | BinaryOpKind::Le
                    | BinaryOpKind::Eq
            ) =>
        {
            let Some((name, interval)) = comparison_interval(*op, left, right) else {
                return;
            };
            if let Some(slot) = state.get_mut(&name) {
                let current = slot.take();
                *slot = current.and_then(|current| current.intersect(&interval));
            }
        }
        _ => {}
    }
}

fn constant_int_expr(expr: &HirExpr) -> Option<i64> {
    match &expr.kind {
        HirExprKind::Literal(HirLiteral::Int(value)) => Some(*value),
        HirExprKind::Unary {
            op: UnaryOpKind::Neg,
            inner,
        } => constant_int_expr(inner)?.checked_neg(),
        _ => None,
    }
}

fn comparison_interval(
    op: BinaryOpKind,
    left: &HirExpr,
    right: &HirExpr,
) -> Option<(String, Interval)> {
    let (name, value, reversed) = match (&left.kind, &right.kind) {
        (HirExprKind::Identifier(name), _) => (name.clone(), constant_int_expr(right)?, false),
        (_, HirExprKind::Identifier(name)) => (name.clone(), constant_int_expr(left)?, true),
        _ => return None,
    };
    let interval = match (op, reversed) {
        (BinaryOpKind::Gt, false) => Interval::new(Some(value.checked_add(1)?), None),
        (BinaryOpKind::Ge, false) => Interval::new(Some(value), None),
        (BinaryOpKind::Lt, false) => Interval::new(None, Some(value.checked_sub(1)?)),
        (BinaryOpKind::Le, false) => Interval::new(None, Some(value)),
        (BinaryOpKind::Eq, _) => Interval::point(value),
        (BinaryOpKind::Gt, true) => Interval::new(None, Some(value.checked_sub(1)?)),
        (BinaryOpKind::Ge, true) => Interval::new(None, Some(value)),
        (BinaryOpKind::Lt, true) => Interval::new(Some(value.checked_add(1)?), None),
        (BinaryOpKind::Le, true) => Interval::new(Some(value), None),
        _ => return None,
    };
    Some((name, interval))
}

fn global_nodes(program: &HirProgram) -> BTreeMap<String, NodeId> {
    let mut globals = BTreeMap::new();
    for global in &program.globals {
        globals.entry(global.name.clone()).or_insert(global.node);
    }
    globals
}

fn top_callables_by_name(program: &HirProgram) -> BTreeMap<String, Vec<DefId>> {
    let mut callables_by_name: BTreeMap<String, Vec<DefId>> = BTreeMap::new();
    for callable in &program.callables {
        if callable.owner.is_none() && !callable.is_isr {
            callables_by_name
                .entry(callable.name.clone())
                .or_default()
                .push(callable.id);
        }
    }
    callables_by_name
}

fn opaque_call_names(program: &HirProgram) -> BTreeSet<String> {
    use super::program::{HirEnumVariant, HirTypeDefKind};
    let mut names = BTreeSet::new();
    for foreign in &program.foreign {
        names.insert(foreign.name.clone());
    }
    for name in &program.always_stateful {
        names.insert(name.clone());
    }
    for ty in &program.type_defs {
        match &ty.kind {
            HirTypeDefKind::Enum { variants } => {
                for variant in variants {
                    let name = match variant {
                        HirEnumVariant::Unit(n)
                        | HirEnumVariant::Tuple(n, _)
                        | HirEnumVariant::Struct(n, _) => n,
                    };
                    names.insert(name.clone());
                }
            }
            HirTypeDefKind::Object { .. } | HirTypeDefKind::Struct { .. } => {
                names.insert(ty.name.clone());
            }
        }
    }
    names
}

fn user_tier2_type_names(program: &HirProgram) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    for ty in &program.type_defs {
        let has_count = ty.op_bindings.iter().any(|op| op == "Count");
        let has_at = ty.op_bindings.iter().any(|op| op == "At");
        if has_count && has_at && (ty.has_user_operators || !ty.is_coll) {
            names.insert(ty.name.clone());
        }
    }
    names
}

fn nominal_type_name(ty: &crate::ast::Type) -> Option<&str> {
    match ty {
        crate::ast::Type::Custom(name)
        | crate::ast::Type::Applied(name, _)
        | crate::ast::Type::Generic(name, _) => Some(name),
        _ => None,
    }
}

fn type_is_protocol(
    universe: Option<&crate::type_universe::TypeUniverse>,
    ty: Option<&crate::ast::Type>,
    protocol: &str,
) -> Option<bool> {
    let universe = universe?;
    let ty = ty?;
    let category = crate::type_universe::protocol_category(universe, ty)?;
    Some(category == protocol)
}

fn type_may_be_protocol(
    universe: Option<&crate::type_universe::TypeUniverse>,
    ty: Option<&crate::ast::Type>,
    protocol: &str,
) -> bool {
    match type_is_protocol(universe, ty, protocol) {
        Some(member) => member,
        None => true,
    }
}

fn lane_may_call(lane: &crate::casting::graph::LaneKind) -> bool {
    use crate::casting::graph::LaneKind;
    match lane {
        LaneKind::ExtCall(_) | LaneKind::ExtCallDyn(_) | LaneKind::CastFromBitCallback => true,
        LaneKind::Chain(left, right) => lane_may_call(left) || lane_may_call(right),
        _ => false,
    }
}

fn cast_may_call(via: &Option<Vec<crate::casting::graph::CastStep>>) -> bool {
    // An unresolved route can still lower to a runtime helper in the
    // emitter; only a resolved, purely instructional route is trusted.
    match via {
        None => true,
        Some(steps) => steps.iter().any(|step| lane_may_call(&step.lane)),
    }
}

fn binary_may_call(
    op: BinaryOpKind,
    left: Option<&crate::ast::Type>,
    right: Option<&crate::ast::Type>,
    universe: Option<&crate::type_universe::TypeUniverse>,
) -> bool {
    if matches!(op, BinaryOpKind::Concat) {
        return true;
    }
    if !matches!(
        op,
        BinaryOpKind::Add
            | BinaryOpKind::Eq
            | BinaryOpKind::Neq
            | BinaryOpKind::BitAnd
            | BinaryOpKind::BitOr
            | BinaryOpKind::BitXor
    ) {
        return false;
    }
    type_may_be_protocol(universe, left, "String")
        || type_may_be_protocol(universe, right, "String")
}

fn build_value_and_effect_domains(
    program: &HirProgram,
    layer: &mut HirFactLayer,
    universe: Option<&crate::type_universe::TypeUniverse>,
) {
    let globals = global_nodes(program);
    let callables_by_name = top_callables_by_name(program);
    let opaque_call_names = opaque_call_names(program);
    let user_tier2_types = user_tier2_type_names(program);
    // Phase 1: effect summaries. This pass needs only the call graph and
    // expression effects; its value facts are discarded with the scratch
    // layer so phase 2 can consume the settled summaries.
    let mut scratch = HirFactLayer {
        revision: layer.revision,
        context: layer.context.clone(),
        ..HirFactLayer::default()
    };
    let atomic_fields = atomic_field_pairs(program);
    let semantics = EffectSemantics {
        globals: &globals,
        callables_by_name: &callables_by_name,
        atomic_fields: &atomic_fields,
        opaque_call_names: &opaque_call_names,
        user_tier2_types: &user_tier2_types,
        universe,
    };
    let locals = collect_local_effects(program, &mut scratch, &semantics);
    // Contracts are visited in the effect pass. Preserve only precondition
    // identities for reactor checks. Replaying a contract against the body
    // would apply effects twice and leak scratch generations into later uses.
    for callable in &program.callables {
        let Some(contract) = &callable.contract else {
            continue;
        };
        if !callable.is_reactive {
            continue;
        }
        super::walk::walk_expr(&contract.pre, &mut |expr| {
            let Some(version) = scratch.value_versions.expression_uses.get(&expr.id) else {
                return;
            };
            let entry = match version.value {
                HirValueKey::Global { .. } => true,
                HirValueKey::Param {
                    callable: owner, ..
                } => owner == callable.id,
                _ => false,
            };
            if entry && version.generation == 0 {
                layer
                    .value_versions
                    .expression_uses
                    .insert(expr.id, version.clone());
            }
        });
    }
    let summaries = propagate_effect_summaries(&locals);
    register_global_value_facts(program, layer);
    insert_effect_records(layer, &locals, &summaries);
    collect_value_facts(program, layer, &semantics, &summaries);
}

/// Global values are identities, but their mutations are represented by
/// per-callable effects rather than a cross-callable generation sequence.
fn register_global_value_facts(program: &HirProgram, layer: &mut HirFactLayer) {
    for global in &program.globals {
        let key = HirValueKey::Global {
            declaration: global.node,
        };
        let version = ValueVersion {
            value: key.clone(),
            generation: 0,
        };
        layer.value_versions.latest.insert(key, 0);
        let alias_key = FactKey::Alias {
            value: version.clone(),
        };
        layer.aliases.insert(
            alias_key.clone(),
            FactRecord {
                id: FactId::new(alias_key, layer.revision),
                status: FactStatus::Proven(AliasFact {
                    status: AliasStatus::Unknown,
                    escaped: false,
                }),
                provenance: fact_provenance(
                    layer,
                    "hir.alias.global.v1",
                    vec![FactPremise::Value(version.clone())],
                ),
            },
        );
        let ownership_key = FactKey::Ownership {
            value: version.clone(),
        };
        layer.ownership.insert(
            ownership_key.clone(),
            FactRecord {
                id: FactId::new(ownership_key, layer.revision),
                status: FactStatus::Proven(OwnershipFact {
                    class: HirOwnershipClass::Unknown,
                    escaped: false,
                }),
                provenance: fact_provenance(
                    layer,
                    "hir.ownership.global.v1",
                    vec![FactPremise::Value(version)],
                ),
            },
        );
    }
}

fn atomic_field_pairs(program: &HirProgram) -> BTreeSet<(String, String)> {
    use crate::ast::PropertyValue;
    let mut fields = BTreeSet::new();
    for ty in &program.type_defs {
        let Some(PropertyValue::List(entries)) = ty.metadata.get("atomic_fields") else {
            continue;
        };
        for entry in entries {
            let PropertyValue::String(raw) = entry else {
                continue;
            };
            let name = raw.split_once(':').map_or(raw.as_str(), |(name, _)| name);
            fields.insert((ty.name.clone(), name.to_string()));
        }
    }
    fields
}

fn collect_local_effects(
    program: &HirProgram,
    layer: &mut HirFactLayer,
    semantics: &EffectSemantics<'_>,
) -> BTreeMap<DefId, LocalEffect> {
    let mut locals = BTreeMap::new();
    for callable in &program.callables {
        let mut analyzer = Analyzer::new(semantics, layer, Some(callable.id), None);
        analyzer.state.push_scope();
        analyzer.bind_params(callable);
        // `out` marks an externally observable callable even when its body
        // has no HIR memory operation.  Its call sites must not be folded
        // into a read-only or cache-preserving contract.
        if callable.modifiers.iter().any(|m| m == "out") {
            analyzer.state.effect.observable = true;
            analyzer
                .state
                .effect
                .unknown_effect_sites
                .insert(callable.node);
        }
        // A contract is emitted code: the postcondition runs at bare-term
        // sites in the callee and the precondition at call sites. Summarising
        // them here keeps every consumer conservative.
        analyzer.visit_callable_contract(callable.contract.as_ref());
        analyzer.visit_stmts(&callable.body.statements);
        analyzer.state.pop_scope();
        locals.insert(callable.id, analyzer.finish());
    }
    locals
}

// 2026-12-28: prove a closed chain of local borrows.
// A copied address is distinct from the scalar loaded through it. Reject
// unmodelled consumers rather than guessing which of them retain a copy.
// Extend this transfer only with a proof for every outgoing edge.
#[derive(Default)]
struct LocalBorrows {
    values: BTreeMap<String, LocalSource>,
    last: BTreeMap<NodeId, NodeId>,
}

#[derive(Clone, Copy)]
enum LocalSource {
    Input,
    Flag,
    Opaque,
    Scalar(NodeId),
    Address(NodeId),
}

impl LocalSource {
    fn compatible(self, ty: Option<&crate::ast::Type>) -> bool {
        use crate::ast::Type;
        match (self, ty) {
            (_, None) => true,
            (Self::Scalar(_), Some(ty)) => *ty == Type::int(),
            (Self::Address(_), Some(Type::PtrConst(inner))) => **inner == Type::int(),
            _ => false,
        }
    }
}

impl LocalBorrows {
    fn source(&self, expr: &HirExpr) -> Option<LocalSource> {
        let HirExprKind::Identifier(name) = &expr.kind else {
            return None;
        };
        self.values.get(name).copied()
    }

    fn scalar(&mut self, expr: &HirExpr, site: NodeId) -> bool {
        match &expr.kind {
            HirExprKind::Literal(HirLiteral::Int(_)) => true,
            HirExprKind::Identifier(_) => matches!(
                self.source(expr),
                Some(LocalSource::Scalar(_) | LocalSource::Input)
            ),
            HirExprKind::Deref(pointer) => {
                let Some(LocalSource::Address(root)) = self.source(pointer) else {
                    return false;
                };
                self.last.insert(root, site);
                true
            }
            HirExprKind::Binary {
                left,
                right,
                op: BinaryOpKind::Add | BinaryOpKind::Sub | BinaryOpKind::Mul,
            } => self.scalar(left, site) && self.scalar(right, site),
            HirExprKind::Match { scrutinee, arms } => {
                self.test_value(scrutinee, site)
                    && !arms.is_empty()
                    && arms.iter().all(|arm| self.scalar_arm(arm, site).is_some())
            }
            _ => false,
        }
    }

    fn initializer(
        &mut self,
        expr: &HirExpr,
        binding: NodeId,
        site: NodeId,
    ) -> Option<LocalSource> {
        let root = if let HirExprKind::AddrOf(place) = &expr.kind {
            let LocalSource::Scalar(root) = self.source(place)? else {
                return None;
            };
            root
        } else if let Some(LocalSource::Address(root)) = self.source(expr) {
            root
        } else {
            return self
                .scalar(expr, site)
                .then_some(LocalSource::Scalar(binding));
        };
        self.last.insert(root, site);
        Some(LocalSource::Address(root))
    }

    fn step(&mut self, stmt: &HirStmt, site: NodeId) -> Option<()> {
        match &stmt.kind {
            HirStmtKind::Let {
                name,
                names,
                expr: Some(expr),
                modifiers,
                ty,
            } if names.len() <= 1 && modifiers.is_empty() => {
                let source = self.initializer(expr, stmt.id, site)?;
                if !source.compatible(ty.as_ref()) {
                    return None;
                }
                let name = names.first().unwrap_or(name);
                self.bind(name, source)?;
            }
            HirStmtKind::Assign(lhs, rhs)
                if matches!(self.source(lhs), Some(LocalSource::Scalar(_))) =>
            {
                self.scalar(rhs, site).then_some(())?;
            }
            HirStmtKind::Term(Some(expr)) | HirStmtKind::Tail(expr) => {
                self.scalar(expr, site).then_some(())?;
            }
            _ => return None,
        }
        Some(())
    }

    // 2026-12-28: share typed inputs and the complete transfer between
    // return diagnostics and retirement. Only the latter consumes use sites.
    fn structured<'a>(
        params: impl Iterator<Item = (&'a str, &'a crate::ast::Type)>,
        body: &[HirStmt],
    ) -> Option<Self> {
        use crate::ast::Type;
        let mut proof = Self::default();
        for (name, ty) in params {
            let input = match ty {
                ty if *ty == Type::int() => LocalSource::Input,
                ty if *ty == Type::bool_() => LocalSource::Flag,
                _ => LocalSource::Opaque,
            };
            proof.bind(name, input)?;
        }
        for stmt in body {
            proof.transfer(stmt, stmt.id)?;
        }
        Some(proof)
    }

    fn bind(&mut self, name: &str, source: LocalSource) -> Option<()> {
        self.values
            .insert(name.to_owned(), source)
            .is_none()
            .then_some(())
    }

    // Only the lexical environment is scoped. Uses on any path advance
    // the same root to the enclosing statement, including zero-trip joins.
    fn scoped(
        &mut self,
        body: &[HirStmt],
        item: Option<&str>,
        site: NodeId,
        result: Option<&HirExpr>,
    ) -> Option<()> {
        let outer = self.values.clone();
        if let Some(name) = item {
            self.bind(name, LocalSource::Input)?;
        }
        for stmt in body {
            self.transfer(stmt, site)?;
        }
        if let Some(result) = result {
            self.scalar(result, site).then_some(())?;
        }
        self.values = outer;
        Some(())
    }

    fn test_value(&mut self, expr: &HirExpr, site: NodeId) -> bool {
        match &expr.kind {
            HirExprKind::Literal(HirLiteral::Bool(_)) => true,
            HirExprKind::Identifier(_) if matches!(self.source(expr), Some(LocalSource::Flag)) => {
                true
            }
            HirExprKind::Binary {
                op:
                    BinaryOpKind::Eq
                    | BinaryOpKind::Lt
                    | BinaryOpKind::Le
                    | BinaryOpKind::Gt
                    | BinaryOpKind::Ge,
                left,
                right,
            } => self.scalar(left, site) && self.scalar(right, site),
            _ => self.scalar(expr, site),
        }
    }

    fn check_arm_header(&mut self, arm: &super::expr::HirMatchArm, site: NodeId) -> Option<()> {
        simple_borrow_pattern(&arm.pattern).then_some(())?;
        if let Some(guard) = &arm.guard {
            self.test_value(guard, site).then_some(())?;
        }
        Some(())
    }

    fn scalar_arm(&mut self, arm: &super::expr::HirMatchArm, site: NodeId) -> Option<()> {
        self.check_arm_header(arm, site)?;
        let HirExprKind::Block(body) = &arm.body.kind else {
            return self.scalar(&arm.body, site).then_some(());
        };
        let (tail, prefix) = body.split_last()?;
        let HirStmtKind::Expression(result) = &tail.kind else {
            return None;
        };
        self.scoped(prefix, None, site, Some(result))
    }

    fn match_arm(&mut self, arm: &super::expr::HirMatchArm, site: NodeId) -> Option<()> {
        self.check_arm_header(arm, site)?;
        let HirExprKind::Block(body) = &arm.body.kind else {
            return None;
        };
        self.scoped(body, None, site, None)
    }

    fn transfer(&mut self, stmt: &HirStmt, site: NodeId) -> Option<()> {
        match &stmt.kind {
            HirStmtKind::Guarded(condition, body) => {
                self.test_value(condition, site).then_some(())?;
                self.scoped(body, None, site, None)
            }
            HirStmtKind::Expression(HirExpr {
                kind: HirExprKind::Match { scrutinee, arms },
                ..
            }) => {
                self.test_value(scrutinee, site).then_some(())?;
                for arm in arms {
                    self.match_arm(arm, site)?;
                }
                Some(())
            }
            HirStmtKind::Foreach {
                item,
                list,
                body,
                modifiers,
            } if modifiers.is_empty() => {
                let HirExprKind::Range { start, end, .. } = &list.kind else {
                    return None;
                };
                (self.scalar(start, site) && self.scalar(end, site)).then_some(())?;
                // No pointer can be rebound or carried out of the body.
                // Thus every iteration has the same incoming alias map.
                self.scoped(body, Some(item), site, None)
            }
            _ => self.step(stmt, site),
        }
    }
}

fn simple_borrow_pattern(pattern: &HirPattern) -> bool {
    matches!(
        &pattern.kind,
        HirPatternKind::Wildcard
            | HirPatternKind::Literal(HirExpr {
                kind: HirExprKind::Literal(HirLiteral::Int(_) | HirLiteral::Bool(_)),
                ..
            })
    )
}

fn contains_local_borrow(stmt: &HirStmt) -> bool {
    match &stmt.kind {
        HirStmtKind::Let {
            expr: Some(expr), ..
        } => matches!(expr.kind, HirExprKind::AddrOf(_)),
        HirStmtKind::Guarded(_, body) | HirStmtKind::Foreach { body, .. } => {
            body.iter().any(contains_local_borrow)
        }
        HirStmtKind::Expression(HirExpr {
            kind: HirExprKind::Match { arms, .. },
            ..
        }) => arms.iter().any(|arm| {
            matches!(&arm.body.kind,
            HirExprKind::Block(body) if body.iter().any(contains_local_borrow))
        }),
        _ => false,
    }
}

#[derive(Default)]
pub(crate) struct BodyBindings {
    pub bound_names: BTreeSet<String>,
    pub write_targets: BTreeSet<NodeId>,
    pub opaque: bool,
    pub uses: BTreeMap<NodeId, HirValueKey>,
    pub shadowed: BTreeMap<NodeId, Option<HirValueKey>>,
    pub functions: BTreeMap<HirValueKey, Vec<crate::ast::Type>>,
    owners: BTreeMap<HirValueKey, String>,
}

impl BodyBindings {
    fn owner(ty: &crate::ast::Type) -> Option<&str> {
        use crate::ast::Type;
        match ty {
            Type::Custom(n) | Type::Applied(n, _) => Some(n),
            _ => None,
        }
    }

    fn record_owner(&mut self, key: HirValueKey, ty: &crate::ast::Type) {
        if let crate::ast::Type::Function(params, _) = ty {
            self.functions.insert(key, params.clone());
        } else if let Some(owner) = Self::owner(ty) {
            self.owners.insert(key, owner.to_owned());
        }
    }

    pub fn receiver_owner<'a>(
        &'a self,
        recv: &'a HirExpr,
        globals: &'a std::collections::HashMap<String, Option<crate::ast::Type>>,
    ) -> Option<&'a str> {
        if let Some(ty) = recv.ty.as_ref() {
            return Self::owner(ty);
        }
        if let Some(key) = self.uses.get(&recv.id) {
            return self.owners.get(key).map(String::as_str);
        }
        let HirExprKind::Identifier(name) = &recv.kind else {
            return None;
        };
        Self::owner(globals.get(name)?.as_ref()?)
    }
}

/// 2026-12-31: reuse the fact layer's direct-call resolution for a
/// selected checked body without constructing whole-program effects.
/// DefIds are meaningful only in the program that supplied this index.
pub(crate) struct BodyTargets {
    atomic_fields: BTreeSet<(String, String)>,
    tier2_types: BTreeSet<String>,
    globals: BTreeMap<String, NodeId>,
    names: BTreeMap<String, Vec<DefId>>,
    opaque: BTreeSet<String>,
}

impl BodyTargets {
    pub(crate) fn new(program: &HirProgram) -> Self {
        let mut opaque = opaque_call_names(program);
        opaque.extend(program.constants.iter().cloned());
        Self {
            atomic_fields: atomic_field_pairs(program),
            tier2_types: user_tier2_type_names(program),
            globals: global_nodes(program),
            names: top_callables_by_name(program),
            opaque,
        }
    }

    // 2027-01-01 #351: query one direct body without constructing whole
    // program facts. The caller must separately discharge every call edge.
    // Retire when a shared checked effect graph is available to verification.
    pub(crate) fn local_effects_allow_read(
        &self,
        c: &HirCallable,
        universe: &crate::type_universe::TypeUniverse,
    ) -> bool {
        let semantics = EffectSemantics {
            globals: &self.globals,
            callables_by_name: &self.names,
            atomic_fields: &self.atomic_fields,
            opaque_call_names: &self.opaque,
            user_tier2_types: &self.tier2_types,
            universe: Some(universe),
        };
        let mut scratch = HirFactLayer::default();
        let mut analyzer = Analyzer::new(&semantics, &mut scratch, Some(c.id), None);
        analyzer.state.push_scope();
        analyzer.bind_params(c);
        analyzer.visit_callable_contract(c.contract.as_ref());
        analyzer.visit_stmts(&c.body.statements);
        analyzer.state.pop_scope();
        let summary = local_summary(&analyzer.finish()).published();
        summary.is_pure()
            && !summary.may_escape
            && summary.writes.is_empty()
            && summary
                .reads
                .iter()
                .all(|r| matches!(r, MemoryAccess::Param { .. }))
    }

    pub(crate) fn resolve(
        &self,
        callable: &HirCallable,
    ) -> (BodyBindings, BTreeMap<NodeId, CallTarget>) {
        project_bindings(callable, &self.globals, &self.names, &self.opaque, None)
    }

    /// Resolve entry occurrences in their own parameter scope. Body
    /// writes and local shadowing cannot authorize an entry predicate.
    pub(crate) fn entry_bindings(&self, callable: &HirCallable, pre: &HirExpr) -> BodyBindings {
        project_bindings(
            callable,
            &self.globals,
            &self.names,
            &self.opaque,
            Some(pre),
        )
        .0
    }
}

/// 2026-12-29: resolve uses on the exact pre-guard body checked for
/// escapes. Keep only the declaration projection of the analysis. No
/// scratch generation, effect or proof may survive into final lowering.
/// Use the same parameter identities and scope traversal as the fact layer.
pub(crate) fn body_bindings(callable: &HirCallable) -> BodyBindings {
    project_bindings(
        callable,
        &BTreeMap::new(),
        &BTreeMap::new(),
        &BTreeSet::new(),
        None,
    )
    .0
}

fn project_bindings(
    callable: &HirCallable,
    globals: &BTreeMap<String, NodeId>,
    callables_by_name: &BTreeMap<String, Vec<DefId>>,
    opaque_call_names: &BTreeSet<String>,
    entry: Option<&HirExpr>,
) -> (BodyBindings, BTreeMap<NodeId, CallTarget>) {
    let semantics = EffectSemantics {
        globals,
        callables_by_name,
        atomic_fields: &BTreeSet::new(),
        opaque_call_names,
        user_tier2_types: &BTreeSet::new(),
        universe: None,
    };
    let mut scratch = HirFactLayer::default();
    let mut analyzer = Analyzer::new(&semantics, &mut scratch, Some(callable.id), None);
    analyzer.body_projection = Some(BodyBindings::default());
    analyzer.state.push_scope();
    analyzer.bind_params(callable);
    if let Some(pre) = entry {
        analyzer.visit_expr(pre);
    } else {
        analyzer.visit_stmts(&callable.body.statements);
    }
    let mut bindings = analyzer
        .body_projection
        .take()
        .expect("pre-guard binding projection");
    let mut inspect = |expr: &HirExpr| {
        bindings.opaque |= matches!(
            expr.kind,
            HirExprKind::Lambda { .. }
                | HirExprKind::Other(_)
                | HirExprKind::PluginIntercept { .. }
                | HirExprKind::Exists(_)
        );
    };
    if let Some(pre) = entry {
        super::walk::walk_expr(pre, &mut inspect);
    } else {
        super::walk::walk_body(&callable.body.statements, &mut inspect);
    }
    bindings.uses = scratch
        .value_versions
        .expression_uses
        .into_iter()
        .map(|(node, version)| (node, version.value))
        .collect();
    (bindings, scratch.calls)
}

pub(crate) fn body_parameter(callable: &HirCallable, index: usize) -> HirValueKey {
    HirValueKey::Param {
        callable: callable.id,
        index: index as u32,
    }
}

// 2026-12-28: scalar loads can inherit address taint. Only the complete
// structured proof for this same body can discharge a direct return.
pub(crate) fn closed_scalar_borrows(callable: &HirCallable) -> bool {
    let inputs = callable.params.iter().map(|p| (p.name.as_str(), &p.ty));
    LocalBorrows::structured(inputs, &callable.body.statements)
        .is_some_and(|proof| !proof.last.is_empty())
}

fn borrow_retirements(callable: &HirCallable) -> BTreeMap<NodeId, BTreeSet<HirValueKey>> {
    let mut ends = BTreeMap::new();
    if !matches!(callable.kind, HirCallableKind::Defn)
        || callable.contract.as_ref().is_some_and(|c| {
            c.watchdog.is_some()
                || !c
                    .expressions()
                    .all(|e| matches!(e.kind, HirExprKind::Literal(HirLiteral::Bool(true))))
        })
    {
        return ends;
    }
    if !callable.body.statements.iter().any(contains_local_borrow) {
        return ends;
    }
    let inputs = callable.params.iter().map(|p| (p.name.as_str(), &p.ty));
    let Some(proof) = LocalBorrows::structured(inputs, &callable.body.statements) else {
        return ends;
    };
    for (statement, last) in proof.last {
        // Multiple final reads can occur in one expression. Keeping just
        // one of them exposed would be unnecessarily conservative.
        ends.entry(last)
            .or_insert_with(BTreeSet::new)
            .insert(HirValueKey::Let {
                statement,
                binding: 0,
            });
    }
    ends
}

fn collect_value_facts(
    program: &HirProgram,
    layer: &mut HirFactLayer,
    semantics: &EffectSemantics<'_>,
    summaries: &BTreeMap<DefId, CallEffects>,
) {
    for callable in &program.callables {
        let mut analyzer = Analyzer::new(semantics, layer, Some(callable.id), Some(summaries));
        analyzer.state.push_scope();
        analyzer.bind_params(callable);
        analyzer.visit_value_body(callable);
        analyzer.state.pop_scope();
        let _ = analyzer.finish();
    }
}

fn propagate_effect_summaries(
    locals: &BTreeMap<DefId, LocalEffect>,
) -> BTreeMap<DefId, CallEffects> {
    let mut summaries: BTreeMap<DefId, CallEffects> = locals
        .iter()
        .map(|(id, effect)| (*id, local_summary(effect)))
        .collect();
    loop {
        let mut changed = false;
        for (id, effect) in locals {
            let merged = merged_with_callees(*id, effect, &summaries);
            if summaries.get(id) != Some(&merged) {
                summaries.insert(*id, merged);
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    summaries
}

fn local_summary(effect: &LocalEffect) -> CallEffects {
    CallEffects {
        through: effect.through.clone(),
        summary: EffectSummary {
            reads: effect.reads.clone(),
            writes: effect.writes.clone(),
            observable: effect.observable,
            may_escape: effect.may_escape,
            unknown_effect_sites: effect.unknown_effect_sites.clone(),
        },
    }
}

fn merged_with_callees(
    id: DefId,
    effect: &LocalEffect,
    summaries: &BTreeMap<DefId, CallEffects>,
) -> CallEffects {
    let mut merged = summaries.get(&id).cloned().unwrap_or_default();
    for (callee, sites) in &effect.callees {
        merge_callee_summary(&mut merged, *callee, sites, summaries.get(callee));
    }
    // A rebind on any path (including a backedge or transitive call)
    // can redirect the store. Only settle this after unioning all sites.
    if merged.through.iter().any(|&index| {
        merged.summary.writes.contains(&MemoryAccess::Param {
            callable: id,
            index,
        })
    }) {
        merged.summary.writes.insert(MemoryAccess::Unknown);
    }
    merged
}

fn propagate_pointee_write(
    result: &mut CallEffects,
    sites: &BTreeSet<Vec<ActualStorage>>,
    formal: u32,
) {
    for args in sites {
        match args.get(formal as usize).and_then(|a| a.pointee) {
            Some(index) => {
                result.through.insert(index);
            }
            _ => {
                result.summary.writes.insert(MemoryAccess::Unknown);
            }
        }
    }
}

fn merge_callee_summary(
    result: &mut CallEffects,
    target: DefId,
    sites: &BTreeSet<Vec<ActualStorage>>,
    callee: Option<&CallEffects>,
) {
    let Some(effects) = callee else {
        result.summary.unknown_effect_sites.insert(NodeId(0));
        return;
    };
    let callee = &effects.summary;
    for &index in &effects.through {
        propagate_pointee_write(result, sites, index);
    }
    let merged = &mut result.summary;
    // 2026-12-28: evaluating actuals already records their reads. Keep
    // foreign parameter identities until pointee provenance permits
    // substitution, or LLVM could infer argument-only reads after rebinding.
    merged.reads.extend(callee.reads.iter().cloned());
    for write in &callee.writes {
        let MemoryAccess::Param { callable, index } = write else {
            merged.writes.insert(write.clone());
            continue;
        };
        if *callable != target {
            merged.writes.insert(MemoryAccess::Unknown);
            continue;
        }
        merged.writes.extend(sites.iter().map(|args| {
            args.get(*index as usize)
                .map(|actual| actual.binding.clone())
                .unwrap_or(MemoryAccess::Unknown)
        }));
    }
    merged.observable |= callee.observable;
    merged.may_escape |= callee.may_escape;
    merged
        .unknown_effect_sites
        .extend(callee.unknown_effect_sites.iter().copied());
}

fn insert_effect_records(
    layer: &mut HirFactLayer,
    locals: &BTreeMap<DefId, LocalEffect>,
    summaries: &BTreeMap<DefId, CallEffects>,
) {
    for (id, effect) in locals {
        let key = FactKey::Effects { callable: *id };
        let premises = effect
            .callees
            .keys()
            .map(|callee| {
                FactPremise::Fact(FactId::new(
                    FactKey::Effects { callable: *callee },
                    layer.revision,
                ))
            })
            .collect();
        layer.effects.insert(
            key.clone(),
            FactRecord {
                id: FactId::new(key, layer.revision),
                status: FactStatus::Proven(summaries[id].published()),
                provenance: fact_provenance(layer, "hir.effects.v1", premises),
            },
        );
    }
}

fn fact_provenance(
    layer: &HirFactLayer,
    producer: &str,
    premises: Vec<FactPremise>,
) -> FactProvenance {
    FactProvenance {
        producer: producer.to_string(),
        premises,
        revision: layer.revision,
        target: layer.context.target.clone(),
        config: layer.context.config.clone(),
        abi: layer.context.abi.clone(),
    }
}

// The browser uses the checked body projection only. Loop facts and
// revision identities belong to the native optimization pipeline.
#[cfg(not(target_arch = "wasm32"))]
fn build_loop_domain(program: &HirProgram, layer: &mut HirFactLayer) {
    let graph = HirReactorTransitionGraph::build(program, None, &[]);
    let shapes = build_loop_shapes(program, &graph, 1);
    let globals = global_nodes(program);
    let callables_by_name = loop_callables_by_name(program);
    for node in &graph.nodes {
        let Some(callable) = unique_loop_callable(&callables_by_name, &node.name) else {
            continue;
        };
        if callable.id != node.callable
            || !matches!(callable.kind, HirCallableKind::Transaction)
            || !node.is_reactive
        {
            continue;
        }
        let status = build_loop_status(
            program,
            &globals,
            callable,
            node,
            shapes.get(&node.name),
            layer,
        );
        let key = FactKey::Loop {
            callable: callable.id,
        };
        layer.loops.insert(
            key.clone(),
            FactRecord {
                id: FactId::new(key, layer.revision),
                status,
                provenance: fact_provenance(
                    layer,
                    "hir.loop_fact.v1",
                    vec![
                        FactPremise::Atom("transition_graph"),
                        FactPremise::Atom("loop_shape"),
                    ],
                ),
            },
        );
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn loop_callables_by_name(program: &HirProgram) -> BTreeMap<&str, Vec<&HirCallable>> {
    let mut by_name: BTreeMap<&str, Vec<&HirCallable>> = BTreeMap::new();
    for callable in program
        .callables
        .iter()
        .filter(|callable| callable.owner.is_none() && !callable.is_isr)
    {
        by_name
            .entry(callable.name.as_str())
            .or_default()
            .push(callable);
    }
    by_name
}

#[cfg(not(target_arch = "wasm32"))]
fn unique_loop_callable<'a>(
    by_name: &BTreeMap<&str, Vec<&'a HirCallable>>,
    name: &str,
) -> Option<&'a HirCallable> {
    let callables = by_name.get(name)?;
    let [callable] = callables.as_slice() else {
        return None;
    };
    Some(*callable)
}

#[cfg(not(target_arch = "wasm32"))]
fn build_loop_status(
    program: &HirProgram,
    globals: &BTreeMap<String, NodeId>,
    callable: &HirCallable,
    node: &super::transition_graph::HirReactorNode,
    shape: Option<&crate::analysis::loop_shape::LoopShape>,
    layer: &HirFactLayer,
) -> FactStatus<LoopFact> {
    let Some(shape) = shape else {
        return FactStatus::Defeated(defeated_loop_terms(node, callable.id));
    };
    let mut terms = BTreeSet::new();
    let counter = resolve_loop_value(shape.counter.as_str(), program, callable, globals);
    if !counter.as_ref().is_some_and(|key| {
        counter_writes_match(callable, &shape.counter, key, &layer.value_versions)
    }) {
        terms.insert(DefeatTerm::UnresolvedLoopCounter(callable.id));
    }
    let bound = resolve_loop_bound(&shape.bound, program, callable, globals, &mut terms);
    if let (Bound::Field(name), LoopBound::Global { declaration }) = (&shape.bound, &bound) {
        let key = HirValueKey::Global {
            declaration: *declaration,
        };
        if !guard_reads_binding(callable, name, &key, &layer.value_versions) {
            terms.insert(DefeatTerm::UnresolvedLoopBound(callable.id));
        }
    }
    check_loop_bound_write(node, callable.id, &shape.bound, &mut terms);
    if let FactStatus::Proven(effects) = layer.effect_summary_for_callable(callable.id) {
        check_loop_bound_effects(callable.id, &bound, Some(effects), &mut terms);
    }
    let carried = resolve_loop_fields(
        &shape.carried_fields,
        program,
        callable,
        globals,
        &mut terms,
    );
    let writes = resolve_loop_fields(
        node.write_set.iter(),
        program,
        callable,
        globals,
        &mut terms,
    );
    let Some(bp) = &node.bounded_pre else {
        return FactStatus::Defeated(defeated_loop_terms(node, callable.id));
    };
    let fact = LoopFact {
        exit_op: bp.exit_op,
        counter,
        bound,
        direction: loop_direction(shape.direction),
        counter_only_writes: shape.counter_only_writes,
        carried,
        writes,
        is_pure: shape.is_pure,
        has_swan_song: shape.has_swan_song,
    };
    if terms.is_empty() {
        FactStatus::Proven(fact)
    } else {
        FactStatus::Defeated(terms)
    }
}

// 2026-12-27: transition analysis identifies candidates by spelling.
// 2026-12-28: require the actual guard and RHS occurrences as well as
// the target to resolve to the entry binding. Missing evidence defeats it.
#[cfg(not(target_arch = "wasm32"))]
fn reads_binding(
    expr: &HirExpr,
    name: &str,
    key: &HirValueKey,
    versions: &HirValueVersions,
) -> bool {
    let mut found = false;
    let mut valid = true;
    super::walk::walk_expr(expr, &mut |read| {
        if matches!(&read.kind, HirExprKind::Identifier(n) if n == name) {
            found = true;
            valid &= versions.expression_uses.get(&read.id).map(|v| &v.value) == Some(key);
        }
    });
    found && valid
}

#[cfg(not(target_arch = "wasm32"))]
fn guard_reads_binding(
    callable: &HirCallable,
    name: &str,
    key: &HirValueKey,
    versions: &HirValueVersions,
) -> bool {
    callable
        .contract
        .as_ref()
        .is_some_and(|c| reads_binding(&c.pre, name, key, versions))
}

#[cfg(not(target_arch = "wasm32"))]
fn counter_writes_match(
    callable: &HirCallable,
    name: &str,
    key: &HirValueKey,
    versions: &HirValueVersions,
) -> bool {
    if !matches!(key, HirValueKey::Global { .. } | HirValueKey::Param { .. }) {
        return false;
    }
    if !guard_reads_binding(callable, name, key, versions) {
        return false;
    }
    let mut found = false;
    for stmt in &callable.body.statements {
        let HirStmtKind::Assign(lhs, rhs) = &stmt.kind else {
            continue;
        };
        if !matches!(&lhs.kind, HirExprKind::Identifier(target) if target == name) {
            continue;
        }
        if versions.expression_uses.get(&lhs.id).map(|v| &v.value) != Some(key) {
            return false;
        }
        if !reads_binding(rhs, name, key, versions) {
            return false;
        }
        found = true;
    }
    found
}

#[cfg(not(target_arch = "wasm32"))]
fn check_loop_bound_effects(
    callable: DefId,
    bound: &LoopBound,
    effects: Option<&EffectSummary>,
    terms: &mut BTreeSet<DefeatTerm>,
) {
    let (LoopBound::Global { declaration }, Some(effects)) = (bound, effects) else {
        return;
    };
    if effects.writes.contains(&MemoryAccess::Global {
        declaration: *declaration,
    }) || effects.writes.contains(&MemoryAccess::Unknown)
    {
        terms.insert(DefeatTerm::LoopBoundWritten(callable));
    }
    if let Some(site) = effects.unknown_effect_sites.iter().next() {
        terms.insert(DefeatTerm::UnknownEffectAt(*site));
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn defeated_loop_terms(
    node: &super::transition_graph::HirReactorNode,
    callable: DefId,
) -> BTreeSet<DefeatTerm> {
    let term = if node.bounded_pre.is_none() {
        DefeatTerm::NoBoundedPrecondition(callable)
    } else if node.increments.is_none() {
        DefeatTerm::NoCanonicalIncrement(callable)
    } else {
        DefeatTerm::NonCanonicalExit(callable)
    };
    BTreeSet::from([term])
}

#[cfg(not(target_arch = "wasm32"))]
fn check_loop_bound_write(
    node: &super::transition_graph::HirReactorNode,
    callable: DefId,
    bound: &Bound,
    terms: &mut BTreeSet<DefeatTerm>,
) {
    if let Bound::Field(name) = bound {
        if node.write_set.contains(name) {
            terms.insert(DefeatTerm::LoopBoundWritten(callable));
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn loop_direction(direction: ConvergeDirection) -> LoopDirection {
    match direction {
        ConvergeDirection::Increasing => LoopDirection::Increasing,
        ConvergeDirection::Decreasing => LoopDirection::Decreasing,
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn resolve_loop_fields<'a>(
    fields: impl IntoIterator<Item = &'a String>,
    program: &HirProgram,
    callable: &HirCallable,
    globals: &BTreeMap<String, NodeId>,
    terms: &mut BTreeSet<DefeatTerm>,
) -> BTreeSet<HirValueKey> {
    let mut out = BTreeSet::new();
    for field in fields {
        match resolve_loop_value(field, program, callable, globals) {
            Some(value) => {
                out.insert(value);
            }
            None => {
                terms.insert(DefeatTerm::UnresolvedLoopValue(callable.id));
            }
        }
    }
    out
}

#[cfg(not(target_arch = "wasm32"))]
fn resolve_loop_value(
    name: &str,
    program: &HirProgram,
    callable: &HirCallable,
    globals: &BTreeMap<String, NodeId>,
) -> Option<HirValueKey> {
    for (index, param) in callable.params.iter().enumerate() {
        if param.name == name {
            return Some(HirValueKey::Param {
                callable: callable.id,
                index: index as u32,
            });
        }
    }
    if let Some(declaration) = globals.get(name).copied() {
        return Some(HirValueKey::Global { declaration });
    }
    find_local_binding(&callable.body.statements, name)
}

#[cfg(not(target_arch = "wasm32"))]
fn find_local_binding(stmts: &[HirStmt], name: &str) -> Option<HirValueKey> {
    stmts
        .iter()
        .find_map(|stmt| find_binding_in_stmt(stmt, name))
}

#[cfg(not(target_arch = "wasm32"))]
fn find_binding_in_stmt(stmt: &HirStmt, name: &str) -> Option<HirValueKey> {
    match &stmt.kind {
        HirStmtKind::Let {
            name: binding,
            names,
            ..
        } => let_binding_key(stmt.id, binding, names, name),
        HirStmtKind::Foreach { item, body, .. } => {
            if item == name {
                return Some(HirValueKey::ForeachItem { statement: stmt.id });
            }
            find_local_binding(body, name)
        }
        HirStmtKind::Block(body)
        | HirStmtKind::SyncBlock(body)
        | HirStmtKind::Guarded(_, body)
        | HirStmtKind::Mutex(body)
        | HirStmtKind::Defer(body) => find_local_binding(body, name),
        HirStmtKind::Match { arms, .. } => arms
            .iter()
            .find_map(|arm| find_local_binding(&arm.body, name)),
        _ => None,
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn let_binding_key(
    statement: NodeId,
    binding: &str,
    names: &[String],
    name: &str,
) -> Option<HirValueKey> {
    let index = if names.is_empty() {
        if binding == name { Some(0) } else { None }
    } else {
        names.iter().position(|candidate| candidate == name)
    }?;
    Some(HirValueKey::Let {
        statement,
        binding: index as u32,
    })
}

#[cfg(not(target_arch = "wasm32"))]
fn resolve_loop_bound(
    bound: &Bound,
    program: &HirProgram,
    callable: &HirCallable,
    globals: &BTreeMap<String, NodeId>,
    terms: &mut BTreeSet<DefeatTerm>,
) -> LoopBound {
    match bound {
        Bound::Literal(value) => LoopBound::Literal(*value),
        Bound::Field(name) => match resolve_loop_value(name, program, callable, globals) {
            Some(HirValueKey::Global { declaration }) => LoopBound::Global { declaration },
            Some(_) => {
                terms.insert(DefeatTerm::UnresolvedLoopBound(callable.id));
                LoopBound::Unknown
            }
            None => {
                terms.insert(DefeatTerm::UnresolvedLoopBound(callable.id));
                LoopBound::Unknown
            }
        },
        Bound::Const(name) => match program
            .const_exprs
            .iter()
            .find(|(candidate, _)| candidate == name)
        {
            Some((_, expr)) => LoopBound::Constant { value: expr.id },
            None => {
                terms.insert(DefeatTerm::UnresolvedLoopBound(callable.id));
                LoopBound::Unknown
            }
        },
        Bound::Init(name) => {
            let value = program
                .inits
                .iter()
                .find(|init| init.name == *name)
                .and_then(|init| init.value.as_ref().map(|expr| expr.id));
            LoopBound::Init { value }
        }
        Bound::Unknown(_) => {
            terms.insert(DefeatTerm::UnresolvedLoopBound(callable.id));
            LoopBound::Unknown
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hir::facts::FactView;
    use crate::hir::lower_program;
    use crate::hir::ownership::HirValueKey;
    use crate::hir::program::HirProgram;
    use crate::hir::range::{DifferenceConstraint, Divisibility, Interval};
    use crate::hir::stmt::HirStmtKind;

    fn parse(src: &str) -> Vec<crate::ast::TopLevel> {
        let tokens = crate::lexer::tokenize(src).expect("tokenize");
        let mut parser = crate::parser::Parser::new(tokens, src);
        parser.parse_program().expect("parse")
    }

    fn lower(src: &str) -> HirProgram {
        let mut program = lower_program(&parse(src));
        let universe = crate::type_universe::TypeUniverse::new();
        let graph = crate::casting::graph::CastingGraph::new();
        crate::hir::typing::annotate_types(&mut program, &universe, &graph);
        program
    }

    fn callable_id(program: &HirProgram, name: &str) -> DefId {
        program
            .callables
            .iter()
            .find(|callable| callable.name == name && callable.owner.is_none())
            .unwrap_or_else(|| panic!("missing callable {name}"))
            .id
    }

    fn let_key(program: &HirProgram, callable: &str, index: usize, binding: u32) -> HirValueKey {
        let stmt = &program
            .callables
            .iter()
            .find(|candidate| candidate.name == callable && candidate.owner.is_none())
            .unwrap_or_else(|| panic!("missing callable {callable}"))
            .body
            .statements[index];
        assert!(matches!(stmt.kind, HirStmtKind::Let { .. }));
        HirValueKey::Let {
            statement: stmt.id,
            binding,
        }
    }

    fn term_expr<'a>(program: &'a HirProgram, callable: &str) -> &'a HirExpr {
        let body = &program
            .callables
            .iter()
            .find(|candidate| candidate.name == callable && candidate.owner.is_none())
            .unwrap_or_else(|| panic!("missing callable {callable}"))
            .body;
        match &body.statements.last().expect("body").kind {
            HirStmtKind::Term(Some(expr)) => expr,
            other => panic!("expected term expr, got {other:?}"),
        }
    }

    #[test]
    fn fact_layer_is_deterministic_and_revision_bound() {
        let program = lower("defn f(x: Int) -> Int { let y: Int = x + 1; term y; };\n");
        let a = FactView::new(&program);
        let b = FactView::new(&program);
        assert_eq!(a.revision(), b.revision());
        assert_eq!(a.revision().to_string().len(), 64);
        assert_eq!(a.layer(), b.layer());
        assert_eq!(a.layer().stable_lines(), b.layer().stable_lines());
        assert_eq!(a.facts(), b.facts());
        assert!(a.layer().value_versions.latest.len() >= 2);
        assert!(
            a.layer()
                .aliases
                .keys()
                .all(|key| !format!("{key:?}").contains("\"x\"")
                    && !format!("{key:?}").contains("\"y\""))
        );

        let other_context = FactContext {
            target: Some("wasm32".to_string()),
            ..FactContext::default()
        };
        let other = FactView::with_context(&program, other_context);
        assert_ne!(a.revision(), other.revision());
        assert_ne!(a.layer(), other.layer());

        let id = callable_id(&program, "f");
        let FactStatus::Proven(record) = a.effects_for_callable(id) else {
            panic!("effect summary must be proven");
        };
        assert_eq!(record.id.revision, a.revision());
        assert_eq!(record.provenance.revision, a.revision());
        assert!(!other.is_current(&record.id));
        assert!(matches!(
            other.status_of(&record.id),
            FactStatus::Defeated(_)
        ));

        let changed_program = lower("defn f(x: Int) -> Int { let y: Int = x + 2; term y; };\n");
        let changed = FactView::new(&changed_program);
        assert_ne!(a.revision(), changed.revision());
        let changed_id = callable_id(&changed_program, "f");
        let FactStatus::Proven(changed_record) = changed.effects_for_callable(changed_id) else {
            panic!("changed effect summary");
        };
        assert!(!a.is_current(&changed_record.id));
        assert!(matches!(
            a.status_of(&changed_record.id),
            FactStatus::Defeated(_)
        ));
    }

    #[test]
    fn address_escape_invalidates_ownership_and_records_alias() {
        let program = lower("defn f() -> Int { let x: Int = 1; let p: Int = &x; term x; };\n");
        let view = FactView::new(&program);
        let x_key = let_key(&program, "f", 0, 0);
        let p_key = let_key(&program, "f", 1, 0);

        let x_old = ValueVersion {
            value: x_key.clone(),
            generation: 0,
        };
        let FactStatus::Proven(old_record) = view.ownership(&x_old) else {
            panic!("initial ownership fact must exist");
        };
        assert_eq!(old_record.value().unwrap().class, HirOwnershipClass::Owned);
        assert!(!old_record.value().unwrap().escaped);
        assert!(!view.is_current(&old_record.id));

        let current = view.current_version(&x_key).expect("x generation");
        assert_eq!(current.generation, 1);
        let FactStatus::Proven(record) = view.ownership_at_current(&x_key) else {
            panic!("escaped ownership fact must exist");
        };
        let ownership = record.value().unwrap();
        assert!(ownership.escaped);
        assert_ne!(ownership.class, HirOwnershipClass::Owned);
        assert!(matches!(
            view.alias_at_current(&x_key),
            FactStatus::Proven(alias) if alias.value().is_some_and(|fact| fact.escaped)
        ));

        assert!(matches!(
            view.range_at_current(&x_key),
            FactStatus::Defeated(terms)
                if terms.contains(&DefeatTerm::AddressEscape(x_key.clone()))
        ));
        let FactStatus::Proven(p_alias) = view.alias_at_current(&p_key) else {
            panic!("pointer alias fact must exist");
        };
        let AliasStatus::MayAlias(targets) = &p_alias.value().unwrap().status else {
            panic!("address-of must record a may-alias edge");
        };
        assert!(targets.contains(&current));

        // Forced-failure control: if escape were skipped, the latest x
        // generation would still be generation 0 and this assertion fails.
        assert_eq!(view.current_version(&x_key).unwrap().generation, 1);
    }

    #[test]
    fn effects_inherit_direct_callees_and_unknown_calls_defeat_purity() {
        let program = lower(
            "defn pure() -> Int { term 1; };\n\
             defn calls_pure() -> Int { term pure(); };\n\
             defn calls_unknown() -> Int { term mystery(); };\n",
        );
        let view = FactView::new(&program);
        let pure = callable_id(&program, "pure");
        let calls_pure = callable_id(&program, "calls_pure");
        let calls_unknown = callable_id(&program, "calls_unknown");

        assert!(matches!(
            view.purity_for_callable(pure),
            FactStatus::Proven(true)
        ));
        assert!(matches!(
            view.purity_for_callable(calls_pure),
            FactStatus::Proven(true)
        ));
        let call = term_expr(&program, "calls_unknown");
        let HirExprKind::Call { .. } = &call.kind else {
            panic!("expected call expression");
        };
        match view.purity_for_callable(calls_unknown) {
            FactStatus::Defeated(terms) => {
                assert!(terms.contains(&DefeatTerm::UnknownEffectAt(call.id)));
            }
            other => panic!("unknown call must defeat purity, got {other:?}"),
        }
    }

    #[test]
    fn effects_record_global_reads_and_writes() {
        let program = lower(
            "let g: Int = 0;\n\
             defn update() -> Int { g = 7; term g; };\n",
        );
        let view = FactView::new(&program);
        let id = callable_id(&program, "update");
        let global = program
            .globals
            .iter()
            .find(|global| global.name == "g")
            .expect("global g");
        let FactStatus::Proven(record) = view.effects_for_callable(id) else {
            panic!("effect summary");
        };
        let summary = record.value().unwrap();
        assert!(summary.writes.contains(&MemoryAccess::Global {
            declaration: global.node
        }));
        assert!(summary.reads.contains(&MemoryAccess::Global {
            declaration: global.node
        }));
        assert!(summary.observable);
    }

    #[test]
    fn indirect_reads_preserve_pointer_and_pointee_effects() {
        let program = lower(
            "let p: Ptr<Int>;
             defn indirect(q: Ptr<Int>) -> Int { term *q; };
             defn forwarded() -> Int { term indirect(p); };
             defn indexed() -> Int { term p[0]; };
             defn assign() { p[0] = 4; };
             defn direct(q: Int) -> Int { term q; };",
        );
        let view = FactView::new(&program);
        let pointer = MemoryAccess::Global {
            declaration: program.globals[0].node,
        };
        for name in ["indirect", "forwarded", "indexed", "assign", "direct"] {
            let id = callable_id(&program, name);
            let FactStatus::Proven(record) = view.effects_for_callable(id) else {
                panic!("missing effects for {name}");
            };
            let effects = record.value().unwrap();
            let param = MemoryAccess::Param {
                callable: id,
                index: 0,
            };
            let binding = if matches!(name, "indirect" | "direct") {
                &param
            } else {
                &pointer
            };
            assert!(effects.reads.contains(binding), "{name}: {effects:?}");
            assert_eq!(
                effects.reads.contains(&MemoryAccess::Unknown),
                matches!(name, "indirect" | "forwarded" | "indexed"),
                "{name}: {effects:?}"
            );
            if name == "assign" {
                assert_eq!(effects.writes, BTreeSet::from([MemoryAccess::Unknown]));
            }
        }
    }

    #[test]
    fn indirect_reads_survive_rebinding_and_recursive_argument_permutations() {
        let program = lower(
            "let p: Ptr<Int>;
             defn leaf(x: Ptr<Int>) -> Int { term *x; }
             defn rebound(y: Ptr<Int>) -> Int { y = p; term leaf(y); }
             defn turn(a: Ptr<Int>, b: Ptr<Int>, stop: Bool) -> Int {
                 when stop { term rebound(b); }
                 term turn(b, a, true);
             }",
        );
        let view = FactView::new(&program);
        let foreign = MemoryAccess::Param {
            callable: callable_id(&program, "leaf"),
            index: 0,
        };
        let global = MemoryAccess::Global {
            declaration: program.globals[0].node,
        };
        for name in ["rebound", "turn"] {
            let FactStatus::Proven(record) = view.effects_for_callable(callable_id(&program, name))
            else {
                panic!("missing effects for {name}");
            };
            let reads = &record.value().unwrap().reads;
            assert!(
                reads.contains(&foreign)
                    && reads.contains(&global)
                    && reads.contains(&MemoryAccess::Unknown),
                "{name}: {reads:?}"
            );
        }
    }

    #[test]
    fn reactor_identity_covers_guard_update_and_target() {
        let program = lower(
            "let count: Int = 0; let limit: Int = 8;
            node tick [count < limit][true] { count = count + 1; term; };",
        );
        let layer = build_fact_layer(&program, Default::default());
        let tick = &program.callables[0];
        let pre = &tick.contract.as_ref().unwrap().pre;
        let HirExprKind::Binary { left, right, .. } = &pre.kind else {
            panic!("guard")
        };
        let HirStmtKind::Assign(lhs, rhs) = &tick.body.statements[0].kind else {
            panic!("update")
        };
        let HirExprKind::Binary { left: read, .. } = &rhs.kind else {
            panic!("step")
        };
        assert!(matches!(layer.loop_fact(tick.id), FactStatus::Proven(_)));
        let uses = &layer.value_versions.expression_uses;
        for (expr, idx) in [
            (lhs, 0),
            (left.as_ref(), 0),
            (read.as_ref(), 0),
            (right.as_ref(), 1),
        ] {
            let value = HirValueKey::Global {
                declaration: program.globals[idx].node,
            };
            assert_eq!(
                uses.get(&expr.id).map(|v| &v.value),
                Some(&value),
                "{expr:?}"
            );
            let mut broken = layer.clone();
            broken.value_versions.expression_uses.remove(&expr.id);
            build_loop_domain(&program, &mut broken);
            assert!(
                matches!(broken.loop_fact(tick.id), FactStatus::Defeated(_)),
                "missing {expr:?}"
            );
            let mut wrong = uses[&expr.id].clone();
            wrong.value = HirValueKey::Global {
                declaration: program.globals[1 - idx].node,
            };
            broken.value_versions.expression_uses.insert(expr.id, wrong);
            build_loop_domain(&program, &mut broken);
            assert!(
                matches!(broken.loop_fact(tick.id), FactStatus::Defeated(_)),
                "misbound {expr:?}"
            );
        }
    }

    #[test]
    fn composite_global_writes_record_the_storage_root() {
        let program = lower(
            "let a: Int[4];\n\
             let g: Int = 1;\n\
             defn update(i: Int) -> Int { a[i] = g; term a[0]; };\n",
        );
        let view = FactView::new(&program);
        let id = callable_id(&program, "update");
        let array = program
            .globals
            .iter()
            .find(|global| global.name == "a")
            .expect("global a");
        let FactStatus::Proven(record) = view.effects_for_callable(id) else {
            panic!("effect summary");
        };
        let summary = record.value().unwrap();
        assert!(summary.writes.contains(&MemoryAccess::Global {
            declaration: array.node
        }));
        assert!(summary.reads.contains(&MemoryAccess::Global {
            declaration: array.node
        }));
        assert!(!summary.writes.contains(&MemoryAccess::Unknown));
        assert!(summary.observable);
    }

    #[test]
    fn writes_create_versions_and_branch_joins_defeat_ranges() {
        let program = lower(
            "defn f(flag: Int) -> Int {\n\
             let x: Int = 1;\n\
             let y: Int = x + 2;\n\
             x = 9;\n\
             when flag == 0 { x = 2; };\n\
             term y;\n\
             };\n",
        );
        let view = FactView::new(&program);
        let x_key = let_key(&program, "f", 0, 0);
        let y_key = let_key(&program, "f", 1, 0);

        let old_x = ValueVersion {
            value: x_key.clone(),
            generation: 0,
        };
        let FactStatus::Proven(old_range) = view.range(&old_x) else {
            panic!("initial x range");
        };
        assert_eq!(
            old_range.value().map(|fact| fact.interval),
            Some(Interval::point(1))
        );
        assert!(!view.is_current(&old_range.id));

        let FactStatus::Proven(y_range) = view.range_at_current(&y_key) else {
            panic!("y range");
        };
        let y_fact = y_range.value().expect("proven y fact");
        assert_eq!(y_fact.interval, Interval::point(3));
        assert_eq!(
            y_fact.differences.get(&old_x),
            Some(&DifferenceConstraint::exact(2))
        );

        let current_x = view.current_version(&x_key).expect("current x");
        assert!(current_x.generation >= 2);
        match view.range_at_current(&x_key) {
            FactStatus::Defeated(terms) => {
                assert!(
                    terms
                        .iter()
                        .any(|term| matches!(term, DefeatTerm::BranchJoin(_)))
                );
            }
            other => panic!("branch join must defeat range, got {other:?}"),
        }
        assert!(matches!(
            view.status_of(&old_range.id),
            FactStatus::Defeated(_)
        ));
    }

    #[test]
    fn guarded_shadow_identity_keeps_the_prior_outer_write() {
        let program = lower(
            r#"defn f(v: Int) -> Int {
                let x: Int = 1;
                x = 3;
                when v == 0 {
                    let x: Int = x;
                    let copy: Int = x;
                };
                term x;
            };"#,
        );
        let statements = &program.callables[0].body.statements;
        let HirStmtKind::Guarded(_, body) = &statements[2].kind else {
            panic!("guard");
        };
        let layer = build_fact_layer(&program, FactContext::default());
        let uses = &layer.value_versions.expression_uses;
        let initializer = |index: usize| {
            let HirStmtKind::Let { expr: Some(e), .. } = &body[index].kind else {
                panic!("initialized local");
            };
            &uses[&e.id]
        };
        let exit = &uses[&term_expr(&program, "f").id];
        assert_eq!(exit.value, let_key(&program, "f", 0, 0));
        assert_eq!(exit, initializer(0));
        assert_ne!(exit.generation, 0);
        assert_eq!(
            initializer(1).value,
            HirValueKey::Let {
                statement: body[0].id,
                binding: 0,
            }
        );
    }

    #[test]
    fn conditional_reset_does_not_prove_a_loop_exit_range() {
        let program = lower(
            r#"defn f(n: Int) -> Int {
                let carried: Int = 10;
                foreach i in 0..n {
                    let seen: Int = carried;
                    when i > 0 { carried = 0; };
                };
                term carried;
            };"#,
        );
        let HirStmtKind::Foreach { body, .. } = &program.callables[0].body.statements[1].kind
        else {
            panic!("foreach");
        };
        let HirStmtKind::Let {
            expr: Some(read), ..
        } = &body[0].kind
        else {
            panic!("read before the conditional reset");
        };
        let layer = build_fact_layer(&program, FactContext::default());
        let uses = &layer.value_versions.expression_uses;
        let header = &uses[&read.id];
        let exit = &uses[&term_expr(&program, "f").id];
        assert_eq!(header.value, let_key(&program, "f", 0, 0));
        assert_eq!(exit.value, header.value);
        assert_ne!(header, exit);
        assert!(!layer.range(header).is_proven());
        assert!(!layer.range(exit).is_proven());
    }

    #[test]
    fn foreach_header_joins_outer_writes_by_binding_identity() {
        let program = lower(
            r#"defn f(y: Int) -> Int {
                let carried: Int = 0;
                let stable: Int = 1;
                foreach i in 0..carried {
                    when carried < 0 { trap; };
                    when stable < 0 { trap; };
                    foreach j in 0..2 {
                        let stable: Int = 2;
                        stable = y;
                        carried = y;
                    };
                };
                term carried;
            };"#,
        );
        let candidates = &program.callables[0].body.statements;
        let HirStmtKind::Foreach { body, list, .. } = &candidates[2].kind else {
            panic!("outer foreach");
        };
        let HirExprKind::Range { end, .. } = &list.kind else {
            panic!("iteration range");
        };
        let guard_use = |index: usize| {
            let HirStmtKind::Guarded(condition, _) = &body[index].kind else {
                panic!("guard");
            };
            let HirExprKind::Binary { left, .. } = &condition.kind else {
                panic!("comparison");
            };
            left.id
        };

        let layer = build_fact_layer(&program, FactContext::default());
        let uses = &layer.value_versions.expression_uses;
        let preheader = &uses[&end.id];
        let carried = &uses[&guard_use(0)];
        let stable = &uses[&guard_use(1)];
        assert_eq!(carried.value, let_key(&program, "f", 0, 0));
        assert_eq!(preheader.value, carried.value);
        assert_ne!(preheader, carried);
        assert_eq!(preheader.generation, 0);
        assert!(layer.range(preheader).is_proven());
        assert_eq!(
            layer.range(carried),
            FactStatus::Defeated(BTreeSet::from([DefeatTerm::LoopJoin(
                carried.value.clone()
            )]))
        );
        assert_eq!(stable.value, let_key(&program, "f", 1, 0));
        assert_eq!(stable.generation, 0, "inner write only changes the shadow");
        assert!(layer.range(stable).is_proven());
        let exit = &uses[&term_expr(&program, "f").id];
        assert_eq!(exit.value, carried.value);
        assert_ne!(exit, carried);
        assert!(!layer.range(exit).is_proven());
    }

    #[test]
    fn progress_requires_one_update_toward_the_guard_bound() {
        for (guard, update, expected) in [
            ("count < 8", "count = count + 1;", true),
            ("count > 0", "count = count - 2;", true),
            ("count < 8", "count = count - 1;", false),
            ("count > 0", "count = count + 1;", false),
            ("count < 8", "count = count + 1; count = 0;", false),
            ("count < 8", "count = 0; count = count + 1;", false),
            (
                "count < 8",
                "count = count + 1; when count > 6 { count = 0; };",
                false,
            ),
            ("count != 1", "count = count - 2;", false),
            ("count >= 0", "count = count & (count - 1);", false),
            ("count != 0", "count = count & (count - 1);", true),
        ] {
            let program = lower(&format!(
                "let count: Int = 4; node tick [{guard}][true] {{ {update} term; }};"
            ));
            let view = FactView::new(&program);
            let fact = view.loop_fact(callable_id(&program, "tick"));
            assert_eq!(
                matches!(fact, FactStatus::Proven(_)),
                expected,
                "{guard} {update} {fact:?}"
            );
        }
    }

    #[test]
    fn shadowed_counter_does_not_prove_global_progress() {
        let program = lower(
            "let count: Int = 0;
             node tick [count < 8][true] { let count: Int = 100; count = count + 1; term; };",
        );
        let view = FactView::new(&program);
        let id = callable_id(&program, "tick");
        let fact = view.loop_fact(id);
        assert!(matches!(fact, FactStatus::Defeated(_)), "{fact:?}");
    }

    #[test]
    fn loop_domain_is_typed_and_bound_writes_defeat_the_fact() {
        let program = lower(
            "let count: Int = 0;\n\
             let bound: Int = 8;\n\
             node tick [count < bound][true] { count = count + 1; term; };\n",
        );
        let view = FactView::new(&program);
        let id = callable_id(&program, "tick");
        let status = view.loop_fact(id);
        let FactStatus::Proven(record) = status else {
            panic!("expected a proven loop fact, got {status:?}");
        };
        let fact = record.value().unwrap();
        assert!(matches!(fact.counter, Some(HirValueKey::Global { .. })));
        assert!(matches!(fact.bound, LoopBound::Global { .. }));
        assert_eq!(fact.direction, LoopDirection::Increasing);
        assert!(fact.counter_only_writes);

        let mutated_bound = lower(
            "let count: Int = 0;\n\
             let bound: Int = 8;\n\
             node tick [count < bound][true] { count = count + 1; bound = 9; term; };\n",
        );
        let mutated_view = FactView::new(&mutated_bound);
        let id = callable_id(&mutated_bound, "tick");
        match mutated_view.loop_fact(id) {
            FactStatus::Defeated(terms) => {
                assert!(terms.contains(&DefeatTerm::LoopBoundWritten(id)));
            }
            other => panic!("mutated loop bound must defeat the fact, got {other:?}"),
        }

        let unknown_call = lower(
            "let count: Int = 0;\n\
             let bound: Int = 8;\n\
             node tick [count < bound][true] { count = count + 1; mystery(); term; };\n",
        );
        let unknown_view = FactView::new(&unknown_call);
        let id = callable_id(&unknown_call, "tick");
        match unknown_view.loop_fact(id) {
            FactStatus::Defeated(terms) => {
                assert!(
                    terms
                        .iter()
                        .any(|term| matches!(term, DefeatTerm::UnknownEffectAt(_)))
                );
            }
            other => panic!("unknown call must defeat the loop fact, got {other:?}"),
        }

        let unbounded = lower(
            "let count: Int = 0;\n\
             node tick [count < 8][true] { term; };\n",
        );
        let unbounded_view = FactView::new(&unbounded);
        let id = callable_id(&unbounded, "tick");
        assert!(matches!(
            unbounded_view.loop_fact(id),
            FactStatus::Defeated(_)
        ));
    }

    #[test]
    fn unknown_call_escapes_argument_ownership_and_range() {
        let program =
            lower("defn f() -> Int { let x: Int = 5; let y: Int = mystery(x); term y; };\n");
        let view = FactView::new(&program);
        let x_key = let_key(&program, "f", 0, 0);
        let current = view.current_version(&x_key).expect("x generation");
        assert_eq!(current.generation, 1);
        let FactStatus::Proven(ownership) = view.ownership_at_current(&x_key) else {
            panic!("escaped argument ownership");
        };
        assert!(ownership.value().unwrap().escaped);
        assert_ne!(ownership.value().unwrap().class, HirOwnershipClass::Owned);
        assert!(matches!(
            view.range_at_current(&x_key),
            FactStatus::Defeated(terms)
                if terms.contains(&DefeatTerm::AddressEscape(x_key.clone()))
        ));
    }

    #[test]
    fn forwarded_parameter_writes_follow_actuals_through_calls() {
        let program = lower(
            "defn bump(p: Int) -> Int { p = p + 1; term p; };
             defn relay(a: Int, b: Int) -> Int { term bump(b); };
             defn outer(x: Int, y: Int) -> Int { term relay(y, x); };
             defn caller() -> Int {
                 let left: Int = 1; let right: Int = 2;
                 term outer(left, right);
             };",
        );
        let view = FactView::new(&program);
        let left = let_key(&program, "caller", 0, 0);
        let right = let_key(&program, "caller", 1, 0);
        assert!(
            matches!(view.range_at_current(&left), FactStatus::Defeated(terms)
            if terms.contains(&DefeatTerm::AddressEscape(left.clone())))
        );
        assert!(view.range_at_current(&right).is_proven());
        for (name, index) in [("bump", 0), ("relay", 1), ("outer", 0)] {
            let callable = callable_id(&program, name);
            let FactStatus::Proven(record) = view.effects_for_callable(callable) else {
                panic!("missing effects for {name}");
            };
            assert_eq!(
                record.value().unwrap().writes,
                BTreeSet::from([MemoryAccess::Param { callable, index }]),
                "{name}"
            );
        }
    }

    #[test]
    fn convergence_requires_the_increment_to_reach_the_guard_binding() {
        for (body, expected) in [
            ("count = count + 1;", true),
            ("let count: Int = 0; count = count + 1;", false),
            ("let other: Int = 0; count = count + 1;", true),
            ("count = (count + 1) - step;", false),
            ("count = (count + 3) - 2;", true),
        ] {
            let src = format!(
                "let step: Int = 1; let count: Int = 0; node tick [count < 8][true] {{ {body} term; }};"
            );
            let items = crate::parser::Parser::new(crate::lexer::tokenize(&src).unwrap(), &src)
                .parse_program()
                .unwrap();
            let ast = crate::analysis::transition_graph::ReactorTransitionGraph::build(
                &items,
                &None,
                &[],
            );
            assert_eq!(ast.nodes[0].bounded_pre.is_some(), expected, "{body}");
            let program = crate::hir::lower_program(&items);
            let graph = HirReactorTransitionGraph::build(&program, None, &[]);
            assert_eq!(graph.nodes.len(), 1);
            let convergence = crate::hir::loop_shape::program_convergence(&program, &graph, false);
            assert_eq!(convergence.has_natural_exit, expected, "{body}");
            assert_eq!(
                build_loop_shapes(&program, &graph, 1).contains_key("tick"),
                expected,
                "{body}"
            );
        }
    }

    #[test]
    fn forwarded_writes_union_repeated_calls_and_recursive_permutations() {
        let program = lower(
            "let shared: Int = 0;
             defn bump(p: Int) -> Int { p = p + 1; term p; };
             defn both(a: Int, b: Int) -> Int { let n: Int = bump(b); term bump(a); };
             defn rotate(a: Int, b: Int) -> Int { a = 1; term rotate(b, a); };
             defn save() -> Int { term bump(shared); };
             defn opaque(a: Int) -> Int { term bump(a + 1); };",
        );
        let view = FactView::new(&program);
        let writes = |name| {
            let FactStatus::Proven(record) = view.effects_for_callable(callable_id(&program, name))
            else {
                panic!("missing effects for {name}");
            };
            record.value().unwrap().writes.clone()
        };
        for name in ["both", "rotate"] {
            let callable = callable_id(&program, name);
            assert_eq!(
                writes(name),
                BTreeSet::from([0, 1].map(|index| MemoryAccess::Param { callable, index }))
            );
        }
        assert_eq!(
            writes("save"),
            BTreeSet::from([MemoryAccess::Global {
                declaration: program.globals[0].node
            }])
        );
        assert_eq!(writes("opaque"), BTreeSet::from([MemoryAccess::Unknown]));
    }

    #[test]
    fn range_pattern_effects_include_both_bounds() {
        let program = lower(
            "defn sample(x: Int, lo: Int, hi: Int) -> Int { term match x { 0 | lo..=hi => 1, _ => 0 }; }",
        );
        let view = FactView::new(&program);
        let callable = callable_id(&program, "sample");
        let FactStatus::Proven(record) = view.effects_for_callable(callable) else {
            panic!("missing range effects")
        };
        let reads = &record.value().unwrap().reads;
        for index in 0..3 {
            assert!(
                reads.contains(&MemoryAccess::Param { callable, index }),
                "{index}: {reads:?}"
            );
        }
    }

    #[test]
    fn address_exposure_survives_overwrite_and_earlier_match_arm() {
        for body in [
            "let p: Ptr<Int> = &x; x = 9; *p = 4;",
            "match flag { true => { retain(&x); }, false => { x = 2; } }; x = 9; touch();",
            "when flag { retain(&x); x = 2; } x = 9; touch();",
            "foreach i in 0..3 { retain(&x); x = 2; } x = 9; touch();",
        ] {
            let program = lower(&format!(
                "defn run(flag: Bool) -> Int {{ let x: Int = 1; {body} term x; }}"
            ));
            let view = FactView::new(&program);
            let x = let_key(&program, "run", 0, 0);
            assert!(
                matches!(view.range_at_current(&x), FactStatus::Defeated(_)),
                "{body}"
            );
            assert!(
                matches!(view.ownership_at_current(&x), FactStatus::Proven(record)
                if record.value().unwrap().escaped),
                "{body}"
            );
        }
    }

    #[test]
    fn aliased_actuals_keep_the_target_exposed_after_a_join() {
        let program = lower(
            "defn put(a: Ptr<Int>, b: Ptr<Int>, n: Int) { *a = n; }
             defn run(flag: Bool) -> Int {
                 let x: Int[2]; let y: Int = 42;
                 let p: Ptr<Int> = &x[0]; let q: Ptr<Int> = p;
                 when flag { q = &x[1]; }
                 put(p, q, y); term y;
             }",
        );
        let view = FactView::new(&program);
        for slot in [0, 2, 3] {
            let key = let_key(&program, "run", slot, 0);
            assert!(
                matches!(view.ownership_at_current(&key), FactStatus::Proven(record)
                if record.value().unwrap().escaped),
                "{key:?}"
            );
        }
        let y = let_key(&program, "run", 1, 0);
        assert_eq!(prove_range(&view, &y).interval, Interval::point(42));
    }

    #[test]
    fn pointee_writes_preserve_unrelated_actuals_across_direct_calls() {
        for (body, stable) in [
            ("*p = 7;", true),
            ("p[0] = 7;", true),
            ("when flag { put(p, n, false); } *p = 7;", true),
            ("n = 9; *p = 7;", false),
            ("when flag { *p = 3; } *p = 7;", true),
            ("when flag { p = other; } *p = 7;", false),
            ("foreach i in 0..3 { *p = 7; p = other; }", false),
            ("opaque(p); *p = 7;", false),
        ] {
            let program = lower(&format!(
                "let other: Ptr<Int>;
                 defn put(p: Ptr<Int>, n: Int, flag: Bool) {{ {body} }}
                 defn relay(n: Int, p: Ptr<Int>) {{ put(p, n, true); }}
                 defn run() -> Int {{
                    let x: Int[2]; let y: Int = 2; let q: Ptr<Int> = &x[0];
                    relay(y, q); term y;
                 }}"
            ));
            let view = FactView::new(&program);
            let x = let_key(&program, "run", 0, 0);
            let y = let_key(&program, "run", 1, 0);
            assert!(
                matches!(view.ownership_at_current(&x), FactStatus::Proven(record)
                if record.value().unwrap().escaped),
                "{body}"
            );
            assert_eq!(view.range_at_current(&y).is_proven(), stable, "{body}");
            let FactStatus::Proven(effects) =
                view.effects_for_callable(callable_id(&program, "relay"))
            else {
                panic!("missing effects")
            };
            assert!(
                effects
                    .value()
                    .unwrap()
                    .writes
                    .contains(&MemoryAccess::Unknown)
            );
        }
    }

    #[test]
    fn only_a_fresh_overwrite_after_the_final_borrow_recovers_a_range() {
        for (body, expected) in [
            ("let seen: Int = *q; x = 9;", true),
            ("let seen: Int = *q; x = 9; let later: Int = *p;", false),
            ("x = 9; let seen: Int = *q;", false),
            ("let seen: Int = *q;", false),
            ("retain(q); x = 9;", false),
            ("let slot = &q; x = 9;", false),
            ("when flag { retain(p); } x = 9;", false),
            ("foreach i in 0..2 { x = 9; let seen: Int = *q; }", false),
            ("x = 4; let seen: Int = *q; x = 9;", true),
        ] {
            let program = lower(&format!(
                "defn run(flag: Bool) -> Int {{
                    let x: Int = 1; let p: Ptr<const Int> = &x;
                    let q: Ptr<const Int> = p; {body} term x;
                }}"
            ));
            let view = FactView::new(&program);
            let x = let_key(&program, "run", 0, 0);
            assert_eq!(view.range_at_current(&x).is_proven(), expected, "{body}");
            if expected {
                assert_eq!(prove_range(&view, &x).interval, Interval::point(9));
            }
        }
    }

    #[test]
    fn structured_borrows_retire_only_after_the_last_enclosing_statement() {
        for (body, recover) in [
            ("when flag { let seen: Int = *q; } x = 9;", true),
            (
                "when flag { let seen: Int = *q; } x = 9; let later = *p;",
                false,
            ),
            (
                "match flag { true => { let seen = *q; }, false => { let seen = *p; } }; x = 9;",
                true,
            ),
            (
                "match flag { true => { retain(q); }, false => { let seen = *p; } }; x = 9;",
                false,
            ),
            ("foreach i in 0..0 { let seen = *q; } x = 9;", true),
            (
                "foreach i in 0..3 { when flag { let r = q; let seen = *r + i; } } x = 9;",
                true,
            ),
            ("foreach i in 0..3 { let seen = *q; x = 9; }", false),
            ("foreach i in 0..3 { x = 9; let seen = *q; }", false),
            (
                "foreach i in 0..3 { let seen = *q; } x = 9; when flag { let later = *p; }",
                false,
            ),
            ("when flag { q = p; } x = 9;", false),
            ("when flag { let r = p; } x = 9; let seen = *r;", false),
            ("when flag { let q = 3; } x = 9;", false),
            ("foreach i in 0..3 { retain(q); } x = 9;", false),
        ] {
            let program = lower(&format!(
                "defn run(flag: Bool) -> Int {{
                    let x: Int = 1; let p: Ptr<const Int> = &x;
                    let q: Ptr<const Int> = p; {body} term x;
                }}"
            ));
            let view = FactView::new(&program);
            let x = let_key(&program, "run", 0, 0);
            assert_eq!(view.range_at_current(&x).is_proven(), recover, "{body}");
            if recover {
                assert_eq!(prove_range(&view, &x).interval, Interval::point(9));
            }
        }
    }

    #[test]
    fn loop_backedge_keeps_inner_writes_exposed_until_exit() {
        let program = lower(
            "defn run(n: Int) -> Int {
                let x: Int = 1; let p = &x;
                foreach i in 0..n { let seen = *p; x = 7; }
                x = 9; term x;
            }",
        );
        let view = FactView::new(&program);
        let x = let_key(&program, "run", 0, 0);
        let exit = view.current_version(&x).unwrap();
        assert!(exit.generation >= 4);
        for generation in 1..exit.generation {
            let version = ValueVersion {
                value: x.clone(),
                generation,
            };
            assert!(
                matches!(view.range(&version), FactStatus::Defeated(_)),
                "{version}"
            );
        }
        assert_eq!(prove_range(&view, &x).interval, Interval::point(9));
    }

    #[test]
    fn borrows_created_in_scopes_and_used_in_headers_obey_the_join() {
        for (body, recover) in [
            ("when n > 0 { let p = &x; let seen = *p; } x = 9;", true),
            (
                "foreach i in 0..n { let p = &x; let seen = *p; } x = 9;",
                true,
            ),
            (
                "match n { 0 => { let p = &x; }, _ => { x = 2; } }; x = 9;",
                true,
            ),
            (
                "let p = &x; x = 9; match n { 0 when *p == 1 => { x = 3; }, _ => {} };",
                false,
            ),
            (
                "let p = &x; match n { 0 when *p == 1 => { x = 3; }, _ => {} }; x = 9;",
                true,
            ),
            (
                "let p = &x; match n { y => { let seen = *p; } }; x = 9;",
                false,
            ),
            ("let p = &x; x = 9; when *p == 1 { let y = n; }", false),
            (
                "let p = &x; x = 9; foreach i in 0..(*p) { let y = i; }",
                false,
            ),
            ("let p = &x; foreach p in 0..n { let y = p; } x = 9;", false),
            ("let p = &x; foreach i in 0..n { break; } x = 9;", false),
        ] {
            let program = lower(&format!(
                "defn run(n: Int) -> Int {{ let x: Int = 1; {body} term x; }}"
            ));
            let view = FactView::new(&program);
            let x = let_key(&program, "run", 0, 0);
            assert_eq!(view.range_at_current(&x).is_proven(), recover, "{body}");
        }
    }

    #[test]
    fn final_reads_in_one_expression_retire_each_root_independently() {
        let program = lower(
            "defn run() -> Int {
                let x: Int = 1; let y: Int = 2;
                let p: Ptr<const Int> = &x; let q: Ptr<const Int> = &y;
                let seen: Int = *p + *q; x = 7; y = 8; term seen + x + y;
            }",
        );
        let view = FactView::new(&program);
        for (slot, expected) in [(0, 7), (1, 8)] {
            let key = let_key(&program, "run", slot, 0);
            assert_eq!(prove_range(&view, &key).interval, Interval::point(expected));
        }
    }

    #[test]
    fn local_pointer_copies_forward_pointee_but_never_binding_writes() {
        for (body, stable) in [
            ("*r = n;", true),
            ("p = other; put(n, r);", false),
            ("put(n, r);", true),
            ("when flag { put(n, r); }", true),
            ("when flag { r = other; } put(n, r);", false),
            ("foreach i in 0..2 { put(n, r); r = other; }", false),
            ("replace(r); put(n, r);", false),
            ("opaque(q); put(n, r);", false),
        ] {
            let program = lower(&format!(
                "let other: Ptr<Int>;
                 defn replace(a: Ptr<Int>) {{ a = other; }}
                 defn put(n: Int, a: Ptr<Int>) {{ *a = n; }}
                 defn relay(p: Ptr<Int>, n: Int, flag: Bool) {{
                     let q: Ptr<Int> = p; let r: Ptr<Int> = q; {body}
                 }}
                 defn run() -> Int {{
                    let x: Int[2]; let y: Int = 42; let a: Ptr<Int> = &x[0];
                    relay(a, y, true); term y;
                 }}"
            ));
            let view = FactView::new(&program);
            let y = let_key(&program, "run", 1, 0);
            assert_eq!(view.range_at_current(&y).is_proven(), stable, "{body}");
            let FactStatus::Proven(record) =
                view.effects_for_callable(callable_id(&program, "relay"))
            else {
                panic!("missing relay")
            };
            assert!(
                record
                    .value()
                    .unwrap()
                    .writes
                    .contains(&MemoryAccess::Unknown)
            );
        }
    }

    #[test]
    fn known_callee_param_write_invalidates_caller_argument() {
        let program = lower(
            "defn bump(p: Int) -> Int { p = p + 1; term p; };\n\
             defn caller() -> Int { let x: Int = 1; let y: Int = bump(x); term y; };\n",
        );
        let view = FactView::new(&program);
        let x_key = let_key(&program, "caller", 0, 0);
        let current = view.current_version(&x_key).expect("caller x generation");
        assert_eq!(current.generation, 1);
        let FactStatus::Proven(ownership) = view.ownership_at_current(&x_key) else {
            panic!("caller argument ownership");
        };
        assert!(ownership.value().unwrap().escaped);
        assert_ne!(ownership.value().unwrap().class, HirOwnershipClass::Owned);
        assert!(matches!(
            view.range_at_current(&x_key),
            FactStatus::Defeated(terms)
                if terms.contains(&DefeatTerm::AddressEscape(x_key.clone()))
        ));
        let callee = callable_id(&program, "bump");
        let FactStatus::Proven(record) = view.effects_for_callable(callee) else {
            panic!("bump effect summary");
        };
        assert!(
            record
                .value()
                .unwrap()
                .writes
                .contains(&MemoryAccess::Param {
                    callable: callee,
                    index: 0,
                })
        );
    }

    #[test]
    fn release_invalidates_ownership_and_range() {
        use crate::hir::ids::NodeId;
        use crate::hir::stmt::{HirStmt, HirStmtKind, StorageKind};

        let mut program = lower("defn f() -> Int { let x: Int = 7; term x; };\n");
        program.callables[0].body.statements.insert(
            1,
            HirStmt {
                id: NodeId(9000),
                span: None,
                kind: HirStmtKind::ReleaseOwned {
                    storage: StorageKind::Str,
                    name: "x".to_string(),
                },
            },
        );
        let view = FactView::new(&program);
        let x_key = let_key(&program, "f", 0, 0);
        let FactStatus::Proven(ownership) = view.ownership_at_current(&x_key) else {
            panic!("released ownership");
        };
        let ownership = ownership.value().unwrap();
        assert_eq!(ownership.class, HirOwnershipClass::Consumed);
        assert!(ownership.escaped);
        assert!(matches!(
            view.range_at_current(&x_key),
            FactStatus::Defeated(terms)
                if terms.contains(&DefeatTerm::WriteToValue(x_key.clone()))
        ));
    }

    #[test]
    fn consumer_registry_only_records_registered_current_proven_facts() {
        let program = lower("defn f() -> Int { let x: Int = 1; term x; };\n");
        let view = FactView::new(&program);
        let id = callable_id(&program, "f");
        let FactStatus::Proven(record) = view.effects_for_callable(id) else {
            panic!("effect fact");
        };
        let consumer = ConsumerId::new("test-consumer");
        let mut registry = ConsumerRegistry::new(view.revision());
        assert_eq!(
            view.consume(&mut registry, &consumer, &record.id, "effect:test"),
            ConsumeOutcome::Unregistered
        );
        registry.register(consumer.clone(), &[FactDomain::Effects]);
        assert_eq!(
            view.consume(&mut registry, &consumer, &record.id, "effect:test"),
            ConsumeOutcome::Consumed
        );
        assert_eq!(registry.records(&record.id).len(), 1);
        assert!(view.record_emitted_anyway(
            &mut registry,
            &consumer,
            &record.id,
            "effect:kept",
            "consumer chose to emit anyway",
        ));
        assert!(matches!(
            registry
                .records(&record.id)
                .last()
                .map(|entry| &entry.outcome),
            Some(ConsumerOutcome::EmittedAnyway { .. })
        ));

        let other = FactView::with_context(
            &program,
            FactContext {
                config: Some("other".to_string()),
                ..FactContext::default()
            },
        );
        let mut stale = ConsumerRegistry::new(other.revision());
        stale.register(consumer.clone(), &[FactDomain::Effects]);
        assert_eq!(
            other.consume(&mut stale, &consumer, &record.id, "effect:test"),
            ConsumeOutcome::Stale
        );
        assert!(stale.all_records().is_empty());

        // Forced-failure control: the fact isn't proven in the other view's
        // own revision, so a consumer cannot launder the old id into it.
        assert!(!other.is_current(&record.id));
    }

    #[test]
    fn range_domain_covers_negative_remainder_powers_of_two_and_overflow() {
        let program = lower(
            "defn neg_rem() -> Int { let x: Int = -7; let y: Int = x % 4; term y; };\n\
             defn pos_neg_rem() -> Int { let x: Int = 7; let y: Int = x % -4; term y; };\n\
             defn unknown_rem(n: Int) -> Int { let y: Int = n % 8; term y; };\n\
             defn unknown_mask(n: Int) -> Int { let y: Int = n & 7; term y; };\n\
             defn scaled(n: Int) -> Int { let y: Int = n * 4; term y; };\n\
             defn shifted(n: Int) -> Int { let y: Int = n << 3; term y; };\n\
             defn overflow() -> Int { let x: Int = 9223372036854775807; let y: Int = x + 1; term y; };\n",
        );
        let view = FactView::new(&program);

        let neg_y = let_key(&program, "neg_rem", 1, 0);
        let pos_neg_y = let_key(&program, "pos_neg_rem", 1, 0);
        let unknown_rem_y = let_key(&program, "unknown_rem", 0, 0);
        let unknown_mask_y = let_key(&program, "unknown_mask", 0, 0);
        let scaled_y = let_key(&program, "scaled", 0, 0);
        let shifted_y = let_key(&program, "shifted", 0, 0);
        let overflow_x = let_key(&program, "overflow", 0, 0);
        let overflow_y = let_key(&program, "overflow", 1, 0);

        assert_eq!(prove_range(&view, &neg_y).interval, Interval::point(-3));
        assert_eq!(prove_range(&view, &pos_neg_y).interval, Interval::point(3));
        assert_eq!(
            prove_range(&view, &unknown_rem_y).interval,
            Interval::new(Some(-7), Some(7))
        );
        assert_eq!(
            prove_range(&view, &unknown_mask_y).interval,
            Interval::new(Some(0), Some(7))
        );
        assert_eq!(
            prove_range(&view, &scaled_y).divisibility,
            Divisibility::from_divisor(4)
        );
        assert_eq!(
            prove_range(&view, &shifted_y).divisibility,
            Divisibility::from_divisor(8)
        );
        assert_eq!(
            prove_range(&view, &overflow_x).interval,
            Interval::point(i64::MAX)
        );
        assert!(matches!(
            view.range_at_current(&overflow_y),
            FactStatus::Unknown
        ));
    }

    #[test]
    fn range_fact_is_invalidated_by_write_and_unknown_call() {
        let written =
            lower("defn f() -> Int { let x: Int = 4; let y: Int = x * 2; x = 9; term y; };\n");
        let view = FactView::new(&written);
        let x_key = let_key(&written, "f", 0, 0);
        let y_key = let_key(&written, "f", 1, 0);
        let old_x = ValueVersion {
            value: x_key.clone(),
            generation: 0,
        };
        let FactStatus::Proven(old_range) = view.range(&old_x) else {
            panic!("initial x range");
        };
        assert!(!view.is_current(&old_range.id));
        assert_eq!(prove_range(&view, &x_key).interval, Interval::point(9));
        assert_eq!(prove_range(&view, &y_key).interval, Interval::point(8));

        let escaped = lower("defn g() -> Int { let x: Int = 4; mystery(x); term x; };\n");
        let escaped_view = FactView::new(&escaped);
        let escaped_x = let_key(&escaped, "g", 0, 0);
        assert!(matches!(
            escaped_view.range_at_current(&escaped_x),
            FactStatus::Defeated(terms)
                if terms.contains(&DefeatTerm::AddressEscape(escaped_x.clone()))
        ));
    }

    #[test]
    fn hir_range_domain_matches_ast_parameter_ranges_for_contract_bounds() {
        let source = "txn parity_check(x: Int) [x > 0 && x < 100] { term x; };\n";
        let items = parse(source);
        let mut ast_ranges = crate::analysis::range::ParameterRanges::new();
        ast_ranges.analyze(&items);

        let program = lower(source);
        let view = FactView::new(&program);
        let callable = callable_id(&program, "parity_check");
        let key = HirValueKey::Param { callable, index: 0 };
        let fact = prove_range(&view, &key);
        assert_eq!(
            fact.interval.lower,
            ast_ranges.min_value("parity_check", "x")
        );
        assert_eq!(
            fact.interval.upper,
            ast_ranges.max_value("parity_check", "x")
        );
        assert_eq!(fact.interval, Interval::new(Some(1), Some(99)));

        let neg_source = "txn neg_bound(x: Int) [x > -5 && x <= 12] { term x; };\n";
        let neg_program = lower(neg_source);
        let neg_view = FactView::new(&neg_program);
        let neg_callable = callable_id(&neg_program, "neg_bound");
        let neg_key = HirValueKey::Param {
            callable: neg_callable,
            index: 0,
        };
        assert_eq!(
            prove_range(&neg_view, &neg_key).interval,
            Interval::new(Some(-4), Some(12))
        );

        let parity_cases = [
            (
                "reverse_bound",
                "txn reverse_bound(x: Int) [0 < x && 100 >= x] { term x; };\n",
                Interval::new(Some(1), Some(100)),
            ),
            (
                "exclusive_bound",
                "txn exclusive_bound(x: Int) [x >= 7 && x < 17] { term x; };\n",
                Interval::new(Some(7), Some(16)),
            ),
            (
                "missing_lower",
                "txn missing_lower(x: Int) [x < 100] { term x; };\n",
                Interval::new(None, Some(99)),
            ),
        ];
        for (name, source, expected) in parity_cases {
            let items = parse(source);
            let mut ast = crate::analysis::range::ParameterRanges::new();
            ast.analyze(&items);
            let program = lower(source);
            let view = FactView::new(&program);
            let callable = callable_id(&program, name);
            let key = HirValueKey::Param { callable, index: 0 };
            let fact = prove_range(&view, &key);
            assert_eq!(fact.interval, expected, "HIR bound for {name}");
            assert_eq!(fact.interval.lower, ast.min_value(name, "x"));
            assert_eq!(fact.interval.upper, ast.max_value(name, "x"));
        }

        let unbounded = lower("txn no_bound(y: Int) [true] { term y; };\n");
        let unbounded_ast_items = parse("txn no_bound(y: Int) [true] { term y; };\n");
        let mut unbounded_ast = crate::analysis::range::ParameterRanges::new();
        unbounded_ast.analyze(&unbounded_ast_items);
        let unbounded_view = FactView::new(&unbounded);
        let unbounded_callable = callable_id(&unbounded, "no_bound");
        let unbounded_key = HirValueKey::Param {
            callable: unbounded_callable,
            index: 0,
        };
        assert!(matches!(
            unbounded_view.range_at_current(&unbounded_key),
            FactStatus::Unknown
        ));
        assert_eq!(unbounded_ast.min_value("no_bound", "y"), None);
        assert_eq!(unbounded_ast.max_value("no_bound", "y"), None);
    }

    #[test]
    fn generation_scoped_consume_accepts_superseded_range_only_for_slot_proofs() {
        let program = lower("defn f() -> Int { let x: Int = 1; x = 2; term x; };\n");
        let layer = build_fact_layer(&program, FactContext::default());
        let callable = callable_id(&program, "f");
        let statement = program
            .callables
            .iter()
            .find(|c| c.id == callable)
            .and_then(|c| {
                c.body.statements.iter().find_map(|stmt| match &stmt.kind {
                    HirStmtKind::Let { name, .. } if name == "x" => Some(stmt.id),
                    _ => None,
                })
            })
            .expect("let x");
        let key = HirValueKey::Let {
            statement,
            binding: 0,
        };
        let latest = *layer
            .value_versions
            .latest
            .get(&key)
            .expect("latest generation");
        assert!(latest >= 1, "fixture must supersede the initial generation");
        let old = layer
            .ranges
            .get(&FactKey::Range {
                value: ValueVersion {
                    value: key.clone(),
                    generation: 0,
                },
            })
            .expect("initial range record")
            .id
            .clone();
        let consumer = ConsumerId::new("test.generation.scoped");
        let mut registry = ConsumerRegistry::new(layer.revision());
        registry.register(consumer.clone(), &[FactDomain::Range]);

        // Current-value consumption must stay stale-sensitive.
        assert!(
            matches!(
                layer.consume(&mut registry, &consumer, &old, "current-control"),
                ConsumeOutcome::Defeated(_)
            ),
            "current-value consume must reject a superseded generation"
        );
        // Slot-lifetime proofs consume the historical generation as that
        // write's evidence.
        assert_eq!(
            layer.consume_generation_scoped(&mut registry, &consumer, &old, "slot-proof"),
            ConsumeOutcome::Consumed
        );

        // Domain registration and revision gates still apply.
        let mut unregistered = ConsumerRegistry::new(layer.revision());
        assert_eq!(
            layer.consume_generation_scoped(&mut unregistered, &consumer, &old, "slot-proof"),
            ConsumeOutcome::Unregistered
        );
        let mut stale = ConsumerRegistry::new(RevisionId([9; 32]));
        stale.register(consumer.clone(), &[FactDomain::Range]);
        assert_eq!(
            layer.consume_generation_scoped(&mut stale, &consumer, &old, "slot-proof"),
            ConsumeOutcome::Stale
        );
    }

    fn prove_range<'view>(view: &'view FactView<'_>, key: &HirValueKey) -> &'view RangeFact {
        match view.range_at_current(key) {
            FactStatus::Proven(record) => record.value().expect("proven range value"),
            other => panic!("expected proven range for {key}, got {other:?}"),
        }
    }
}
