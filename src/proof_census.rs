//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//

//! Proof-deficit census (PE-0).
//!
//! Records emitted obligations and proof-consumption evidence into a
//! deterministic per-compile report. This is diagnostic instrumentation only:
//! it never edits emitted IR or changes an optimization decision.
//!
//! Enable with `BRIEV_PROOF_CENSUS=summary|jsonl|both` (also `1`/`true`/`on`
//! for `summary`). JSONL is written to `BRIEV_PROOF_CENSUS_OUT` when set
//! (truncating that file); otherwise each record is printed to stderr with a
//! `PROOF_CENSUS_JSONL ` prefix. Summary lines start with `PROOF_CENSUS `.
//!
//! See `docs/architecture/proof-efficiency-inventory.md` for the proof-family
//! catalogue and `docs/plans/2026-12-24-102621-proof-efficiency-programme.md`
//! for the programme.
//!
//! Scope: this slice records semantic sites (guards, traps, region frames,
//! accel lanes, dispatch/loop observations) plus a read-only aggregate scan
//! of the final LLVM module. `module_summary` records are liveness floors and
//! are excluded from `obligations` totals; `structural` observations
//! (dispatch/loop choices) are excluded from obligation totals as well.
//! Records are grouped by `(identity, evidence)`; `SiteRecord` serializes a
//! flat schema so PE-1 can group by identity alone.

use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::PathBuf;

/// Emission-site vocabulary for the census. Append new variants; do not
/// reorder existing ones (derived `Ord` and the JSON spelling are stable
/// ordering/output contracts).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SiteKind {
    GuardBranch,
    Trap,
    BoundsCheck,
    DivRem,
    Overflow,
    Load,
    Store,
    Alloc,
    Free,
    RegionAdopt,
    RegionFrame,
    CopyMove,
    Spill,
    FenceAtomic,
    LoopStructure,
    Dispatch,
    AccelGate,
    AccelInvalidate,
    Transfer,
    ModuleSummary,
    Other,
    /// PE-5 C3: private scalar-slot width proof (slot-lifetime range union).
    ScalarWidth,
}

impl SiteKind {
    pub const ALL: [SiteKind; 22] = [
        SiteKind::GuardBranch,
        SiteKind::Trap,
        SiteKind::BoundsCheck,
        SiteKind::DivRem,
        SiteKind::Overflow,
        SiteKind::Load,
        SiteKind::Store,
        SiteKind::Alloc,
        SiteKind::Free,
        SiteKind::RegionAdopt,
        SiteKind::RegionFrame,
        SiteKind::CopyMove,
        SiteKind::Spill,
        SiteKind::FenceAtomic,
        SiteKind::LoopStructure,
        SiteKind::Dispatch,
        SiteKind::AccelGate,
        SiteKind::AccelInvalidate,
        SiteKind::Transfer,
        SiteKind::ModuleSummary,
        SiteKind::Other,
        SiteKind::ScalarWidth,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            SiteKind::GuardBranch => "guard_branch",
            SiteKind::Trap => "trap",
            SiteKind::BoundsCheck => "bounds_check",
            SiteKind::DivRem => "div_rem",
            SiteKind::Overflow => "overflow",
            SiteKind::Load => "load",
            SiteKind::Store => "store",
            SiteKind::Alloc => "alloc",
            SiteKind::Free => "free",
            SiteKind::RegionAdopt => "region_adopt",
            SiteKind::RegionFrame => "region_frame",
            SiteKind::CopyMove => "copy_move",
            SiteKind::Spill => "spill",
            SiteKind::FenceAtomic => "fence_atomic",
            SiteKind::LoopStructure => "loop_structure",
            SiteKind::Dispatch => "dispatch",
            SiteKind::AccelGate => "accel_gate",
            SiteKind::AccelInvalidate => "accel_invalidate",
            SiteKind::Transfer => "transfer",
            SiteKind::ModuleSummary => "module_summary",
            SiteKind::Other => "other",
            SiteKind::ScalarWidth => "scalar_width",
        }
    }
}

/// Where a record came from. Semantic facts come from emitter decisions;
/// `IrScan` is the post-emission LLVM aggregate; `Structural` marks
/// observations (dispatch/loop choices, liveness/completion markers) that
/// are not obligations themselves.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SiteSource {
    Semantic,
    IrScan,
    Structural,
}

impl SiteSource {
    pub fn as_str(self) -> &'static str {
        match self {
            SiteSource::Semantic => "semantic",
            SiteSource::IrScan => "ir_scan",
            SiteSource::Structural => "structural",
        }
    }
}

/// Classification of an emitted site. `Unknown` is the honest PE-0 default
/// until the PE-1 fact layer can name a fact or a defeated term.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Consumed,
    ProvenUnconsumed,
    MissingFact,
    GenuinelyNeeded,
    Unknown,
}

impl Status {
    pub fn as_str(self) -> &'static str {
        match self {
            Status::Consumed => "consumed",
            Status::ProvenUnconsumed => "proven_unconsumed",
            Status::MissingFact => "missing_fact",
            Status::GenuinelyNeeded => "genuinely_needed",
            Status::Unknown => "unknown",
        }
    }

    fn index(self) -> usize {
        match self {
            Status::Consumed => 0,
            Status::ProvenUnconsumed => 1,
            Status::MissingFact => 2,
            Status::GenuinelyNeeded => 3,
            Status::Unknown => 4,
        }
    }
}

/// Stable site identity. PE-1 groups by identity without the evidence fields.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct SiteIdentity {
    pub kind: SiteKind,
    pub source: SiteSource,
    pub obligation: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub origin: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub key: String,
}

impl SiteIdentity {
    pub fn new(
        kind: SiteKind,
        source: SiteSource,
        obligation: &str,
        origin: &str,
        key: &str,
    ) -> Self {
        Self {
            kind,
            source,
            obligation: obligation.to_string(),
            origin: origin.to_string(),
            key: key.to_string(),
        }
    }
}

/// Evidence attached to a site identity.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct SiteEvidence {
    pub status: Status,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fact: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub consumer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub defeated_term: Option<String>,
}

impl SiteEvidence {
    pub fn unknown() -> Self {
        Self {
            status: Status::Unknown,
            fact: None,
            consumer: None,
            defeated_term: None,
        }
    }

    pub fn consumed(fact: &str, consumer: &str) -> Self {
        Self {
            status: Status::Consumed,
            fact: Some(fact.to_string()),
            consumer: Some(consumer.to_string()),
            defeated_term: None,
        }
    }

    pub fn proven_unconsumed(fact: &str) -> Self {
        Self {
            status: Status::ProvenUnconsumed,
            fact: Some(fact.to_string()),
            consumer: None,
            defeated_term: None,
        }
    }

    pub fn missing_fact(defeated_term: &str) -> Self {
        Self {
            status: Status::MissingFact,
            fact: None,
            consumer: None,
            defeated_term: Some(defeated_term.to_string()),
        }
    }

    pub fn genuinely_needed() -> Self {
        Self {
            status: Status::GenuinelyNeeded,
            fact: None,
            consumer: None,
            defeated_term: None,
        }
    }
}

/// Aggregation key: identity + evidence. `Ord` gives deterministic output
/// independent of hash-map iteration order.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct SiteKey {
    pub identity: SiteIdentity,
    pub evidence: SiteEvidence,
}

impl SiteKey {
    pub fn new(identity: SiteIdentity, evidence: SiteEvidence) -> Self {
        Self { identity, evidence }
    }

    pub fn unknown(
        kind: SiteKind,
        source: SiteSource,
        obligation: &str,
        origin: &str,
        key: &str,
    ) -> Self {
        Self {
            identity: SiteIdentity::new(kind, source, obligation, origin, key),
            evidence: SiteEvidence::unknown(),
        }
    }
}

/// One flat JSONL record (schema v1). Explicit fields, no flatten.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SiteRecord {
    #[serde(default = "default_schema")]
    pub schema: u8,
    pub kind: SiteKind,
    pub source: SiteSource,
    pub obligation: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub origin: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub key: String,
    pub status: Status,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fact: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub consumer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub defeated_term: Option<String>,
    pub count: u64,
}

fn default_schema() -> u8 {
    1
}

/// Deterministic proof-deficit accumulator.
#[derive(Clone, Debug, Default)]
pub struct ProofCensus {
    sites: BTreeMap<SiteKey, u64>,
}

impl ProofCensus {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn record(&mut self, site: SiteKey) {
        *self.sites.entry(site).or_insert(0) += 1;
    }

    pub fn record_count(&mut self, site: SiteKey, count: u64) {
        if count == 0 {
            return;
        }
        *self.sites.entry(site).or_insert(0) += count;
    }

    pub fn records(&self) -> Vec<SiteRecord> {
        self.sites
            .iter()
            .map(|(site, count)| SiteRecord {
                schema: 1,
                kind: site.identity.kind,
                source: site.identity.source,
                obligation: site.identity.obligation.clone(),
                origin: site.identity.origin.clone(),
                key: site.identity.key.clone(),
                status: site.evidence.status,
                fact: site.evidence.fact.clone(),
                consumer: site.evidence.consumer.clone(),
                defeated_term: site.evidence.defeated_term.clone(),
                count: *count,
            })
            .collect()
    }

    /// All recorded sites, including `module_summary` and structural
    /// observations.
    pub fn total_sites(&self) -> u64 {
        self.sites.values().sum()
    }

    /// Obligation sites only (excludes `module_summary` liveness records and
    /// `structural` observations such as dispatch/loop choices).
    pub fn total_obligations(&self) -> u64 {
        self.sites
            .iter()
            .filter(|(site, _)| is_obligation(&site.identity))
            .map(|(_, count)| *count)
            .sum()
    }

    pub fn unique_sites(&self) -> usize {
        self.sites.len()
    }

    fn status_totals(&self) -> [u64; 5] {
        let mut totals = [0u64; 5];
        for (site, count) in &self.sites {
            if is_obligation(&site.identity) {
                totals[site.evidence.status.index()] += *count;
            }
        }
        totals
    }

    /// Add the completion/abort marker. A normal scope drop records
    /// `census.complete`; a panicking drop records `census.aborted` so partial
    /// output cannot pass as a finished census.
    pub fn mark_completion(&mut self, completed: bool) {
        let obligation = if completed {
            "census.complete"
        } else {
            "census.aborted"
        };
        self.record_count(
            SiteKey::unknown(
                SiteKind::ModuleSummary,
                SiteSource::Structural,
                obligation,
                "scope",
                "",
            ),
            1,
        );
    }

    /// Human summary. First line carries totals over obligation sites; one
    /// line per observed kind follows in `SiteKind::ALL` order (including
    /// structural/module-summary observations).
    pub fn summary_lines(&self) -> Vec<String> {
        let totals = self.status_totals();
        let mut lines = vec![format!(
            "PROOF_CENSUS schema=1 records={} sites={} obligations={} consumed={} proven_unconsumed={} missing_fact={} genuinely_needed={} unknown={}",
            self.unique_sites(),
            self.total_sites(),
            self.total_obligations(),
            totals[0],
            totals[1],
            totals[2],
            totals[3],
            totals[4],
        )];
        for kind in SiteKind::ALL {
            let mut kind_totals = [0u64; 5];
            for (site, count) in &self.sites {
                if site.identity.kind == kind {
                    kind_totals[site.evidence.status.index()] += *count;
                }
            }
            let total: u64 = kind_totals.iter().sum();
            if total > 0 {
                lines.push(format!(
                    "PROOF_CENSUS kind={} sites={} consumed={} proven_unconsumed={} missing_fact={} genuinely_needed={} unknown={}",
                    kind.as_str(),
                    total,
                    kind_totals[0],
                    kind_totals[1],
                    kind_totals[2],
                    kind_totals[3],
                    kind_totals[4],
                ));
            }
        }
        lines
    }

    /// Newline-terminated JSONL, sorted by `SiteKey` (BTreeMap order).
    pub fn jsonl(&self) -> String {
        let mut out = String::new();
        for record in self.records() {
            if let Ok(line) = serde_json::to_string(&record) {
                out.push_str(&line);
                out.push('\n');
            }
        }
        out
    }
}

fn is_obligation(identity: &SiteIdentity) -> bool {
    identity.kind != SiteKind::ModuleSummary && identity.source != SiteSource::Structural
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Off,
    Summary,
    Jsonl,
    Both,
}

impl Mode {
    fn includes_summary(self) -> bool {
        matches!(self, Mode::Summary | Mode::Both)
    }

    fn includes_jsonl(self) -> bool {
        matches!(self, Mode::Jsonl | Mode::Both)
    }
}

pub fn parse_mode(raw: Option<&str>) -> Mode {
    match raw.map(str::trim).unwrap_or("") {
        "" | "0" | "off" | "false" => Mode::Off,
        "summary" | "1" | "true" | "on" => Mode::Summary,
        "jsonl" => Mode::Jsonl,
        "both" | "summary,jsonl" | "jsonl,summary" => Mode::Both,
        // An unrecognised non-empty value enables the safe human summary
        // rather than silently disabling the diagnostic.
        _ => Mode::Summary,
    }
}

#[derive(Default)]
struct Active {
    depth: usize,
    mode: Mode,
    out: Option<PathBuf>,
    census: ProofCensus,
}

thread_local! {
    static ACTIVE: RefCell<Active> = RefCell::new(Active::default());
}

fn scope_with_config(mode: Mode, out: Option<PathBuf>) -> Scope {
    ACTIVE.with(|cell| {
        let mut active = cell.borrow_mut();
        if active.depth == 0 {
            active.mode = mode;
            active.out = out;
            active.census = ProofCensus::new();
        }
        active.depth += 1;
    });
    Scope { _private: () }
}

/// RAII scope for one compile. The outermost scope reads the environment
/// and clears the accumulator; dropping it flushes the report. Nested scopes
/// (e.g. an ABV sub-compile on the same thread) do not clear the outer
/// census and their own records are suppressed, keeping attribution on the
/// outermost compile.
pub fn scope() -> Scope {
    scope_with_config(
        parse_mode(std::env::var("BRIEV_PROOF_CENSUS").ok().as_deref()),
        std::env::var_os("BRIEV_PROOF_CENSUS_OUT").map(PathBuf::from),
    )
}

pub struct Scope {
    _private: (),
}

impl Drop for Scope {
    fn drop(&mut self) {
        let completed = !std::thread::panicking();
        let flush = ACTIVE.with(|cell| {
            let mut active = cell.borrow_mut();
            if active.depth == 0 {
                return None;
            }
            active.depth -= 1;
            if active.depth == 0 {
                let mut census = std::mem::take(&mut active.census);
                census.mark_completion(completed);
                Some((active.mode, active.out.clone(), census))
            } else {
                None
            }
        });
        if let Some((mode, out, census)) = flush {
            flush_census(mode, out, &census, completed);
        }
    }
}

fn flush_census(mode: Mode, out: Option<PathBuf>, census: &ProofCensus, completed: bool) {
    if mode.includes_summary() {
        for line in census.summary_lines() {
            eprintln!("{line}");
        }
        eprintln!(
            "PROOF_CENSUS status={}",
            if completed { "complete" } else { "aborted" }
        );
    }
    if mode.includes_jsonl() {
        let jsonl = census.jsonl();
        match out {
            Some(path) => {
                if let Err(err) = std::fs::write(&path, jsonl) {
                    eprintln!(
                        "PROOF_CENSUS warning: cannot write {}: {err}",
                        path.display()
                    );
                }
            }
            None => {
                for line in jsonl.lines() {
                    eprintln!("PROOF_CENSUS_JSONL {line}");
                }
            }
        }
    }
}

/// True only inside the outermost active compile scope.
pub fn is_enabled() -> bool {
    ACTIVE.with(|cell| {
        let active = cell.borrow();
        active.depth == 1 && active.mode != Mode::Off
    })
}

fn push_site(site: SiteKey) {
    ACTIVE.with(|cell| {
        let mut active = cell.borrow_mut();
        if active.depth == 1 && active.mode != Mode::Off {
            *active.census.sites.entry(site).or_insert(0) += 1;
        }
    });
}

fn push_count(
    kind: SiteKind,
    source: SiteSource,
    obligation: &str,
    origin: &str,
    key: &str,
    count: u64,
) {
    if count == 0 {
        return;
    }
    let site = SiteKey::unknown(kind, source, obligation, origin, key);
    ACTIVE.with(|cell| {
        let mut active = cell.borrow_mut();
        if active.depth == 1 && active.mode != Mode::Off {
            *active.census.sites.entry(site).or_insert(0) += count;
        }
    });
}

/// Record an emitted obligation whose fact classification is not yet known.
pub fn record_obligation(kind: SiteKind, obligation: &str, origin: &str, key: &str) {
    push_site(SiteKey::unknown(
        kind,
        SiteSource::Semantic,
        obligation,
        origin,
        key,
    ));
}

/// Record a structural observation (dispatch/loop choice) that is not itself
/// an obligation and is excluded from `obligations` totals.
pub fn record_structural(kind: SiteKind, obligation: &str, origin: &str, key: &str) {
    push_site(SiteKey::unknown(
        kind,
        SiteSource::Structural,
        obligation,
        origin,
        key,
    ));
}

pub fn record_count(kind: SiteKind, obligation: &str, origin: &str, key: &str, count: u64) {
    push_count(kind, SiteSource::Semantic, obligation, origin, key, count);
}

/// Record a fact consumed to remove or transform an emitted obligation.
pub fn record_consumed(
    kind: SiteKind,
    obligation: &str,
    origin: &str,
    key: &str,
    fact: &str,
    consumer: &str,
) {
    push_site(SiteKey::new(
        SiteIdentity::new(kind, SiteSource::Semantic, obligation, origin, key),
        SiteEvidence::consumed(fact, consumer),
    ));
}

/// Record a fact that exists but has no consumer for this obligation.
pub fn record_proven_unconsumed(
    kind: SiteKind,
    obligation: &str,
    origin: &str,
    key: &str,
    fact: &str,
) {
    push_site(SiteKey::new(
        SiteIdentity::new(kind, SiteSource::Semantic, obligation, origin, key),
        SiteEvidence::proven_unconsumed(fact),
    ));
}

/// Record an obligation with no available fact; `defeated_term` names the
/// premise that blocked the proof.
pub fn record_missing_fact(
    kind: SiteKind,
    obligation: &str,
    origin: &str,
    key: &str,
    defeated_term: &str,
) {
    push_site(SiteKey::new(
        SiteIdentity::new(kind, SiteSource::Semantic, obligation, origin, key),
        SiteEvidence::missing_fact(defeated_term),
    ));
}

/// Record an obligation that is genuinely required (no proof is possible).
pub fn record_genuinely_needed(kind: SiteKind, obligation: &str, origin: &str, key: &str) {
    push_site(SiteKey::new(
        SiteIdentity::new(kind, SiteSource::Semantic, obligation, origin, key),
        SiteEvidence::genuinely_needed(),
    ));
}

/// First verified consumer of the PE-1 HIR fact layer: record a fact only
/// when the revision-bound `FactView` proves it and the registered consumer
/// is allowed to read that domain. Failed/stale/defeated queries become
/// `MISSING_FACT` with a deterministic defeated term, never a false
/// `CONSUMED` claim.
pub fn consume_hir_fact(
    view: &crate::hir::FactView<'_>,
    registry: &mut crate::hir::ConsumerRegistry,
    consumer: &crate::hir::ConsumerId,
    fact: &crate::hir::FactId,
    kind: SiteKind,
    obligation: &str,
    origin: &str,
    key: &str,
) -> bool {
    consume_hir_fact_from_layer(
        view.layer(),
        registry,
        consumer,
        fact,
        kind,
        obligation,
        origin,
        key,
    )
}

/// Same consumer contract for a layer held directly by a backend that already
/// owns the one final-HIR revision (never rebuilds a `FactView` per site).
pub fn consume_hir_fact_from_layer(
    layer: &crate::hir::HirFactLayer,
    registry: &mut crate::hir::ConsumerRegistry,
    consumer: &crate::hir::ConsumerId,
    fact: &crate::hir::FactId,
    kind: SiteKind,
    obligation: &str,
    origin: &str,
    key: &str,
) -> bool {
    use crate::hir::ConsumeOutcome;
    let token = fact.to_string();
    match layer.consume(registry, consumer, fact, obligation) {
        ConsumeOutcome::Consumed => {
            record_consumed(kind, obligation, origin, key, &token, consumer.as_str());
            true
        }
        ConsumeOutcome::Defeated(terms) => {
            record_missing_fact(
                kind,
                obligation,
                origin,
                key,
                &terms
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(","),
            );
            false
        }
        ConsumeOutcome::Stale => {
            record_missing_fact(
                kind,
                obligation,
                origin,
                key,
                "stale fact revision or value version",
            );
            false
        }
        ConsumeOutcome::Unregistered => {
            record_missing_fact(
                kind,
                obligation,
                origin,
                key,
                "consumer not registered for fact domain",
            );
            false
        }
        ConsumeOutcome::Unknown => {
            record_missing_fact(kind, obligation, origin, key, "unknown fact");
            false
        }
    }
}

/// Read-only post-emission scan of the final LLVM module. The semantic hooks
/// cover guard/trap/region-frame/accel/dispatch sites; this scan supplies a
/// deterministic aggregate floor for load/store/div/atomic/allocator traffic.
/// It never edits `ir`.
///
/// The scan only inspects lines inside `define ... { ... }` bodies, ignores
/// declarations/comments, and matches exact callee names at the call syntax.
/// Module totals include inlined stdlib/helper bodies; treat them as a floor
/// and worklist signal, not as per-source-line attribution.
pub fn scan_llvm_ir(ir: &str) {
    if !is_enabled() {
        return;
    }
    let mut counts: BTreeMap<(SiteKind, &'static str), u64> = BTreeMap::new();
    let mut functions = 0u64;
    let mut body_lines = 0u64;
    let mut in_function = false;
    for raw in ir.lines() {
        let line = raw.trim_start();
        if line.starts_with("define ") {
            in_function = true;
            functions += 1;
            continue;
        }
        if !in_function {
            continue;
        }
        if line == "}" {
            in_function = false;
            continue;
        }
        if line.is_empty() || line.starts_with(';') || line.starts_with("declare ") {
            continue;
        }
        body_lines += 1;
        let op = line.split_once(" = ").map(|(_, rhs)| rhs).unwrap_or(line);
        let mut add = |kind: SiteKind, obligation: &'static str| {
            *counts.entry((kind, obligation)).or_insert(0) += 1;
        };
        if op.starts_with("load atomic ") {
            add(SiteKind::Load, "ir.load");
            add(SiteKind::FenceAtomic, "ir.atomic");
        } else if op.starts_with("load ") {
            add(SiteKind::Load, "ir.load");
        } else if op.starts_with("store atomic ") {
            add(SiteKind::Store, "ir.store");
            add(SiteKind::FenceAtomic, "ir.atomic");
        } else if op.starts_with("store ") {
            add(SiteKind::Store, "ir.store");
        } else if op.starts_with("sdiv ")
            || op.starts_with("udiv ")
            || op.starts_with("srem ")
            || op.starts_with("urem ")
        {
            add(SiteKind::DivRem, "ir.div_rem");
        } else if op.starts_with("atomicrmw ")
            || op.starts_with("cmpxchg ")
            || op.starts_with("fence ")
        {
            add(SiteKind::FenceAtomic, "ir.atomic");
        } else if let Some(callee) = call_callee(op) {
            match callee {
                "malloc" | "calloc" | "realloc" | "__briev_region_malloc" => {
                    add(SiteKind::Alloc, "ir.alloc")
                }
                "free" | "__briev_region_free" => add(SiteKind::Free, "ir.free"),
                "__briev_region_adopt" => add(SiteKind::RegionAdopt, "ir.region_adopt"),
                _ => {}
            }
        }
    }
    for ((kind, obligation), count) in counts {
        push_count(kind, SiteSource::IrScan, obligation, "llvm_ir", "", count);
    }
    push_count(
        SiteKind::ModuleSummary,
        SiteSource::IrScan,
        "ir.functions",
        "llvm_ir",
        "",
        functions,
    );
    push_count(
        SiteKind::ModuleSummary,
        SiteSource::IrScan,
        "ir.lines",
        "llvm_ir",
        "",
        body_lines,
    );
}

fn call_callee(op: &str) -> Option<&str> {
    let rest = op
        .strip_prefix("tail call ")
        .or_else(|| op.strip_prefix("notail call "))
        .or_else(|| op.strip_prefix("musttail call "))
        .or_else(|| op.strip_prefix("invoke "))
        .or_else(|| op.strip_prefix("call "))?;
    let at = rest.find('@')?;
    let after = &rest[at + 1..];
    let end = after.find('(').unwrap_or(after.len());
    Some(&after[..end])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(
        kind: SiteKind,
        source: SiteSource,
        obligation: &str,
        origin: &str,
        site_key: &str,
        evidence: SiteEvidence,
    ) -> SiteKey {
        SiteKey::new(
            SiteIdentity::new(kind, source, obligation, origin, site_key),
            evidence,
        )
    }

    fn temp_out(name: &str) -> PathBuf {
        use std::sync::atomic::{AtomicU64, Ordering};
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        std::env::temp_dir().join(format!(
            "briev-proof-census-{}-{}-{}.jsonl",
            std::process::id(),
            name,
            n
        ))
    }

    #[test]
    fn mode_parsing_covers_documented_values() {
        assert_eq!(parse_mode(None), Mode::Off);
        assert_eq!(parse_mode(Some("")), Mode::Off);
        assert_eq!(parse_mode(Some("0")), Mode::Off);
        assert_eq!(parse_mode(Some("off")), Mode::Off);
        assert_eq!(parse_mode(Some("false")), Mode::Off);
        assert_eq!(parse_mode(Some("summary")), Mode::Summary);
        assert_eq!(parse_mode(Some("1")), Mode::Summary);
        assert_eq!(parse_mode(Some("true")), Mode::Summary);
        assert_eq!(parse_mode(Some("on")), Mode::Summary);
        assert_eq!(parse_mode(Some("jsonl")), Mode::Jsonl);
        assert_eq!(parse_mode(Some("both")), Mode::Both);
        assert_eq!(parse_mode(Some("summary,jsonl")), Mode::Both);
        assert_eq!(parse_mode(Some("unexpected")), Mode::Summary);
    }

    #[test]
    fn aggregation_is_deterministic_and_counts_obligations_only() {
        let mut census = ProofCensus::new();
        // Same key twice -> one record with count 2.
        census.record(key(
            SiteKind::Store,
            SiteSource::IrScan,
            "ir.store",
            "llvm_ir",
            "",
            SiteEvidence::unknown(),
        ));
        census.record(key(
            SiteKind::Store,
            SiteSource::IrScan,
            "ir.store",
            "llvm_ir",
            "",
            SiteEvidence::unknown(),
        ));
        census.record(key(
            SiteKind::GuardBranch,
            SiteSource::Semantic,
            "proven guard",
            "f",
            "guarded#0",
            SiteEvidence::consumed("guard.proven", "guard-elimination"),
        ));
        census.record(key(
            SiteKind::GuardBranch,
            SiteSource::Semantic,
            "proven guard not eliminated",
            "f",
            "guarded#1",
            SiteEvidence::proven_unconsumed("guard.proven"),
        ));
        census.record(key(
            SiteKind::Trap,
            SiteSource::Semantic,
            "division guard",
            "f",
            "div#0",
            SiteEvidence::missing_fact("divisor != 0"),
        ));
        census.record(key(
            SiteKind::Trap,
            SiteSource::Semantic,
            "trap statement",
            "stmt.trap",
            "",
            SiteEvidence::genuinely_needed(),
        ));
        // Structural observations and module summaries are outside
        // obligation totals.
        census.record(key(
            SiteKind::Dispatch,
            SiteSource::Structural,
            "program.dispatch",
            "direct-ssa",
            "",
            SiteEvidence::unknown(),
        ));
        census.record(key(
            SiteKind::ModuleSummary,
            SiteSource::IrScan,
            "ir.lines",
            "llvm_ir",
            "",
            SiteEvidence::unknown(),
        ));

        assert_eq!(census.unique_sites(), 7);
        assert_eq!(census.total_sites(), 8);
        assert_eq!(census.total_obligations(), 6);

        let lines = census.summary_lines();
        assert!(lines[0].starts_with("PROOF_CENSUS schema=1 records=7 sites=8 obligations=6 "));
        assert!(lines[0].contains("consumed=1"));
        assert!(lines[0].contains("proven_unconsumed=1"));
        assert!(lines[0].contains("missing_fact=1"));
        assert!(lines[0].contains("genuinely_needed=1"));
        assert!(lines[0].contains("unknown=2"));
        let kinds: Vec<&str> = lines[1..]
            .iter()
            .filter_map(|line| {
                line.split_whitespace()
                    .find_map(|tok| tok.strip_prefix("kind="))
            })
            .collect();
        assert_eq!(
            kinds,
            vec![
                "guard_branch",
                "trap",
                "store",
                "dispatch",
                "module_summary"
            ]
        );

        let first = census.jsonl();
        assert_eq!(first, census.jsonl());
        let parsed: Vec<SiteRecord> = first
            .lines()
            .map(|line| serde_json::from_str(line).expect("valid JSONL record"))
            .collect();
        assert_eq!(parsed, census.records());
        assert!(parsed.iter().all(|record| record.schema == 1));
        assert_eq!(parsed.iter().map(|record| record.count).sum::<u64>(), 8);
        let mut sorted = parsed.clone();
        sorted.sort_by(|a, b| {
            (
                a.kind,
                a.source,
                a.obligation.as_str(),
                a.origin.as_str(),
                a.key.as_str(),
                a.status,
                a.fact.as_deref(),
                a.consumer.as_deref(),
                a.defeated_term.as_deref(),
            )
                .cmp(&(
                    b.kind,
                    b.source,
                    b.obligation.as_str(),
                    b.origin.as_str(),
                    b.key.as_str(),
                    b.status,
                    b.fact.as_deref(),
                    b.consumer.as_deref(),
                    b.defeated_term.as_deref(),
                ))
        });
        // Records are already in BTreeMap key order.
        assert_eq!(census.records(), sorted);
    }

    #[test]
    fn empty_census_reports_a_visible_zero_floor() {
        let census = ProofCensus::new();
        let lines = census.summary_lines();
        assert_eq!(lines.len(), 1);
        assert!(lines[0].starts_with("PROOF_CENSUS schema=1 records=0 sites=0 obligations=0 "));
        assert_eq!(census.jsonl(), "");
    }

    #[test]
    fn json_escapes_and_omits_absent_optional_fields() {
        let mut census = ProofCensus::new();
        census.record(key(
            SiteKind::Other,
            SiteSource::Semantic,
            "quote \" and newline\n",
            "o",
            "k",
            SiteEvidence::missing_fact("x < y"),
        ));
        let jsonl = census.jsonl();
        assert_eq!(jsonl.lines().count(), 1);
        let record: SiteRecord = serde_json::from_str(jsonl.trim_end()).unwrap();
        assert_eq!(record.obligation, "quote \" and newline\n");
        assert_eq!(record.defeated_term.as_deref(), Some("x < y"));
        assert!(record.fact.is_none());
        let value: serde_json::Value = serde_json::from_str(jsonl.trim_end()).unwrap();
        assert!(value.get("fact").is_none());
        assert!(value.get("consumer").is_none());
        assert_eq!(value["schema"], 1);
        assert_eq!(value["source"], "semantic");
    }

    #[test]
    fn completion_marker_is_structural_and_not_an_obligation() {
        let mut census = ProofCensus::new();
        census.mark_completion(true);
        assert_eq!(census.total_obligations(), 0);
        assert_eq!(census.total_sites(), 1);
        let record = &census.records()[0];
        assert_eq!(record.obligation, "census.complete");
        assert_eq!(record.kind, SiteKind::ModuleSummary);
        assert_eq!(record.source, SiteSource::Structural);

        let mut aborted = ProofCensus::new();
        aborted.mark_completion(false);
        assert_eq!(aborted.records()[0].obligation, "census.aborted");
    }

    #[test]
    fn ir_scanner_classifies_only_function_body_instructions() {
        let out = temp_out("scan");
        let ir = "\
@.str = private unnamed_addr constant [16 x i8] c\"load store @free\"\n\
declare void @free(ptr)\n\
define void @main() {\n\
entry:\n\
  %a = load i64, ptr %p\n\
  %b = load atomic i64, ptr %q acquire, align 8\n\
  store i64 %a, ptr %p\n\
  store atomic i64 %b, ptr %q release, align 8\n\
  %c = sdiv i64 %a, 7\n\
  %d = srem i64 %a, 7\n\
  fence seq_cst\n\
  %e = call ptr @__briev_region_malloc(i64 16)\n\
  call void @free(ptr %e)\n\
  %f = call ptr @__briev_region_adopt(ptr %e)\n\
  %g = call void @freetail(ptr %e)\n\
  ret void\n\
}\n\
define void @helper() {\n\
  %x = load i64, ptr %p\n\
  ret void\n\
}\n";
        {
            let _scope = scope_with_config(Mode::Jsonl, Some(out.clone()));
            scan_llvm_ir(ir);
        }
        let text = std::fs::read_to_string(&out).expect("jsonl written");
        let _ = std::fs::remove_file(&out);
        let records: Vec<SiteRecord> = text
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        let count = |kind: SiteKind, obligation: &str| -> u64 {
            records
                .iter()
                .filter(|r| r.kind == kind && r.obligation == obligation)
                .map(|r| r.count)
                .sum()
        };
        assert_eq!(count(SiteKind::Load, "ir.load"), 3);
        assert_eq!(count(SiteKind::Store, "ir.store"), 2);
        assert_eq!(count(SiteKind::DivRem, "ir.div_rem"), 2);
        assert_eq!(count(SiteKind::FenceAtomic, "ir.atomic"), 3);
        assert_eq!(count(SiteKind::Alloc, "ir.alloc"), 1);
        assert_eq!(count(SiteKind::Free, "ir.free"), 1);
        assert_eq!(count(SiteKind::RegionAdopt, "ir.region_adopt"), 1);
        assert_eq!(count(SiteKind::ModuleSummary, "ir.functions"), 2);
        assert!(
            records
                .iter()
                .any(|r| r.obligation == "census.complete" && r.kind == SiteKind::ModuleSummary)
        );
        assert!(
            records
                .iter()
                .all(|r| r.source == SiteSource::IrScan || r.obligation == "census.complete")
        );
    }

    #[test]
    fn nested_scopes_keep_outer_attribution_and_suppress_inner_records() {
        let out = temp_out("nested");
        {
            let _outer = scope_with_config(Mode::Jsonl, Some(out.clone()));
            record_obligation(SiteKind::Trap, "outer", "f", "a");
            {
                let _inner = scope_with_config(Mode::Jsonl, Some(out.clone()));
                record_obligation(SiteKind::Trap, "inner", "f", "b");
            }
            record_obligation(SiteKind::Trap, "outer", "f", "a");
        }
        let text = std::fs::read_to_string(&out).expect("jsonl written");
        let _ = std::fs::remove_file(&out);
        let records: Vec<SiteRecord> = text
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert!(records.iter().all(|r| r.obligation != "inner"));
        let outer = records
            .iter()
            .find(|r| r.obligation == "outer")
            .expect("outer record");
        assert_eq!(outer.count, 2);
        assert!(records.iter().any(|r| r.obligation == "census.complete"));
    }

    #[test]
    fn call_callee_matches_exact_names_and_invoke() {
        assert_eq!(call_callee("call ptr @malloc(i64 8)"), Some("malloc"));
        assert_eq!(call_callee("tail call void @free(ptr %p)"), Some("free"));
        assert_eq!(
            call_callee("invoke void @free(ptr %p) to label %ok unwind label %lpad"),
            Some("free")
        );
        assert_eq!(
            call_callee("call ptr @__briev_region_malloc(i64 16)"),
            Some("__briev_region_malloc")
        );
        assert_eq!(call_callee("call void @freetail(ptr %p)"), Some("freetail"));
        assert_eq!(call_callee("call void @llvm.trap()"), Some("llvm.trap"));
        assert_eq!(call_callee("load i64, ptr %p"), None);
        assert_eq!(call_callee("store i64 %x, ptr %p"), None);
    }

    #[test]
    fn hir_fact_consumer_records_schema_v1_and_stale_facts_as_missing() {
        use crate::hir::{
            ConsumerId, ConsumerRegistry, FactContext, FactDomain, FactStatus, FactView,
            lower_program,
        };

        let tokens = crate::lexer::tokenize("defn f() -> Int { term 1; };\n").expect("tokenize");
        let mut parser = crate::parser::Parser::new(tokens, "defn f() -> Int { term 1; };\n");
        let items = parser.parse_program().expect("parse");
        let program = lower_program(&items);
        let view = FactView::new(&program);
        let callable = program.callables[0].id;
        let FactStatus::Proven(record) = view.effects_for_callable(callable) else {
            panic!("effect fact must be proven");
        };
        let consumer = ConsumerId::new("proof-census-test");
        let mut registry = ConsumerRegistry::new(view.revision());
        registry.register(consumer.clone(), &[FactDomain::Effects]);

        let out = temp_out("hir-fact-consumed");
        {
            let _scope = scope_with_config(Mode::Jsonl, Some(out.clone()));
            assert!(consume_hir_fact(
                &view,
                &mut registry,
                &consumer,
                &record.id,
                SiteKind::Other,
                "effect:test",
                "hir.fact_layer",
                "f",
            ));
        }
        let text = std::fs::read_to_string(&out).expect("jsonl written");
        let _ = std::fs::remove_file(&out);
        let records: Vec<SiteRecord> = text
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        let consumed = records
            .iter()
            .find(|record| record.obligation == "effect:test")
            .expect("consumed record");
        assert_eq!(consumed.schema, 1);
        assert_eq!(consumed.status, Status::Consumed);
        assert_eq!(consumed.consumer.as_deref(), Some("proof-census-test"));
        assert_eq!(
            consumed.fact.as_deref(),
            Some(record.id.to_string().as_str())
        );

        let stale_view = FactView::with_context(
            &program,
            FactContext {
                target: Some("wasm32".to_string()),
                ..FactContext::default()
            },
        );
        let mut stale_registry = ConsumerRegistry::new(stale_view.revision());
        stale_registry.register(consumer.clone(), &[FactDomain::Effects]);
        let stale_out = temp_out("hir-fact-stale");
        {
            let _scope = scope_with_config(Mode::Jsonl, Some(stale_out.clone()));
            assert!(!consume_hir_fact(
                &stale_view,
                &mut stale_registry,
                &consumer,
                &record.id,
                SiteKind::Other,
                "effect:stale",
                "hir.fact_layer",
                "f",
            ));
        }
        let stale_text = std::fs::read_to_string(&stale_out).expect("jsonl written");
        let _ = std::fs::remove_file(&stale_out);
        let stale_records: Vec<SiteRecord> = stale_text
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        let stale = stale_records
            .iter()
            .find(|record| record.obligation == "effect:stale")
            .expect("stale record");
        assert_eq!(stale.status, Status::MissingFact);
        assert!(stale.defeated_term.is_some());
    }

    #[test]
    fn hooks_are_inert_outside_a_scope() {
        assert!(!is_enabled());
        record_obligation(SiteKind::Trap, "no scope", "f", "k");
        record_count(SiteKind::Load, "ir.load", "llvm_ir", "", 5);
        // No scope exists to flush; asserting the flag is false is the
        // observable control that hooks cannot leak into a later scope.
        assert!(!is_enabled());
    }
}
