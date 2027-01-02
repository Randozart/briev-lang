// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//
// src/analysis/verify_bodies.rs — BODY ⇒ POSTCONDITION verification.
//
// `brievc --verify-bodies` makes the compiler prove that each txn/defn BODY's
// execution establishes its OWN [pre][post] — not merely that the contract is
// internally consistent (which is all the compile gate checks today). See
// docs/plans/2026-11-11-verify-bodies-body-correctness.md.
//
// Approach: symbolic execution over the body's paths (preconditions and guard
// facts bound as path constraints, the returned `term` value captured per
// path), then a TRI-STATE postcondition verdict per path:
//
//   Holds     — the postcondition definitely holds on this path.
//   Violated  — a concrete counterexample is known (e.g. term==0 but term 5).
//   Undecided — could not prove either way with the pure-integer reasoning.
//
// Aggregation is three-way and honest: a concrete Violated is a hard error;
// an Undecided on a supported body is an advisory warning (never a false
// failure, never a false proof); bodies outside the prover's pure-integer
// surface are skipped silently (declared coverage, per the plan's soundness
// boundary).

use crate::ast::{
    Annotation, BinaryOpKind, Contract, Expr, OutputType, Statement, TopLevel, Type, UnaryOpKind,
};
use crate::symbolic::Measure;
use crate::symbolic::{SymbolicState, SymbolicValue, eval_symbolic, simplify_binary};
use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

/// Z3 escalation profiler — active only with `--features z3-profile`.
///
/// Instruments `verify_one` to record WHY each path escalated to `smt_discharge`.
/// Output via `z3_profile_report()`.  Run the corpus through `verify_bodies` with
/// the feature enabled, then grep the output for "Z3 profile".
///
/// The histogram tells us where structural derivation stops and Z3 begins:
/// - `binary_vs_nonliteral` = Tier 1a gap (a+b compared, neither operand is a bound literal)
/// - `field_projection`      = Tier 2a gap (x.n in postcondition, may still need Z3 if field not in map)
/// - `mul_sign`             = sign-lattice candidate (a * b > 0)
/// - `uninterpreted_fn`    = needs lemma or Z3 (f(x) in postcondition)
/// - `pure_nonlinear`       = Z3 only (sqrt, pow, division)
/// - `other`                = needs per-case diagnosis
#[cfg(feature = "z3-profile")]
mod z3_profile {
    use crate::ast::{BinaryOpKind, Expr, UnaryOpKind};
    use crate::symbolic::SymbolicState;
    use crate::verify::ProofVerdict;
    use std::collections::HashMap;
    use std::sync::RwLock;

    /// Records Z3 escalation patterns for corpus analysis.
    #[derive(Default)]
    pub struct Z3EscalationProfile {
        /// Total paths that escalated to smt_discharge.
        pub escalated: usize,
        /// Z3 found a concrete violation.
        pub smt_violated: usize,
        /// Z3 proved the postcondition holds.
        pub smt_holds: usize,
        /// Z3 unavailable / model-dependent / bound / not encodable.
        pub smt_none: usize,
        /// Postcondition structural category.
        post_category: HashMap<&'static str, usize>,
    }

    // RwLock + interior mutability: `force()` gives `&Z3EscalationProfile`; lock()
    // for write access to `record`.  Initialised once on first use, safe because
    // Rust closures in statics are implicitly Send + Sync and this is only called
    // from single-threaded test / verify_bodies_with_types contexts.
    fn make_profile() -> RwLock<Z3EscalationProfile> {
        RwLock::new(Z3EscalationProfile::default())
    }
    static PROFILE: std::sync::LazyLock<RwLock<Z3EscalationProfile>> =
        std::sync::LazyLock::new(make_profile);

    /// Classify the structural shape of a postcondition expression.
    ///
    /// Returns one of:
    /// - `"binary_vs_literal"`       — comparison of a binary expression against a literal
    /// - `"binary_vs_nonliteral"`     — comparison of a binary expression against a non-literal
    /// - `"field_projection"`         — post contains `x.n` (a struct field read)
    /// - `"mul_sign"`                 — post has a multiplication/subdivision on both sides
    /// - `"uninterpreted_fn"`         — post contains a function call
    /// - `"pure_nonlinear"`           — sqrt, pow, division in post (requires reals)
    /// - `"identifier_vs_literal"`    — plain identifier vs literal (already handled by bounds)
    /// - `"structural_eq"`            — equality comparison of compound terms
    /// - `"other"`                   — anything not in the above categories
    fn either<L, R>(l: L, r: R, pred: impl Fn(&Expr) -> bool) -> bool {
        pred(l) || pred(r)
    }

    fn both_sides(l: &Expr, r: &Expr, pred: impl Fn(&Expr) -> bool) -> bool {
        pred(l) && pred(r)
    }

    /// True if either operand is a Mul or Div binary op (sign-lattice candidate).
    fn has_mul_or_div(l: &Expr, r: &Expr) -> bool {
        either(l, r, |e| {
            matches!(
                e,
                Expr::BinaryOp(BinaryOpKind::Mul | BinaryOpKind::Div, _, _)
            )
        })
    }

    /// True if either operand is a Div or Mod binary op (real arithmetic needed).
    fn has_div_or_mod(l: &Expr, r: &Expr) -> bool {
        either(l, r, |e| {
            matches!(
                e,
                Expr::BinaryOp(BinaryOpKind::Div | BinaryOpKind::Mod, _, _)
            )
        })
    }

    /// True if either operand is a Call or BitNot (nonlinear / uninterpreted).
    fn has_nonlinear(l: &Expr, r: &Expr) -> bool {
        either(l, r, |e| {
            matches!(e, Expr::Call(..) | Expr::UnaryOp(UnaryOpKind::BitNot, _))
        })
    }

    /// True if one operand is a BinaryOp/Field and the other is a Decimal literal.
    fn binary_vs_literal(l: &Expr, r: &Expr) -> bool {
        both_sides(l, r, |_| false)
            || (is_binary_or_field(l) && is_decimal(r))
            || (is_binary_or_field(r) && is_decimal(l))
    }

    /// True if one operand is a BinaryOp/Field and the other is an Identifier.
    fn binary_vs_nonliteral(l: &Expr, r: &Expr) -> bool {
        (is_binary_or_field(l) && is_identifier(r)) || (is_binary_or_field(r) && is_identifier(l))
    }

    /// True if the op is Eq/Neq and at least one side is a BinaryOp or Field.
    fn is_structural_eq(op: &BinaryOpKind, l: &Expr, r: &Expr) -> bool {
        (op.is_eq() || op.is_neq()) && (is_binary_or_field(l) || is_binary_or_field(r))
    }

    fn is_decimal(e: &Expr) -> bool {
        matches!(e, Expr::Decimal(_))
    }

    fn is_identifier(e: &Expr) -> bool {
        matches!(e, Expr::Identifier(_))
    }

    fn is_binary_or_field(e: &Expr) -> bool {
        matches!(e, Expr::BinaryOp(..) | Expr::Field(..))
    }

    fn categorize_non_comparison(post: &Expr) -> &'static str {
        match post {
            Expr::Field(..) => "field_projection",
            Expr::Call(..) => "uninterpreted_fn",
            Expr::Identifier(_) => "identifier_vs_literal",
            _ => "other",
        }
    }

    /// Classify a postcondition into a structural category for profiling.
    /// Early-return per category; all two-operand checks are in named helpers.
    pub fn categorize_post(post: &Expr) -> &'static str {
        let Expr::BinaryOp(op, lhs, rhs) = post else {
            return categorize_non_comparison(post);
        };
        if !op.is_comparison() {
            return "other";
        }
        let (l, r) = (&**lhs, &**rhs);
        if has_mul_or_div(l, r) {
            return "mul_sign";
        }
        if has_div_or_mod(l, r) {
            return "pure_nonlinear";
        }
        if has_nonlinear(l, r) {
            return "pure_nonlinear";
        }
        if binary_vs_literal(l, r) {
            return "binary_vs_literal";
        }
        if binary_vs_nonliteral(l, r) {
            return "binary_vs_nonliteral";
        }
        if is_structural_eq(op, l, r) {
            return "structural_eq";
        }
        "other"
    }

    impl Z3EscalationProfile {
        fn record(&mut self, post: &Expr, result: Option<ProofVerdict>) {
            self.escalated += 1;
            match result {
                Some(ProofVerdict::Violated) => self.smt_violated += 1,
                Some(ProofVerdict::Holds) => self.smt_holds += 1,
                None => self.smt_none += 1,
                _ => {}
            }
            let cat = categorize_post(post);
            *self.post_category.entry(cat).or_insert(0) += 1;
        }
    }

    /// Called from `verify_one` each time `smt_discharge` is invoked.
    pub fn record_smt_result(post: &Expr, result: Option<ProofVerdict>) {
        if let Ok(mut p) = std::sync::LazyLock::force(&PROFILE).write() {
            p.record(post, result);
        }
    }

    /// Print the profile histogram to stdout.
    ///
    /// Output is stable key-value format — parseable by scripts:
    /// ```
    /// Z3 profile:
    ///   escalated:       203
    ///   smt_violated:     12
    ///   smt_holds:        89
    ///   smt_none:        102  (solver unavailable / model-dependent / not encodable)
    ///   binary_vs_literal:    45
    ///   binary_vs_nonliteral: 12
    ///   field_projection:      31
    ///   mul_sign:              8
    ///   uninterpreted_fn:     14
    ///   pure_nonlinear:         7
    ///   structural_eq:         5
    ///   identifier_vs_literal: 31
    ///   other:                 50
    /// ```
    pub fn report() {
        let p = std::sync::LazyLock::force(&PROFILE).read().unwrap();
        println!("Z3 profile:");
        println!("  escalated:       {}", p.escalated);
        println!("  smt_violated:    {}", p.smt_violated);
        println!("  smt_holds:       {}", p.smt_holds);
        println!(
            "  smt_none:        {}  (solver unavailable / model-dependent / not encodable)",
            p.smt_none
        );
        let mut cats: Vec<_> = p.post_category.iter().collect();
        cats.sort_by_key(|(k, _)| *k);
        for (cat, count) in cats.iter() {
            println!("  {cat:30}  {count}");
        }
        let smt_total = p.smt_violated + p.smt_holds;
        if smt_total > 0 {
            println!("  --- SMT resolution ---");
            println!(
                "  smt_violated/smt_total: {}/{} ({:.0}%)",
                p.smt_violated,
                smt_total,
                100.0 * p.smt_violated as f64 / smt_total as f64
            );
        }
    }
}

/// Wire Z3 profiling into `smt_discharge`.  When the feature is off this is a
/// no-op (LLVM dead-code elimination removes the call).
#[cfg(feature = "z3-profile")]
macro_rules! z3_profile_record {
    ($post:expr, $result:expr) => {
        z3_profile::record_smt_result($post, $result);
    };
}
#[cfg(not(feature = "z3-profile"))]
macro_rules! z3_profile_record {
    ($post:expr, $result:expr) => {};
}

mod calls;
mod endpoints;
pub mod evidence;
mod induction;
mod interval;
mod literals;
use interval::{Interval as Bound, Relation};

/// A comparison on one signed 64-bit input. The consumer must establish
/// that all predicates refer to the same unchanged value and word model.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct WordPredicate(Relation, i64);

impl WordPredicate {
    pub fn comparison(op: BinaryOpKind, literal: i64, literal_first: bool) -> Option<Self> {
        let relation = Relation::from_ast(op)?;
        Some(Self(
            if literal_first {
                relation.mirror()
            } else {
                relation
            },
            literal,
        ))
    }

    /// 2027-01-01: replay a call entry before erasing a projection.
    /// A disequality can leave an interior hole in an interval. Preserve
    /// exact premises too, but never infer a hole from the hull alone.
    pub fn entails(premises: &[Self], required: &[Self]) -> bool {
        let range = premises
            .iter()
            .fold(Bound::FULL, |range, p| range.restrict(p.0, p.1));
        !range.is_empty()
            && required
                .iter()
                .all(|p| premises.contains(p) || range.classify(p.0, p.1) == Some(true))
    }
}

/// Tri-state outcome of evaluating a postcondition on one symbolic path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ProofVerdict {
    /// Definitely satisfied on this path.
    Holds,
    /// A concrete counterexample is known (postcondition refuted).
    Violated,
    /// Could not prove either way; never treated as proven.
    Undecided,
}

/// Outcome of verifying one declaration's body against its contract.
#[derive(Debug, Clone, PartialEq, Eq)]
enum BodyOutcome {
    /// Every terminating path provably satisfies the postcondition.
    Proven,
    /// Supported body, but the prover could not decide (advisory only).
    Unproven(String),
    /// A concrete counterexample exists — a hard failure.
    Violated(String),
}

/// Sweep result for a whole program under `--verify-bodies`.
///
/// `violated` entries fail the build; `unproven` entries are printed as
/// advisory warnings; proven bodies are counted, not printed.
#[derive(Debug, Default)]
pub struct BodyReport {
    /// Declarations whose bodies were proven to satisfy their contracts.
    pub proven: Vec<String>,
    /// Supported bodies the prover could not decide (advisory, not failures).
    pub unproven: Vec<String>,
    /// Declarations with a concrete counterexample — hard failures.
    pub violated: Vec<String>,
    /// Declarations the prover never examined, with the reason.
    ///
    /// These are not successes. A body outside the supported surface used to be
    /// dropped silently, so a caller could not tell "proved" from "never looked
    /// at". Naming them costs nothing and removes the ambiguity.
    pub skipped: Vec<String>,
}

/// Where a reported declaration came from, relative to the unit being compiled.
///
/// 2026-11-17 (plan `2026-11-17-skip-origin-reporting-plan.md`): a report entry
/// is emitted once per declaration **per compilation unit**, and the prelude
/// injects `std/iterator.bv` into every native unit. So the corpus total counts
/// 25 prelude declarations ~80 times, and reading it as "unmodelled program
/// surface" overstated the work by two orders of magnitude. The labels let a
/// consumer separate the file's own surface from what it merely imported.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    /// Declared by the file being compiled (or synthesized for it by a
    /// comptime/macro stage — those belong to this unit too).
    Own,
    /// Declared by an imported module (prelude included).
    Imported,
}

impl Origin {
    /// Stable JSON spelling. Never localise or re-span: consumers key off it.
    pub fn as_str(self) -> &'static str {
        match self {
            Origin::Own => "own",
            Origin::Imported => "imported",
        }
    }
}

/// The name the report uses for `item`, if the prover reports on it at all.
///
/// Single source of truth for report naming: the human diagnostics, the JSON
/// entries and the origin table must agree, or an `own` label could land on
/// another declaration's line.
pub fn report_name(item: &TopLevel) -> Option<&str> {
    contract_target(item).map(|(name, _, _)| name)
}

/// Every name the report can mention, wrappers unwrapped.
///
/// Deliberately mirrors [`contract_target`]: `Definition` and `Transaction` are
/// the only items the prover reports on, so the attribution set is exactly the
/// report's population — no wider (which would mislabel imported names as own)
/// and no narrower (which would hide a file's own work).
pub fn declared_names(items: &[TopLevel]) -> HashSet<String> {
    items
        .iter()
        .filter_map(|item| report_name(item).map(str::to_string))
        .collect()
}

/// Attribution table for one compilation unit: which declaration names belong
/// to the file, and which to its imports.
///
/// Deliberately name-based. `ImportResolver::item_origins` looks like the right
/// mechanism and is not: `compile.rs` mutates the item vector five times after
/// import resolution (inline stage blocks, comptime evaluation, the Resolved
/// stage, comptime refs, composite expansion), so the parallel index vector no
/// longer lines up with the items the prover sees. `Span` carries no file
/// identity either, so a merged item cannot be attributed from its position.
#[derive(Debug, Default, Clone)]
pub struct OriginTable {
    own: HashSet<String>,
    imported: HashSet<String>,
}

impl OriginTable {
    /// Build a table from the two name sets. Both must use printed declaration
    /// names (wrappers such as `Export`/`SyncGroup` stripped).
    pub fn new(own: HashSet<String>, imported: HashSet<String>) -> Self {
        OriginTable { own, imported }
    }

    /// True when no attribution is available — the report then omits the
    /// `origin` and `summary` keys entirely, keeping the JSON byte-identical to
    /// the pre-2026-11-17 shape for every existing consumer and fixture.
    pub fn is_empty(&self) -> bool {
        self.own.is_empty() && self.imported.is_empty()
    }

    /// Classify one declaration name.
    ///
    /// `own` wins over `imported`, and anything neither set claims is `own`.
    /// Both rules serve the same purpose — never write off a declaration the
    /// file itself owns:
    ///
    /// * A name in *both* sets is the file's own declaration seen a second time
    ///   through a module that re-loaded the same file. The prelude does exactly
    ///   that: `std/cast_lanes.bv` imports `std/float_fmt.bv`, so compiling
    ///   `float_fmt.bv` loads it again as a module and every name it declares
    ///   lands in both sets.
    /// * A genuine cross-file clash cannot reach here: the import-conflict rule
    ///   rejects two modules providing the same name, so there is no program in
    ///   which "both" means two different declarations.
    /// * A synthesized declaration is this unit's work.
    pub fn classify(&self, name: &str) -> Origin {
        if self.own.contains(name) || !self.imported.contains(name) {
            Origin::Own
        } else {
            Origin::Imported
        }
    }

    /// Per-bucket counts by origin, plus `total` so a consumer can check
    /// `own + imported == total == len(bucket)` without recounting.
    fn summary_for(&self, entries: &[String]) -> serde_json::Value {
        let (own, imported) = self.count(entries);
        serde_json::json!({
            "own": own,
            "imported": imported,
            "total": entries.len(),
        })
    }

    /// `(own, imported)` counts for one report bucket.
    ///
    /// The two always sum to `entries.len()` — that identity is what lets a
    /// consumer trust the `summary` without re-deriving it.
    pub fn count(&self, entries: &[String]) -> (usize, usize) {
        let mut own = 0usize;
        let mut imported = 0usize;
        for entry in entries {
            let name = entry.split_once(": ").map_or(entry.as_str(), |(n, _)| n);
            match self.classify(name) {
                Origin::Own => own += 1,
                Origin::Imported => imported += 1,
            }
        }
        (own, imported)
    }
}

impl BodyReport {
    fn append(&mut self, result: Self) {
        self.proven.extend(result.proven);
        self.violated.extend(result.violated);
        self.unproven.extend(result.unproven);
        self.skipped.extend(result.skipped);
    }

    /// Render the report as JSON for tooling (`--verify-report`).
    ///
    /// Entries become `{ "name", "reason" }` objects so a consumer never parses
    /// prose. The internal strings are `name: reason` for the human diagnostic;
    /// a declaration name is an identifier, so it cannot contain `: ` and the
    /// split is unambiguous.
    pub fn to_json(&self) -> serde_json::Value {
        // No attribution: the emitted document is byte-identical to the shape
        // that existed before origin labels, so every consumer and fixture
        // written against it keeps working untouched.
        self.to_json_with_origins(&OriginTable::default())
    }

    /// Render the report with per-finding origin labels and a `summary` block.
    ///
    /// Additive only: verdicts are already decided when this runs, so the labels
    /// cannot change what was proved, skipped or violated — they say *whose*
    /// declaration each entry is. With an empty table the output is identical to
    /// [`BodyReport::to_json`] (no `origin`, no `summary`), which is what makes
    /// the change safe for existing consumers.
    pub fn to_json_with_origins(&self, table: &OriginTable) -> serde_json::Value {
        let mut document = serde_json::json!({
            // Names, not a bare count: a consumer has to be able to tell
            // "proved" from "never examined", and a total cannot do that. The
            // prelude is included in this list, so consumers intersect with
            // their own declarations (or read `summary.proven.own`, which is
            // that intersection done for them).
            "proven": findings_json_with(&self.proven, table, false),
            "unproven": findings_json_with(&self.unproven, table, true),
            "violated": findings_json_with(&self.violated, table, true),
            "skipped": findings_json_with(&self.skipped, table, true),
        });
        if table.is_empty() {
            return document;
        }
        let summary = serde_json::json!({
            "proven": table.summary_for(&self.proven),
            "unproven": table.summary_for(&self.unproven),
            "violated": table.summary_for(&self.violated),
            "skipped": table.summary_for(&self.skipped),
        });
        if let Some(object) = document.as_object_mut() {
            object.insert("summary".to_string(), summary);
        }
        document
    }
}

/// Split `name: reason` entries into structured objects.
pub fn findings_json(entries: &[String]) -> Vec<serde_json::Value> {
    entries
        .iter()
        .map(|entry| {
            let (name, reason) = entry.split_once(": ").unwrap_or((entry.as_str(), ""));
            serde_json::json!({ "name": name, "reason": reason })
        })
        .collect()
}

/// Like [`findings_json`], with an `origin` label when attribution is available.
///
/// `has_reason` distinguishes the `proven` bucket: its entries are bare names
/// (there is no reason to print), while every other bucket is `name: reason`.
fn findings_json_with(
    entries: &[String],
    table: &OriginTable,
    has_reason: bool,
) -> Vec<serde_json::Value> {
    if table.is_empty() {
        return if has_reason {
            findings_json(entries)
        } else {
            entries
                .iter()
                .map(|name| serde_json::json!({ "name": name, "reason": "" }))
                .collect()
        };
    }
    entries
        .iter()
        .map(|entry| {
            let (name, reason) = if has_reason {
                entry.split_once(": ").unwrap_or((entry.as_str(), ""))
            } else {
                (entry.as_str(), "")
            };
            serde_json::json!({
                "name": name,
                "reason": reason,
                "origin": table.classify(name).as_str(),
            })
        })
        .collect()
}

/// Verify every txn/defn body (incl. SyncGroup/Export wrappers) against its
/// own explicit contract.
///
/// Explicit source types require `verify_bodies_with_types`; this standalone
/// entry point admits only untyped mathematical AST declarations.
///
/// Returns the three-way report; the caller decides failure (violated) and
/// warning (unproven) handling. Bodies whose surface is outside the
/// pure-integer prover's reach are skipped — never wrongly proven, never
/// falsely rejected.
///
/// # Gating
/// Callers enable this only under `BuildOptions.verify_bodies`; with the flag
/// off (the default) the historical consistency-only behaviour is unchanged.
pub fn verify_bodies(items: &[TopLevel]) -> BodyReport {
    verify_bodies_with_types(items, &|_| crate::domain::ScalarModel::Unsupported)
}

/// Verify source declarations with compiler-resolved scalar semantics. The
/// resolver must account for the selected target and user operator overrides.
/// Untyped AST variables retain the standalone API's mathematical word model.
///
/// This standalone entry point supplies no additional source-gate facts; use
/// [`verify_bodies_with_gate_facts`] when the caller has already checked for a
/// source convergence gate. The AST detector still guards every body.
pub fn verify_bodies_with_types(
    items: &[TopLevel],
    resolve: &crate::domain::TypeResolver<'_>,
) -> BodyReport {
    verify_bodies_with_gate_facts(items, resolve, &|_| false)
}

/// Verify source declarations with compiler-resolved scalar semantics and an
/// additional caller-supplied source convergence-gate veto.
///
/// `has_checked_gate` receives the original top-level item index, including
/// through `Export`/`SyncGroup` wrappers and regardless of skipped items. Its
/// result is ORed with the AST `contains_gate` guard on the normalized source
/// body: a caller can add vetoes but can never suppress the AST guard. Source
/// detection runs before call lowering introduces synthetic `Gate` facts,
/// which are assumptions rather than source control flow. On a source gate, a
/// txn retry can bypass its postcondition, so proven and undecided outcomes
/// become skipped while concrete violations are still reported.
pub fn verify_bodies_with_gate_facts(
    items: &[TopLevel],
    resolve: &crate::domain::TypeResolver<'_>,
    has_checked_gate: &dyn Fn(usize) -> bool,
) -> BodyReport {
    verify_bodies_with_checked_outputs(items, resolve, has_checked_gate, &|_| None)
}

/// Verify source declarations with compiler-resolved scalar semantics, a
/// caller-supplied source convergence-gate veto, and independently checked
/// output models. `checked_output` receives the original top-level item index.
/// A `Some` model must agree with the resolved AST output; a mismatch is
/// prevented from proving the body, while source violations remain visible.
pub fn verify_bodies_with_checked_outputs(
    items: &[TopLevel],
    resolve: &crate::domain::TypeResolver<'_>,
    has_checked_gate: &dyn Fn(usize) -> bool,
    checked_output: &dyn Fn(usize) -> Option<crate::domain::ScalarModel>,
) -> BodyReport {
    verify_with_evidence(
        items,
        resolve,
        &|index| (has_checked_gate(index), checked_output(index)),
        None,
        &|_| None,
    )
}

/// Collect modular proof dependencies only for an explicit report request.
pub fn verify_with_evidence(
    items: &[TopLevel],
    resolve: &crate::domain::TypeResolver<'_>,
    checked: &dyn Fn(usize) -> (bool, Option<crate::domain::ScalarModel>),
    evidence: Option<&mut evidence::Evidence>,
    project: &dyn Fn(&TopLevel) -> Option<TopLevel>,
) -> BodyReport {
    verify_with_indexed_evidence(items, resolve, checked, evidence, &|_, item| project(item))
}

/// 2026-12-31: literal normalization can clone declarations. Carry the
/// original index through normalization so HIR consumers can bind each
/// projection to its own declaration even for overloaded names.
pub fn verify_with_indexed_evidence(
    items: &[TopLevel],
    resolve: &crate::domain::TypeResolver<'_>,
    checked: &dyn Fn(usize) -> (bool, Option<crate::domain::ScalarModel>),
    evidence: Option<&mut evidence::Evidence>,
    project: &dyn Fn(usize, &TopLevel) -> Option<TopLevel>,
) -> BodyReport {
    verify_projected(items, resolve, checked, evidence, &|index, item, _| {
        project(index, item)
    })
}

/// 2027-01-01: pair the original contract with checked HIR before any
/// constant substitution. Only specialize the private projection afterward.
/// Summaries and modular contracts still see the ordinary declarations.
pub fn verify_with_source_evidence(
    items: &[TopLevel],
    resolve: &crate::domain::TypeResolver<'_>,
    checked: &dyn Fn(usize) -> (bool, Option<crate::domain::ScalarModel>),
    evidence: Option<&mut evidence::Evidence>,
    project: &dyn Fn(usize, &TopLevel) -> Option<TopLevel>,
) -> BodyReport {
    verify_projected(items, resolve, checked, evidence, &|index, _, known| {
        let mut projected = project(index, &items[index])?;
        literals::specialize(&mut projected, known);
        Some(projected)
    })
}

fn verify_projected(
    items: &[TopLevel],
    resolve: &crate::domain::TypeResolver<'_>,
    checked: &dyn Fn(usize) -> (bool, Option<crate::domain::ScalarModel>),
    mut evidence: Option<&mut evidence::Evidence>,
    project: &dyn Fn(usize, &TopLevel, &literals::Values) -> Option<TopLevel>,
) -> BodyReport {
    let mut report = BodyReport::default();
    let globals = crate::domain::global_names(items);
    // C3: value summaries let a body be proved through the helpers it calls.
    // Computed once, up front, so the result never depends on item order.
    let known = literals::values(items, resolve);
    let normalized = literals::normalize(items, &known);
    let items = || normalized.iter().map(|item| item.as_ref());
    let sums = build_summaries(items(), resolve, &globals);
    // Declared postconditions, usable as facts about a call term. Computed once so
    // a verdict never depends on item order.
    let contracts = build_call_contracts(items());
    for (item_index, item) in items().enumerate() {
        let projected = project(item_index, item, &known);
        let item = projected.as_ref().unwrap_or(item);
        let Some((name, contract, body)) = proof_target(item) else {
            continue;
        };
        // Representation casts are erased before admission: they are identity on
        // the word (spec 15.6), and leaving them in would refuse the body as "an
        // unsupported expression". Conversions stay, so they keep being skipped.
        let value_types = declared_value_types(item);
        let normalized_body = normalize_representation_casts(body, &value_types);
        // A source-level convergence gate `[c];` jumps back to the loop header
        // without passing the postcondition check. The straight-line walker
        // models only its true path, so inferred-loop obligations must not be
        // claimed for a body that can retry through a gate. Calls lowered below
        // insert synthetic Gate facts; those are assumptions, not control flow,
        // which is why both checks run before call lowering.
        // The caller's checked-gate fact is ORed in as an extra veto, never
        // replacing the AST detector.
        let (has_gate, output) = checked(item_index);
        let source_has_gate = has_gate || contains_gate(&normalized_body);
        // 2026-11-19: facts belong to the call's evaluation point and path.
        // Gate snapshotting must see current arguments, before the surrounding
        // assignment changes them; branch-local calls cannot constrain entry.
        let mut trace = evidence::Trace::new(evidence.is_some());
        let lower = |trace: &mut evidence::Trace| {
            calls::lower(
                &normalized_body,
                &contracts,
                (name, contract),
                value_types.keys(),
                trace,
            )
        };
        let lowered = lower(&mut trace);
        let verify = |body: &[Statement]| {
            let mut result = BodyReport::default();
            let report = &mut result;
            // A loop carrying an `invariant` annotation is proved by its three
            // Hoare obligations, not as one straight-line body. Each obligation is
            // loop-free, so the ordinary path walk discharges it.
            // 2026-11-15 (phase 1b): Bool-typed defns declare `term` as `Bool` in
            // the SMT query. Resolve the AST output rather than matching a type name.
            let (ast_output, bool_params) = signature_models(item, resolve);
            let context = BodyContext {
                item,
                name,
                contract,
                body,
                sums: &sums,
                sorts: crate::smt::encoding::BodySorts {
                    term: None,
                    bool_params: &bool_params,
                },
                source_has_gate,
            };
            if let Some(reason) = admission_reason(&context, resolve, &globals, &value_types) {
                report.skipped.push(format!("{name}: {reason}"));
                return (result, false);
            }
            if !source_has_gate && let Some(outcome) = induction::check(item, resolve, output) {
                let proved = matches!(outcome, VerifiedBody::Proven);
                record_verified(report, name, outcome);
                return (result, proved);
            }
            verify_signature(report, context, ast_output, output);
            (result, false)
        };
        let (result, certified) = verify(&lowered);
        trace.induction = certified;
        if let Some(graph) = evidence.as_deref_mut() {
            graph.record((item_index, name), &result, trace, |omit| {
                verify(&lower(omit)).0
            });
        }
        report.append(result);
    }
    emit_profile();
    report
}

fn emit_profile() {
    // Emit Z3 escalation histogram when profiling is active.
    // This fires once per top-level verify_bodies_with_types call — callers can
    // grep for "Z3 profile" to collect data without the feature enabled.
    #[cfg(feature = "z3-profile")]
    z3_profile::report();
}

// Skip unwritten contracts — `[true][true]` placeholders are not
// propositions to prove.
fn proof_target(item: &TopLevel) -> Option<(&str, &crate::ast::Contract, &[Statement])> {
    contract_target(item).filter(|(_, c, _)| c.explicit && !trivially_true(&c.post_condition))
}

fn admission_reason(
    ctx: &BodyContext<'_>,
    resolve: &crate::domain::TypeResolver<'_>,
    globals: &HashSet<String>,
    value_types: &HashMap<String, Type>,
) -> Option<String> {
    const HANDLE_CLAIM: &str = "a handle-returning contract about the value is outside the word model (length claims are modelled)";
    crate::domain::unsupported_declaration(ctx.item, resolve, globals)
        .or_else(|| endpoints::unsupported(ctx.item, resolve))
        .or_else(|| unsupported_length_reflection(ctx.body, value_types))
        .or_else(|| {
            unsupported_handle_claim(ctx.item, &ctx.contract.post_condition)
                .then(|| HANDLE_CLAIM.into())
        })
}

fn unsupported_handle_claim(item: &TopLevel, post: &Expr) -> bool {
    if !returns_opaque_handle(item) {
        return false;
    }
    // A handle-returning contract is a claim about text or length, not about
    // a word. Say so as a skip: the model examined nothing to refute.
    // No `mentions_ident` test: a handle postcondition reaches `term` through
    // wrappers (`CharCount#(term)`), which that walker does not descend into —
    // and every trivially-true post is filtered out above anyway.
    // Length *equations* between handles are outside the model too: the
    // prover knows each length atom and that it is non-negative, not that
    // `CharCount#(a + b) == CharCount#(a) + CharCount#(b)`.
    let bases = length_bases(post);
    let relates_two_lengths = bases.len() > 1;
    // Nothing about the returned handle is claimed at all (`[i == count]` on a
    // String-returning txn): examining it proves nothing while its body's
    // handle semantics stay unmodelled, so it stays a skip.
    let silent_about_handle = bases.is_empty();
    let undecidable_length_claim = !length_claim_decidable(post);
    mentions_term_as_value(post)
        || relates_two_lengths
        || silent_about_handle
        || undecidable_length_claim
}

/// Everything the post-admission body verifier needs for one declaration.
struct BodyContext<'a> {
    item: &'a TopLevel,
    name: &'a str,
    contract: &'a Contract,
    body: &'a [Statement],
    sums: &'a HashMap<String, Summary>,
    sorts: crate::smt::encoding::BodySorts<'a>,
    source_has_gate: bool,
}

/// 2026-12-21: a conflicting result model cannot license a proof. Replay
/// under the source signature so a known violation still fails the build.
fn verify_signature(
    report: &mut BodyReport,
    mut ctx: BodyContext<'_>,
    source: Option<crate::domain::ScalarModel>,
    checked: Option<crate::domain::ScalarModel>,
) {
    let mismatch = checked.is_some() && checked != source;
    let model = if mismatch { source } else { checked.or(source) };
    ctx.sorts.term = (model == Some(crate::domain::ScalarModel::Bool))
        .then_some(crate::smt::encoding::Sort::Boolean);
    if !mismatch {
        return verify_with_loop_fallback(report, &ctx);
    }
    let mut replay = BodyReport::default();
    verify_with_loop_fallback(&mut replay, &ctx);
    report.violated.extend(replay.violated);
    report.skipped.push(format!(
        "{}: checked output model disagrees with the resolved AST output",
        ctx.name
    ));
}

/// Verify generated loop obligations when present; otherwise run the ordinary
/// body walk with the convergent-txn limitation boundary.
fn verify_with_loop_fallback(report: &mut BodyReport, ctx: &BodyContext<'_>) {
    // A `defn` returns from the callable on `term`; a `txn`/`node` is a
    // convergence loop whose `term` only ends the current pass, so only the
    // former owes its early returns to the exit postcondition.
    let early_returns_end_callable = transaction_of(ctx.item).is_none();
    if let Some((obligations, selected_loop)) =
        select_loop_obligations(ctx, early_returns_end_callable)
    {
        // A refutation that rests on an abstract invariant state is only a
        // concrete program violation when bounded replay from the real prefix
        // reaches it. Otherwise it is an unresolved proof obligation.
        let concrete_return_violation = selected_loop
            .filter(|_| early_returns_end_callable)
            .map(|at| concrete_loop_return_violation(ctx, at));
        verify_loop_obligations(report, ctx, obligations, concrete_return_violation);
        return;
    }
    let mut outcome = verify_body(
        (&ctx.contract.pre_condition, &ctx.contract.post_condition),
        ctx.body,
        ctx.sums,
        ctx.sorts,
    );
    if early_returns_end_callable
        && matches!(outcome, VerifiedBody::Skipped(_))
        && let Some(violation) = independent_violation(ctx)
    {
        outcome = violation;
    }
    if !is_unannotated_callable_txn(ctx.item) {
        record_verified(report, ctx.name, outcome);
        return;
    }
    // 2026-12-20 (issue #319): `[c];` inside a txn retries the loop without
    // passing the postcondition check. The straight-line walker models only
    // the true gate path, so do not use it to claim the exit contract. A
    // concrete violation found on the modeled path is still reported.
    if ctx.source_has_gate {
        let gate_skip = VerifiedBody::Skipped(
            "convergent txn loop uses a convergence gate; the gate retry path is outside the single-pass body model"
                .to_string(),
        );
        match outcome {
            VerifiedBody::Proven | VerifiedBody::Undecided(_) => {
                record_verified(report, ctx.name, gate_skip)
            }
            other => record_verified(report, ctx.name, other),
        }
        return;
    }
    match outcome {
        VerifiedBody::Undecided(why) => {
            if let Some(obligations) = inferred_convergent_obligations(
                ctx.item,
                ctx.name,
                ctx.contract,
                ctx.body,
                ctx.sums,
            ) {
                verify_obligations(report, ctx, obligations, None);
            } else {
                // The one-pass walk is sound when it succeeds (the loop exits
                // after one pass), but an Undecided result does not mean the
                // body is wrong: it means the verifier has no loop proof.
                record_verified(
                    report,
                    ctx.name,
                    VerifiedBody::Skipped(format!(
                        "convergent txn loop without an inferred invariant; loop exit contract is outside the single-pass body model ({why})"
                    )),
                );
            }
        }
        other => record_verified(report, ctx.name, other),
    }
}

/// Choose the first applicable proof bundle and remember a foreach loop index
/// when the bundle came from one.
fn select_loop_obligations(
    ctx: &BodyContext<'_>,
    early_returns_end_callable: bool,
) -> Option<(Vec<(String, Expr, Expr, Vec<Statement>)>, Option<usize>)> {
    if let Some((obligations, at)) =
        loop_obligations(ctx.name, ctx.contract, ctx.body, early_returns_end_callable)
    {
        return Some((obligations, Some(at)));
    }
    if let Some((obligations, at)) =
        inferred_loop_obligations(ctx.name, ctx.contract, ctx.body, early_returns_end_callable)
    {
        return Some((obligations, Some(at)));
    }
    convergent_obligations(ctx.item, ctx.name, ctx.contract, ctx.body)
        .map(|obligations| (obligations, None))
}

/// Dispatch a bundle through the transaction convergence-gate veto.
fn verify_loop_obligations(
    report: &mut BodyReport,
    ctx: &BodyContext<'_>,
    obligations: Vec<(String, Expr, Expr, Vec<Statement>)>,
    concrete_return_violation: Option<bool>,
) {
    if transaction_of(ctx.item).is_some() && ctx.source_has_gate {
        verify_gated_transaction_obligations(report, ctx, obligations, concrete_return_violation);
        return;
    }
    verify_obligations(report, ctx, obligations, concrete_return_violation);
}

/// Run a bundle of generated loop obligations and record each verdict.
fn verify_obligations(
    report: &mut BodyReport,
    ctx: &BodyContext<'_>,
    obligations: Vec<(String, Expr, Expr, Vec<Statement>)>,
    concrete_return_violation: Option<bool>,
) {
    let mut outcomes = Vec::with_capacity(obligations.len());
    let mut all_proven = true;
    for (obligation, pre, post, obligation_body) in obligations {
        let outcome = qualify_return_loop(
            &obligation,
            verify_body((&pre, &post), &obligation_body, ctx.sums, ctx.sorts),
            concrete_return_violation,
        );
        if !matches!(outcome, VerifiedBody::Proven) {
            all_proven = false;
        }
        outcomes.push((obligation, outcome));
    }
    // A decomposed proof is a conjunction: a sibling that failed means the
    // callable's contract was not proved, whatever the other obligations say.
    // Reporting those siblings as proven would let a consumer read a partial
    // set as a proof of the whole body.
    for (obligation, outcome) in outcomes {
        if all_proven || !matches!(outcome, VerifiedBody::Proven) {
            record_verified(report, &obligation, outcome);
        }
    }
}

/// A loop-body return VC that fails only under an abstract invariant state is
/// not a concrete counterexample. Promote it to a violation only when bounded
/// replay from the executed prefix reached a failing return.
fn qualify_return_loop(
    obligation: &str,
    outcome: VerifiedBody,
    concrete_return_violation: Option<bool>,
) -> VerifiedBody {
    if !obligation.ends_with("_return_loop")
        || !matches!(outcome, VerifiedBody::Violated(_))
        || matches!(concrete_return_violation, Some(true))
    {
        return outcome;
    }
    VerifiedBody::Undecided(
        "the invariant admits a return path that bounded concrete replay did not witness; strengthen the invariant or shorten the loop"
            .to_string(),
    )
}

/// A transaction with a source convergence gate can retry from the gate
/// without checking its postcondition. Its loop obligations therefore cannot
/// claim a proof, but a concrete violation is still a real failure.
fn verify_gated_transaction_obligations(
    report: &mut BodyReport,
    ctx: &BodyContext<'_>,
    obligations: Vec<(String, Expr, Expr, Vec<Statement>)>,
    concrete_return_violation: Option<bool>,
) {
    let mut violated = false;
    for (obligation, pre, post, obligation_body) in obligations {
        let outcome = qualify_return_loop(
            &obligation,
            verify_body((&pre, &post), &obligation_body, ctx.sums, ctx.sorts),
            concrete_return_violation,
        );
        if matches!(outcome, VerifiedBody::Violated(_)) {
            violated = true;
            record_verified(report, &obligation, outcome);
        }
    }
    if !violated {
        record_verified(
            report,
            ctx.name,
            VerifiedBody::Skipped(
                "convergent txn loop uses a convergence gate; the gate retry path is outside the single-pass body model"
                    .to_string(),
            ),
        );
    }
}

/// Result of applying the admission and inlining boundary to one body.
///
/// Kept separate from report mutation so the caller can turn an undecidable
/// convergent-txn one-pass result into the sharper "loop reasoning unavailable"
/// skip while leaving violations and admission failures untouched.
enum VerifiedBody {
    Proven,
    Undecided(String),
    Violated(String),
    Skipped(String),
    UnsortedContract,
}

/// Record one body verification outcome in the report.
fn record_verified(report: &mut BodyReport, name: &str, outcome: VerifiedBody) {
    match outcome {
        VerifiedBody::Proven => report.proven.push(name.to_string()),
        VerifiedBody::Undecided(why) => report.unproven.push(format!("{name}: {why}")),
        VerifiedBody::Violated(why) => report.violated.push(format!("{name}: {why}")),
        VerifiedBody::Skipped(reason) => report.skipped.push(format!("{name}: {reason}")),
        VerifiedBody::UnsortedContract => report.unproven.push(format!(
            "{name}: unsupported or ill-sorted word-model contract"
        )),
    }
}

// 2026-12-31 (#339): a blocked continuation cannot invalidate an earlier
// return or the opposite branch. Reuse the ordinary admission, sort and
// feasibility checks on a private underapproximation. Halt cuts a path
// without emitting a result. Only refutations can escape this replay.
// Retire this projection when the path walker represents blocked states.
fn independent_violation(ctx: &BodyContext<'_>) -> Option<VerifiedBody> {
    let body = independent_paths(ctx.body, ctx.sums);
    if !has_callable_return(&body) {
        return None;
    }
    let contract = (&ctx.contract.pre_condition, &ctx.contract.post_condition);
    match verify_body(contract, &body, ctx.sums, ctx.sorts) {
        violation @ VerifiedBody::Violated(_) => Some(violation),
        _ => None,
    }
}

fn independent_paths(body: &[Statement], sums: &HashMap<String, Summary>) -> Vec<Statement> {
    let mut kept = Vec::new();
    for stmt in body {
        let Some(next) = independent_statement(stmt, sums) else {
            kept.push(Statement::Halt);
            break;
        };
        kept.push(next);
    }
    kept
}

fn independent_statement(stmt: &Statement, sums: &HashMap<String, Summary>) -> Option<Statement> {
    match stmt {
        Statement::Guarded(cond, inner) if expr_reason(cond, sums).is_none() => Some(
            Statement::Guarded(cond.clone(), independent_paths(inner, sums)),
        ),
        Statement::Expression(Expr::Match(subject, arms)) => {
            let arms = independent_arms(arms, sums)?;
            match_table_reason(subject, &arms, sums)
                .is_none()
                .then(|| Statement::Expression(Expr::Match(subject.clone(), arms)))
        }
        // A process exit is not a return from this callable.
        Statement::EndProgram(_) => None,
        _ => statement_reason(stmt, sums).is_none().then(|| stmt.clone()),
    }
}

fn independent_arms(
    arms: &[crate::ast::MatchArm],
    sums: &HashMap<String, Summary>,
) -> Option<Vec<crate::ast::MatchArm>> {
    let mut kept = Vec::new();
    for arm in arms {
        if !matches!(arm.pattern, crate::ast::Pattern::Wildcard) {
            return None;
        }
        let mut selected = arm.clone();
        if arm
            .guard
            .as_ref()
            .is_some_and(|g| expr_reason(g, sums).is_some())
        {
            // Later arms depend on the unknown guard being false.
            selected.guard = None;
            selected.body = Box::new(Expr::Block(vec![Statement::Halt]));
            kept.push(selected);
            break;
        }
        match arm.body.as_ref() {
            Expr::Block(body) => *selected.body = Expr::Block(independent_paths(body, sums)),
            expr if expr_reason(expr, sums).is_some() => {
                *selected.body = Expr::Block(vec![Statement::Halt])
            }
            _ => {}
        }
        kept.push(selected);
    }
    Some(kept)
}

/// Apply the same admission and inlining boundary to ordinary bodies and
/// generated loop obligations. Calls must have independently admitted summaries.
fn verify_body(
    contract: (&Expr, &Expr),
    body: &[Statement],
    sums: &HashMap<String, Summary>,
    sorts: crate::smt::encoding::BodySorts<'_>,
) -> VerifiedBody {
    let reason = unsupported_reason(body, sums)
        .or_else(|| crate::domain::unsupported_expression(contract.0))
        .or_else(|| crate::domain::unsupported_expression(contract.1));
    if let Some(reason) = reason {
        return VerifiedBody::Skipped(reason);
    }
    // 2026-11-15 (phase 1b): Bool-typed defns are gated with `supported_boolean`
    // on the postcondition (the SMT query declares `term` as `Bool`, so
    // `term == (n >= 10)` encodes as Bool == Bool). Int-typed defns keep the
    // word-model gate. Both gates encode to the same SMT-LIB Boolean sort;
    // the difference is only which operand sorts the encoder admits.
    // 2026-12-21: the preflight and solver must share parameter sorts too.
    // Skipping preflight for Bool would allow ill-sorted symbolic proofs.
    // 2026-11-15 (phase 1b): the PRECONDITION is gated with the term-sort
    // aware encoder (a Bool defn's `[pre]` may mention `term` as Bool);
    // the POSTCONDITION keeps `supported_word_postcondition` for the word
    // model — it special-cases `Field` expressions that the strict
    // `expect` encoder rejects. For Bool defns the postcondition is gated
    // with the term-sort aware encoder instead, since `term` is declared
    // `Bool` and comparisons like `term == (x == 0)` encode as Bool == Bool.
    let pre_ok = crate::smt::supported_boolean_with_sorts(contract.0, sorts);
    let post_ok = match sorts.term {
        Some(crate::smt::encoding::Sort::Boolean) => {
            crate::smt::supported_boolean_with_sorts(contract.1, sorts)
        }
        _ => crate::smt::supported_word_postcondition_with_sorts(contract.1, sorts),
    };
    if !pre_ok || !post_ok {
        return VerifiedBody::UnsortedContract;
    }
    // Substitute only summarized callees so the path walk sees a flat body.
    let Ok(flattened) = inline_body(body, sums) else {
        return VerifiedBody::Skipped("a call could not be inlined".to_string());
    };
    match verify_one_with_sorts(contract.0, contract.1, &flattened, sorts) {
        BodyOutcome::Proven => VerifiedBody::Proven,
        BodyOutcome::Unproven(why) => VerifiedBody::Undecided(why),
        BodyOutcome::Violated(why) => VerifiedBody::Violated(why),
    }
}

/// Extract (name, contract, body) from a top-level item, looking one level
/// into Export/SyncGroup wrappers so wrapped txns are verified too.
fn contract_target(item: &TopLevel) -> Option<(&str, &crate::ast::Contract, &[Statement])> {
    match item {
        TopLevel::Definition(d) => Some((&d.name, &d.contract, d.body.as_slice())),
        TopLevel::Transaction(t) => Some((&t.name, &t.contract, t.body.as_slice())),
        TopLevel::Export(e) => contract_target(e.inner.as_ref()),
        TopLevel::SyncGroup { item: inner, .. } => contract_target(inner.as_ref()),
        _ => None,
    }
}

/// Declared postconditions available as facts about a call term.
///
/// Keyed by callee name. Only declarations with an **explicit, non-trivial**
/// postcondition qualify, and a postcondition that folds to literal `false` is
/// dropped — an inconsistent declaration must not poison unrelated obligations.
type CallContracts = HashMap<String, (Vec<String>, Expr, usize)>;

/// Collect the usable postconditions of a body of items.
///
/// Contracts are this project's source of truth, so a callee's declared post is a
/// legitimate fact about the call *term*. This is the same rule the call gate
/// already applies to preconditions (`post_facts_for_term`), now available to the
/// body prover — which is what makes memory-reading accessors (`byte_at`,
/// `byte_raw`) and recursive helpers (`pow2`, `pow10`, `trunc`) usable at call
/// sites: their bodies can never earn a value summary, but their contracts are
/// declared.
fn build_call_contracts<'a>(items: impl Iterator<Item = &'a TopLevel>) -> CallContracts {
    let mut out: CallContracts = HashMap::new();
    let mut collect = |name: &str,
                       params: &[(String, Type)],
                       contract: &crate::ast::Contract,
                       output: Option<&crate::ast::OutputType>| {
        if !contract.explicit || trivially_true(&contract.post_condition) {
            return;
        }
        if matches!(contract.post_condition, Expr::Bool(false)) {
            return;
        }
        // Scope: only contracts that bound the result against an exact
        // constant. Those are the ones whose fact a caller can actually use
        // (`byte_at` -> `[0, 255]`, `task_status` -> `[0, 4]`). A
        // value-relational post (`term == a + 1`) would replace a call with an
        // atom that says nothing about the value, turning bodies that used to
        // be skipped into unproven ones — widening the diagnostic without
        // widening the proof.
        if !bounds_result_against_constant(&contract.post_condition) {
            return;
        }
        out.insert(
            name.to_string(),
            (
                params.iter().map(|(n, _)| n.clone()).collect(),
                contract.post_condition.clone(),
                tuple_arity(output),
            ),
        );
    };
    for item in items {
        match item {
            TopLevel::Definition(d) => {
                // 2027-01-02 (#349): a recursive entry requirement is local
                // to the edge. Until call lowering proves it, withhold the fact.
                if !trivially_true(&d.contract.pre_condition) && induction::recursive(d) {
                    continue;
                }
                collect(&d.name, &d.parameters, &d.contract, d.output_type.as_ref())
            }
            TopLevel::Transaction(t) => {
                collect(&t.name, &t.parameters, &t.contract, t.output_type.as_ref())
            }
            _ => {}
        }
    }
    out
}

/// How many scalar fields a callee's result splits into.
///
/// A single value is one field; a tuple result is one field per element, so a
/// caller can read `term.0`, `term.1`, … through `bind_output`. This is the
/// arity that turns a declared tuple postcondition into per-field facts at the
/// call site (value-summaries phase 2). A `Named`/`Union`/`Array` result stays
/// single-field: it is not a tuple, and splitting it would invent structure the
/// model does not have.
fn tuple_arity(output: Option<&crate::ast::OutputType>) -> usize {
    match output {
        // `-> (A, B)` is written as one tuple *type*, so it reaches the AST as a
        // `Single(Type::Tuple(..))`; an `OutputType::Tuple` is the same shape
        // spelled structurally. Both split per field.
        Some(crate::ast::OutputType::Single(crate::ast::Type::Tuple(fields)))
            if fields.len() > 1 =>
        {
            fields.len()
        }
        Some(crate::ast::OutputType::Tuple(fields)) if fields.len() > 1 => fields.len(),
        _ => 1,
    }
}

/// Postcondition facts for a call whose result is an opaque atom.
///
/// Conjuncts of the declared postcondition that speak about the result, with the
/// callee's parameters substituted by the (already rewritten) arguments and the
/// result hole replaced by this call site's atom. Only facts over the arguments
/// and the atom itself are kept, so a callee's contract can never smuggle in one
/// of the caller's locals.
///
/// This is where "contracts are the source of truth" pays off for the body
/// prover: the callee's *body* is never inspected, so memory-reading accessors
/// and recursive helpers — which can never earn a value summary — still
/// contribute what they declare.
fn post_facts_for_atom(params: &[String], post: &Expr, args: &[Expr], atoms: &[Expr]) -> Vec<Expr> {
    let mut conjuncts = Vec::new();
    split_conjuncts(post, &mut conjuncts);
    let mut allowed = std::collections::BTreeSet::new();
    for arg in args {
        allowed.extend(free_idents(arg));
    }
    allowed.extend(atoms.iter().flat_map(free_idents));
    let mut out = Vec::new();
    for conjunct in conjuncts {
        if !mentions_ident(&conjunct, "term") {
            continue;
        }
        let substituted = substitute_params(&conjunct, params, args);
        let replaced = replace_result(&substituted, atoms);
        let only_ours = free_idents(&replaced).iter().all(|id| allowed.contains(id));
        if only_ours {
            out.push(replaced);
        }
    }
    out
}

/// Split a postcondition into its top-level `&&` conjuncts.
fn split_conjuncts(expr: &Expr, out: &mut Vec<Expr>) {
    match expr {
        Expr::BinaryOp(BinaryOpKind::And, l, r) => {
            split_conjuncts(l, out);
            split_conjuncts(r, out);
        }
        other => out.push(other.clone()),
    }
}

/// Replace `term` / `__result` with a concrete expression, and each `term.N`
/// with the atom for that field.
///
/// The atom list has one entry per result field (`tuple_arity`). A bare `term`
/// names the first component, the same convention `bind_output` uses and the
/// call gate already applies; `term.N` names field `N` when the callee returns
/// more than one value.
fn replace_result(expr: &Expr, atoms: &[Expr]) -> Expr {
    match expr {
        Expr::Identifier(n) if n == "term" || n == "__result" => {
            atoms.first().cloned().unwrap_or_else(|| expr.clone())
        }
        Expr::Field(base, field) => match base.as_ref() {
            Expr::Identifier(n) if n == "term" || n == "__result" => field
                .parse::<usize>()
                .ok()
                .and_then(|index| atoms.get(index).cloned())
                .unwrap_or_else(|| expr.clone()),
            _ => Expr::Field(Box::new(replace_result(base, atoms)), field.clone()),
        },
        Expr::BinaryOp(k, l, r) => Expr::BinaryOp(
            *k,
            Box::new(replace_result(l, atoms)),
            Box::new(replace_result(r, atoms)),
        ),
        Expr::UnaryOp(k, inner) => Expr::UnaryOp(*k, Box::new(replace_result(inner, atoms))),
        Expr::Call(name, args, id) => Expr::Call(
            name.clone(),
            args.iter().map(|a| replace_result(a, atoms)).collect(),
            *id,
        ),
        Expr::MethodCall(recv, m, args, id) => Expr::MethodCall(
            Box::new(replace_result(recv, atoms)),
            m.clone(),
            args.iter().map(|a| replace_result(a, atoms)).collect(),
            *id,
        ),
        Expr::Index(base, idx) => Expr::Index(
            Box::new(replace_result(base, atoms)),
            Box::new(replace_result(idx, atoms)),
        ),
        Expr::Cast(inner, ty) => Expr::Cast(Box::new(replace_result(inner, atoms)), ty.clone()),
        Expr::Reflect(base, target, kind) => {
            Expr::Reflect(Box::new(replace_result(base, atoms)), target.clone(), *kind)
        }
        Expr::Consume(inner) => Expr::Consume(Box::new(replace_result(inner, atoms))),
        other => other.clone(),
    }
}

/// Whether a postcondition bounds the result against an exact constant.
///
/// The only facts a caller can act on without a value model. A pure-constant
/// expression such as `1 << 52` denotes one exact word just like a decimal
/// literal. Anything else (`term == a + 1`, `CharCount#(term) == 1`) is a
/// relation this prover cannot use, and substituting the call for an atom
/// would only convert a skip into an unproven verdict.
fn bounds_result_against_constant(post: &Expr) -> bool {
    /// A result hole: the whole value (`term`) or one field of it (`term.N`).
    /// The field form is what a multi-field callee declares, so accepting it is
    /// what lets a tuple-returning callee's contract reach its call site
    /// (value-summaries phase 2).
    fn is_term(expr: &Expr) -> bool {
        match expr {
            Expr::Identifier(n) => n == "term",
            Expr::Field(base, _) => matches!(base.as_ref(), Expr::Identifier(n) if n == "term"),
            _ => false,
        }
    }
    fn constant(expr: &Expr) -> bool {
        constant_word(expr).is_some()
    }
    let mut conjuncts = Vec::new();
    split_conjuncts(post, &mut conjuncts);
    conjuncts.iter().any(|c| match c {
        Expr::BinaryOp(
            BinaryOpKind::Ge | BinaryOpKind::Le | BinaryOpKind::Gt | BinaryOpKind::Lt,
            l,
            r,
        ) => (is_term(l) && constant(r)) || (constant(l) && is_term(r)),
        _ => false,
    })
}

/// Declared types of an item's parameters and `let` bindings.
///
/// Representation casts are keyed on the *pair* of types, not on the target
/// alone (`String as Int` is a parse, `(s as Data) as Int` is the address), so
/// the cast normalizer needs the source type too — and the AST's `Cast` node
/// carries only the target.
fn declared_value_types(item: &TopLevel) -> HashMap<String, Type> {
    let mut out = HashMap::new();
    match item {
        TopLevel::Definition(d) => {
            for (name, ty) in &d.parameters {
                out.insert(name.clone(), ty.clone());
            }
            collect_let_types(&d.body, &mut out);
        }
        TopLevel::Transaction(t) => {
            for (name, ty) in &t.parameters {
                out.insert(name.clone(), ty.clone());
            }
            collect_let_types(&t.body, &mut out);
        }
        TopLevel::Export(e) => out.extend(declared_value_types(e.inner.as_ref())),
        TopLevel::SyncGroup { item: inner, .. } => out.extend(declared_value_types(inner.as_ref())),
        _ => {}
    }
    out
}

/// Collect `let name: T = ...` declarations, descending into guard blocks.
fn collect_let_types(body: &[Statement], out: &mut HashMap<String, Type>) {
    for stmt in body {
        match stmt {
            Statement::Let {
                name, ty, names, ..
            } => {
                if names.len() <= 1 {
                    if let Some(declared) = ty {
                        out.insert(name.clone(), declared.clone());
                    }
                }
            }
            Statement::Guarded(_, inner) => collect_let_types(inner, out),
            Statement::Expression(Expr::Match(_, arms)) => {
                for arm in arms {
                    if let Expr::Block(statements) = arm.body.as_ref() {
                        collect_let_types(statements, out);
                    }
                }
            }
            _ => {}
        }
    }
}

/// A custom type's protocol name, for text-free comparisons below.
fn protocol_name(ty: &Type) -> Option<&str> {
    match ty {
        Type::Custom(n) => Some(n.as_str()),
        _ => None,
    }
}

/// Reject length reflection whose base is not a handle.
///
/// `^^Length` is modelled only for `String`/`Data` (phase 2b): on those it is the
/// stored byte count. On anything else the expression stays out of the model, so
/// the body is skipped with a reason instead of gaining a length fact it has no
/// right to.
fn unsupported_length_reflection(
    body: &[Statement],
    types: &HashMap<String, Type>,
) -> Option<String> {
    fn base_reason(base: &Expr, types: &HashMap<String, Type>) -> Option<String> {
        let handle = match base {
            Expr::Identifier(name) => types
                .get(name)
                .is_some_and(|ty| matches!(protocol_name(ty), Some("String") | Some("Data"))),
            // A cast has already been resolved to its target type by now.
            Expr::Cast(_, target) => {
                matches!(protocol_name(target), Some("String") | Some("Data"))
            }
            _ => false,
        };
        (!handle).then(|| "length reflection on a non-handle value".to_string())
    }

    fn expr_reason(expr: &Expr, types: &HashMap<String, Type>) -> Option<String> {
        match expr {
            Expr::Reflect(base, target, _) if target == "Length" => base_reason(base, types),
            Expr::Call(name, args, _) if name == "CharCount#" && args.len() == 1 => {
                base_reason(&args[0], types)
            }
            Expr::BinaryOp(_, l, r) => expr_reason(l, types).or_else(|| expr_reason(r, types)),
            Expr::UnaryOp(_, inner)
            | Expr::Cast(inner, _)
            | Expr::Consume(inner)
            | Expr::Reflect(inner, _, _) => expr_reason(inner, types),
            Expr::Call(_, args, _) => args.iter().find_map(|a| expr_reason(a, types)),
            Expr::MethodCall(recv, _, args, _) => {
                expr_reason(recv, types).or_else(|| args.iter().find_map(|a| expr_reason(a, types)))
            }
            Expr::Field(base, _) => expr_reason(base, types),
            Expr::Index(base, idx) => expr_reason(base, types).or_else(|| expr_reason(idx, types)),
            Expr::Match(scrutinee, arms) => expr_reason(scrutinee, types).or_else(|| {
                arms.iter().find_map(|arm| {
                    arm.guard
                        .as_ref()
                        .and_then(|guard| expr_reason(guard, types))
                        .or_else(|| match arm.body.as_ref() {
                            Expr::Block(statements) => {
                                unsupported_length_reflection(statements, types)
                            }
                            body => expr_reason(body, types),
                        })
                })
            }),
            Expr::Block(statements) => unsupported_length_reflection(statements, types),
            _ => None,
        }
    }

    fn stmt_reason(stmt: &Statement, types: &HashMap<String, Type>) -> Option<String> {
        match stmt {
            Statement::Assign(_, e)
            | Statement::Term(Some(e))
            | Statement::EndProgram(Some(e))
            | Statement::Tail(e)
            | Statement::Gate(e)
            | Statement::Check(e)
            | Statement::Expression(e) => expr_reason(e, types),
            Statement::Let { expr, .. } => expr.as_ref().and_then(|e| expr_reason(e, types)),
            Statement::Guarded(c, inner) => {
                expr_reason(c, types).or_else(|| unsupported_length_reflection(inner, types))
            }
            _ => None,
        }
    }

    body.iter().find_map(|stmt| stmt_reason(stmt, types))
}

/// The distinct handle bases whose length a postcondition mentions.
///
/// `term^^Length >= 0` names one; `CharCount#(term) == CharCount#(a) +
/// CharCount#(b)` names three. The prover models a length atom and its
/// non-negativity, but not the algebra *between* lengths (`op Concat`), so a post
/// that relates two of them is still a claim outside the model.
fn length_bases(post: &Expr) -> std::collections::BTreeSet<String> {
    fn base_name(expr: &Expr) -> Option<String> {
        match expr {
            Expr::Identifier(n) => Some(n.clone()),
            Expr::Field(b, f) => Some(format!("{}.{}", base_name(b)?, f)),
            _ => None,
        }
    }
    fn go(expr: &Expr, out: &mut std::collections::BTreeSet<String>) {
        match expr {
            Expr::Reflect(base, target, _) if target == "Length" => {
                out.extend(base_name(base));
            }
            Expr::Call(name, args, _) if name == "CharCount#" => {
                if let Some(arg) = args.first() {
                    out.extend(base_name(arg));
                }
            }
            Expr::BinaryOp(_, l, r) => {
                go(l, out);
                go(r, out);
            }
            Expr::UnaryOp(_, inner) | Expr::Cast(inner, _) | Expr::Consume(inner) => go(inner, out),
            Expr::Field(base, _) => go(base, out),
            Expr::Index(base, idx) => {
                go(base, out);
                go(idx, out);
            }
            Expr::Call(_, args, _) => args.iter().for_each(|a| go(a, out)),
            Expr::MethodCall(recv, _, args, _) => {
                go(recv, out);
                args.iter().for_each(|a| go(a, out));
            }
            _ => {}
        }
    }
    let mut out = std::collections::BTreeSet::new();
    go(post, &mut out);
    out
}

/// Whether a handle postcondition is decidable from length non-negativity alone.
///
/// The model knows one fact about a handle's length: `len >= 0`. So the only
/// length claims it can settle are **lower bounds at or below zero** —
/// `term^^Length >= 0`, `0 <= term^^Length`. An equality (`== 1`), an upper bound,
/// or a comparison against another length is a real claim about what the body
/// built, which is content reasoning and stays out of the model.
fn length_claim_decidable(post: &Expr) -> bool {
    fn is_term_length(expr: &Expr) -> bool {
        matches!(expr, Expr::Reflect(base, target, _)
            if target == "Length" && matches!(base.as_ref(), Expr::Identifier(n) if n == "term"))
    }
    fn constant_at_most_zero(expr: &Expr) -> bool {
        constant_word(expr).is_some_and(|value| value <= 0)
    }
    let mut conjuncts = Vec::new();
    split_conjuncts(post, &mut conjuncts);
    conjuncts.iter().all(|c| {
        let mentions_length = {
            let mut bases = std::collections::BTreeSet::new();
            let mut legacy = std::collections::BTreeSet::new();
            collect_length_bases(c, &mut bases, &mut legacy);
            !bases.is_empty()
        };
        if !mentions_length {
            return true;
        }
        match c {
            Expr::BinaryOp(BinaryOpKind::Ge, l, r) => is_term_length(l) && constant_at_most_zero(r),
            Expr::BinaryOp(BinaryOpKind::Le, l, r) => is_term_length(r) && constant_at_most_zero(l),
            _ => false,
        }
    })
}

/// Collect the base names of every length atom in an expression.
fn collect_length_bases(
    expr: &Expr,
    out: &mut std::collections::BTreeSet<String>,
    seen: &mut std::collections::BTreeSet<String>,
) {
    match expr {
        Expr::Reflect(base, target, _) if target == "Length" => {
            if let Expr::Identifier(n) = base.as_ref() {
                out.insert(n.clone());
            }
        }
        Expr::Call(name, args, _) if name == "CharCount#" => {
            if let Some(Expr::Identifier(n)) = args.first() {
                out.insert(n.clone());
            }
        }
        Expr::BinaryOp(_, l, r) => {
            collect_length_bases(l, out, seen);
            collect_length_bases(r, out, seen);
        }
        Expr::UnaryOp(_, inner) | Expr::Cast(inner, _) | Expr::Consume(inner) => {
            collect_length_bases(inner, out, seen)
        }
        Expr::Field(base, _) => collect_length_bases(base, out, seen),
        Expr::Index(base, idx) => {
            collect_length_bases(base, out, seen);
            collect_length_bases(idx, out, seen);
        }
        Expr::Call(_, args, _) => args.iter().for_each(|a| collect_length_bases(a, out, seen)),
        Expr::MethodCall(recv, _, args, _) => {
            collect_length_bases(recv, out, seen);
            args.iter().for_each(|a| collect_length_bases(a, out, seen));
        }
        _ => {}
    }
}

/// Whether a postcondition mentions `term` as a *value*.
///
/// `term^^Length` / `CharCount#(term)` are length claims, and phase 2b models a
/// handle's length as a non-negative atom — those posts are answerable. Anything
/// else that mentions `term` is a claim about the text itself, which the word
/// model cannot decide. Distinguishing the two is what keeps the handle skip from
/// also discarding the length-only contracts it was never meant to cover.
fn mentions_term_as_value(post: &Expr) -> bool {
    /// The base of a length claim: `term` itself is not a value mention.
    fn length_base(expr: &Expr) -> bool {
        !matches!(expr, Expr::Identifier(n) if n == "term") && go(expr)
    }

    fn go(expr: &Expr) -> bool {
        match expr {
            // A length context: `term` there is asked about its length, not its
            // value, so it is NOT a value mention. A *deeper* base (`f(term)
            // ^^Length`) still is.
            Expr::Reflect(base, target, _) if target == "Length" => length_base(base),
            Expr::Call(name, args, _) if name == "CharCount#" => {
                args.iter().any(|a| length_base(a))
            }
            Expr::Identifier(name) => name == "term",
            Expr::BinaryOp(_, l, r) => go(l) || go(r),
            Expr::UnaryOp(_, inner) | Expr::Cast(inner, _) | Expr::Consume(inner) => go(inner),
            Expr::Field(base, _) => go(base),
            Expr::Index(base, idx) => go(base) || go(idx),
            Expr::Call(_, args, _) => args.iter().any(go),
            Expr::MethodCall(recv, _, args, _) => go(recv) || args.iter().any(go),
            _ => false,
        }
    }
    // `term^^Length` reaches us as `Reflect(term, "Length")`. Inside that node we
    // must not treat `term` as a value mention, so the walk starts at the node
    // itself rather than at its base.
    go(post)
}

/// Whether the declaration returns a `String`/`Data` handle.
///
/// A postcondition about a handle is a claim about text or length, which is a
/// separate gate (phase 2a admits handles as opaque words, not their contents).
/// Reporting such a declaration as *unproven* would be a category error: nothing
/// was decided against it, so it is a skip with a reason.
fn returns_opaque_handle(item: &TopLevel) -> bool {
    let item = match item {
        TopLevel::Export(e) => e.inner.as_ref(),
        TopLevel::SyncGroup { item, .. } => item.as_ref(),
        other => other,
    };
    let output = match item {
        TopLevel::Definition(d) => d.output_type.as_ref(),
        TopLevel::Transaction(t) => t.output_type.as_ref(),
        _ => None,
    };
    matches!(
        output,
        Some(OutputType::Single(ty)) if matches!(protocol_name(ty), Some("String") | Some("Data"))
    )
}

/// Whether `from as to` is a bit-preserving representation cast.
///
/// Deliberately pair-keyed. The emitter proves the distinction (2026-11-16):
/// `(s as Data) as Int` lowers to ptrtoint/inttoptr/bitcast with no call, while
/// `s as Int` inserts `str_to_int` and `n as String` inserts `int_to_str`. A
/// size-based rule ("both are words") would wrongly fold the conversions into
/// identities and turn skipped bodies into false proofs.
fn is_representation_pair(from: &Type, to: &Type) -> bool {
    matches!(
        (protocol_name(from), protocol_name(to)),
        (Some("String"), Some("Data"))
            | (Some("Data"), Some("String"))
            | (Some("Data"), Some("Int"))
            | (Some("Int"), Some("Data"))
    )
}

/// Rewrite representation casts out of a body, leaving every conversion and
/// unmodelled cast in place so admission still refuses it.
fn normalize_representation_casts(
    body: &[Statement],
    types: &HashMap<String, Type>,
) -> Vec<Statement> {
    body.iter()
        .map(|stmt| normalize_stmt_casts(stmt, types))
        .collect()
}

/// One statement's cast normalization, descending into guard blocks.
fn normalize_stmt_casts(stmt: &Statement, types: &HashMap<String, Type>) -> Statement {
    let e = |x: &Expr| normalize_expr_casts(x, types).0;
    match stmt {
        Statement::Assign(lhs, rhs) => Statement::Assign(lhs.clone(), e(rhs)),
        Statement::Let {
            name,
            names,
            ty,
            expr,
            modifiers,
        } => Statement::Let {
            name: name.clone(),
            names: names.clone(),
            ty: ty.clone(),
            expr: expr.as_ref().map(|x| e(x)),
            modifiers: modifiers.clone(),
        },
        Statement::Guarded(cond, inner) => {
            Statement::Guarded(e(cond), normalize_representation_casts(inner, types))
        }
        Statement::Term(Some(x)) => Statement::Term(Some(e(x))),
        Statement::EndProgram(Some(x)) => Statement::EndProgram(Some(e(x))),
        Statement::Tail(x) => Statement::Tail(e(x)),
        Statement::Gate(c) => Statement::Gate(e(c)),
        Statement::Check(c) => Statement::Check(e(c)),
        Statement::Expression(x) => Statement::Expression(e(x)),
        other => other.clone(),
    }
}

/// Rewrite one expression's representation casts, carrying its effective type.
///
/// The type is threaded because erasure *changes* it: `s as Data` becomes `s`,
/// but the result is a `Data`, not the `String` that `s` is declared as. Losing
/// that distinction is how `(s as Data) as Int` looks like the `String as Int`
/// *conversion* and gets refused instead of erased.
fn normalize_expr_casts(expr: &Expr, types: &HashMap<String, Type>) -> (Expr, Option<Type>) {
    match expr {
        Expr::Cast(inner, target) => {
            let (inner, inner_ty) = normalize_expr_casts(inner, types);
            let identity = inner_ty
                .as_ref()
                .is_some_and(|from| is_representation_pair(from, target));
            if identity {
                (inner, Some(target.clone()))
            } else {
                (
                    Expr::Cast(Box::new(inner), target.clone()),
                    Some(target.clone()),
                )
            }
        }
        Expr::Identifier(name) => (expr.clone(), types.get(name).cloned()),
        Expr::BinaryOp(kind, l, r) => {
            let (l, _) = normalize_expr_casts(l, types);
            let (r, _) = normalize_expr_casts(r, types);
            (Expr::BinaryOp(*kind, Box::new(l), Box::new(r)), None)
        }
        Expr::UnaryOp(kind, inner) => {
            let (inner, _) = normalize_expr_casts(inner, types);
            (Expr::UnaryOp(*kind, Box::new(inner)), None)
        }
        Expr::Call(name, args, id) => (
            Expr::Call(
                name.clone(),
                args.iter()
                    .map(|a| normalize_expr_casts(a, types).0)
                    .collect(),
                *id,
            ),
            None,
        ),
        Expr::MethodCall(recv, name, args, id) => {
            let (recv, _) = normalize_expr_casts(recv, types);
            (
                Expr::MethodCall(
                    Box::new(recv),
                    name.clone(),
                    args.iter()
                        .map(|a| normalize_expr_casts(a, types).0)
                        .collect(),
                    *id,
                ),
                None,
            )
        }
        Expr::Field(base, f) => {
            let (base, _) = normalize_expr_casts(base, types);
            (Expr::Field(Box::new(base), f.clone()), None)
        }
        Expr::Index(base, idx) => {
            let (base, _) = normalize_expr_casts(base, types);
            let (idx, _) = normalize_expr_casts(idx, types);
            (Expr::Index(Box::new(base), Box::new(idx)), None)
        }
        Expr::Consume(inner) => {
            let (inner, _) = normalize_expr_casts(inner, types);
            (Expr::Consume(Box::new(inner)), None)
        }
        Expr::Match(scrutinee, arms) => {
            let (scrutinee, _) = normalize_expr_casts(scrutinee, types);
            let arms = arms
                .iter()
                .map(|arm| crate::ast::MatchArm {
                    pattern: arm.pattern.clone(),
                    guard: arm
                        .guard
                        .as_ref()
                        .map(|guard| normalize_expr_casts(guard, types).0),
                    body: Box::new(normalize_match_body_casts(&arm.body, types)),
                })
                .collect();
            (Expr::Match(Box::new(scrutinee), arms), None)
        }
        Expr::Block(statements) => (
            Expr::Block(normalize_representation_casts(statements, types)),
            None,
        ),
        other => (other.clone(), None),
    }
}

fn normalize_match_body_casts(body: &Expr, types: &HashMap<String, Type>) -> Expr {
    match body {
        Expr::Block(statements) => Expr::Block(normalize_representation_casts(statements, types)),
        other => normalize_expr_casts(other, types).0,
    }
}

/// Resolve only signature bindings, before any body-local shadowing. Structured
/// outputs have no single term projection and retain the word-model gate.
fn signature_models(
    item: &TopLevel,
    resolve: &crate::domain::TypeResolver<'_>,
) -> (Option<crate::domain::ScalarModel>, Vec<String>) {
    let (output, params) = match item {
        TopLevel::Export(e) => return signature_models(&e.inner, resolve),
        TopLevel::SyncGroup { item, .. } => return signature_models(item, resolve),
        TopLevel::Definition(d) => (&d.output_type, &d.parameters),
        TopLevel::Transaction(t) => (&t.output_type, &t.parameters),
        _ => return (None, Vec::new()),
    };
    let model = match output {
        Some(OutputType::Single(ty)) => Some(resolve(ty)),
        _ => None,
    };
    let bool_params = params
        .iter()
        .filter(|(_, ty)| resolve(ty) == crate::domain::ScalarModel::Bool)
        .map(|(name, _)| name.clone())
        .collect();
    (model, bool_params)
}

/// Whether an expression is the literal `true` (nothing to prove).
fn trivially_true(expr: &Expr) -> bool {
    matches!(expr, Expr::Bool(true))
}

/// Prove one (pre, body, post) triple across all of the body's paths.
/// Bind identifiers that a fact pins to a single value (`a == 5`).
///
/// A point equality is a value fact, not a range. Recording it as an
/// assignment lets arithmetic over the identifier fold *while the body is
/// walked*, so the body's result and the postcondition are evaluated with the
/// same knowledge — pinning only at verdict time leaves the two sides
/// disagreeing (`a + a` already folded against an unpinned `a`).
fn pin_points(state: &mut SymbolicState, fact: &Expr) {
    match fact {
        Expr::BinaryOp(BinaryOpKind::And, left, right) => {
            pin_points(state, left);
            pin_points(state, right);
        }
        Expr::BinaryOp(BinaryOpKind::Eq, left, right) => {
            let pinned = match (left.as_ref(), right.as_ref()) {
                (Expr::Identifier(name), value) => {
                    constant_word(value).map(|value| (name.clone(), value))
                }
                (value, Expr::Identifier(name)) => {
                    constant_word(value).map(|value| (name.clone(), value))
                }
                _ => None,
            };
            if let Some((name, value)) = pinned {
                state
                    .assignments
                    .entry(name)
                    .or_insert(SymbolicValue::Literal(value, "int".to_string()));
            }
        }
        _ => {}
    }
}

fn verify_one(pre: &Expr, post: &Expr, body: &[Statement]) -> BodyOutcome {
    verify_one_with_sorts(pre, post, body, Default::default())
}

/// 2026-11-15 (plan 2026-11-15-value-summaries.md phase 1b): verify with an
/// explicit sort for `term`. Bool-typed defns pass `Some(Sort::Boolean)` so
/// the SMT query declares `term` as `Bool` and postconditions like
/// `term == (x > 5)` are well-sorted. Int-typed defns pass `None`.
fn verify_one_with_sorts(
    pre: &Expr,
    post: &Expr,
    body: &[Statement],
    sorts: crate::smt::encoding::BodySorts<'_>,
) -> BodyOutcome {
    let mut initial = SymbolicState::new(pre);
    pin_points(&mut initial, pre);
    let mut terminated = Vec::new();
    walk_block(body, initial, &mut terminated);
    if terminated.is_empty() {
        return BodyOutcome::Unproven(
            "body has no terminating value path — nothing to verify".to_string(),
        );
    }
    let mut violated: Option<String> = None;
    let mut undecided = 0usize;
    let mut first_undecided: Option<usize> = None;
    for (index, state) in terminated.iter().enumerate() {
        match reachable_verdict(post, state) {
            ProofVerdict::Holds => {}
            ProofVerdict::Violated => {
                if violated.is_none() {
                    violated = Some(render_counterexample(state));
                }
            }
            ProofVerdict::Undecided => {
                // C4: escalate an inconclusive symbolic verdict to the solver
                // before reporting "could not prove". Only a real `Sat` becomes
                // a violation; every other answer stays honest and undecided.
                let smt_result = smt_discharge(post, state, sorts);
                z3_profile_record!(post, smt_result);
                match smt_result {
                    Some(ProofVerdict::Violated) => {
                        if violated.is_none() {
                            violated = Some(render_counterexample(state));
                        }
                    }
                    Some(ProofVerdict::Holds) => {}
                    _ => {
                        undecided += 1;
                        if first_undecided.is_none() {
                            first_undecided = Some(index);
                        }
                    }
                }
            }
        }
    }
    if let Some(v) = violated {
        return BodyOutcome::Violated(format!("body can violate its postcondition: {v}"));
    }
    if undecided > 0 {
        // Name the first blocking path and render the goal. "could not prove"
        // alone leaves the author guessing which branch needs the stronger
        // fact — and that guess is what makes repairing a contract risky.
        let path = first_undecided.map_or(1, |index| index + 1);
        return BodyOutcome::Unproven(format!(
            "could not prove the postcondition on path {path} of {} (goal: {post}) — add a guard or a stronger precondition",
            terminated.len()
        ));
    }
    BodyOutcome::Proven
}

/// A refutation needs a feasible execution path. Failure to find a witness or
/// decide feasibility cannot turn an unreachable branch into a hard error.
fn reachable_verdict(post: &Expr, state: &SymbolicState) -> ProofVerdict {
    match verdict_for_path(post, state) {
        ProofVerdict::Violated => match path_feasible(state) {
            Some(true) => ProofVerdict::Violated,
            Some(false) => ProofVerdict::Holds,
            None => ProofVerdict::Undecided,
        },
        other => other,
    }
}

/// Establish a real path witness before reporting a hard violation. If the
/// simple deterministic witness fails, ask the solver about the recorded facts.
/// Unknown feasibility remains advisory, never a spurious hard rejection.
fn path_feasible(state: &SymbolicState) -> Option<bool> {
    if state
        .path_constraints
        .iter()
        .any(|fact| !crate::smt::supported_boolean(fact))
    {
        return None;
    }
    let Some(bounds) = bounds_of(state) else {
        return Some(false);
    };
    let mut witness = SymbolicState::empty();
    for name in state.path_constraints.iter().flat_map(free_idents) {
        let interval = bounds.get(&name).copied().unwrap_or(Bound::FULL);
        let value = if interval.contains(0) {
            0
        } else {
            interval.lower
        };
        witness
            .assignments
            .insert(name, SymbolicValue::int_literal(value));
    }
    if state
        .path_constraints
        .iter()
        .all(|fact| eval_post(fact, &witness, &HashMap::new()) == ProofVerdict::Holds)
    {
        return Some(true);
    }
    if !crate::smt::is_z3_available() {
        return None;
    }
    let query = crate::smt::build_vc_query(&state.path_constraints, &Expr::Bool(false));
    match crate::smt::prove_smt_formula(&query, 1000) {
        crate::smt::SmtResult::Sat(_) => Some(true),
        crate::smt::SmtResult::Unsat => Some(false),
        crate::smt::SmtResult::Unknown => None,
    }
}

/// Try to decide an Undecided path with the SMT solver (C4).
///
/// Returns `None` — leaving the caller's honest `Undecided` verdict intact —
/// when no solver is installed, when the goal falls outside the encodable
/// subset, or when the path's state cannot be substituted unambiguously (a
/// prior-state `@x` reference or an unknown value).
fn smt_discharge(
    post: &Expr,
    state: &SymbolicState,
    sorts: crate::smt::encoding::BodySorts<'_>,
) -> Option<ProofVerdict> {
    if !crate::smt::is_z3_available() {
        return None;
    }
    // Soundness: a postcondition about the returned value only means something
    // when THIS path actually bound one. If `term` reaches the solver as a free
    // variable, `facts ∧ ¬post` is trivially satisfiable and the solver would
    // manufacture a refutation for a body it never reasoned about.
    for bound in ["term", "__result"] {
        if mentions_ident(post, bound) && !state.assignments.contains_key(bound) {
            return None;
        }
    }
    let goal = substitute_all(post, &state.assignments)?;
    // Defensive: substitution must have eliminated the return projections.
    if mentions_ident(&goal, "term") || mentions_ident(&goal, "__result") {
        return None;
    }
    if !encodable(&goal) {
        return None;
    }
    let mut facts = Vec::new();
    for fact in &state.path_constraints {
        // Path constraints are facts about the state WHEN THEY WERE RECORDED —
        // the entry precondition, or a guard at that moment. Substituting the
        // FINAL assignment state into them rewrites an entry fact into the goal
        // itself (`acc == i` becomes `acc == i + 6`), so the VC becomes
        // fact ≡ goal, Z3 reports unsat, and a violated obligation is reported
        // as PROVEN. That is a false proof, the one outcome this tool must never
        // produce: the facts go to the solver exactly as they were recorded.
        if !encodable(fact) {
            return None;
        }
        facts.push(fact.clone());
    }
    if std::env::var_os("BRIEV_DIAG_VC").is_some() {
        eprintln!("[vc] facts={facts:?}");
        eprintln!("[vc] goal={goal:?}");
    }
    let query = crate::smt::build_vc_query_with_sorts(&facts, &goal, sorts);
    if std::env::var_os("BRIEV_DIAG_VC").is_some() {
        eprintln!("[vc] query=\n{query}");
    }
    match crate::smt::prove_smt_formula(&query, 1000) {
        crate::smt::SmtResult::Unsat => Some(ProofVerdict::Holds),
        // Refute only when the body's result is fully determined: with no free
        // identifier left in the goal, a model means the body contradicts its
        // contract for EVERY input. A parameter-dependent counterexample means
        // "some input violates" — real, but the stdlib's optimistic contracts
        // (`[true][term >= 0]`) hit that routinely, so those stay advisory
        // (the caller keeps `Undecided` → warning) rather than failing builds.
        crate::smt::SmtResult::Sat(_) if free_idents(&goal).is_empty() => {
            Some(ProofVerdict::Violated)
        }
        crate::smt::SmtResult::Sat(_) => None,
        crate::smt::SmtResult::Unknown => None,
    }
}

/// Free identifiers of an expression (sorted, for determinism).
pub fn free_idents(expr: &Expr) -> std::collections::BTreeSet<String> {
    let mut out = std::collections::BTreeSet::new();
    collect_idents(expr, &mut out);
    out
}

/// Accumulate identifiers into `out`.
fn collect_idents(expr: &Expr, out: &mut std::collections::BTreeSet<String>) {
    match expr {
        Expr::Identifier(name) => {
            out.insert(name.clone());
        }
        Expr::BinaryOp(_, l, r) => {
            collect_idents(l, out);
            collect_idents(r, out);
        }
        Expr::UnaryOp(_, inner) => collect_idents(inner, out),
        // A length atom is still a fact about its base handle. Keeping the base
        // identifier here makes "is the result fully determined?" see the
        // dependency (and lets summary checks notice that `s::Length` depends
        // on parameter `s`); the SMT declaration side uses
        // `encoding::length_symbol_name` separately.
        Expr::Reflect(base, target, _) if target == "Length" => collect_idents(base, out),
        Expr::Call(name, args, _) if name == "CharCount#" && args.len() == 1 => {
            collect_idents(&args[0], out)
        }
        Expr::Cast(inner, _)
        | Expr::Consume(inner)
        | Expr::Field(inner, _)
        | Expr::AddrOf(inner) => collect_idents(inner, out),
        _ => {}
    }
}

/// Maximum transitive substitution depth before the discharge gives up.
const SUBST_DEPTH_CAP: usize = 8;

/// Evaluate current expression leaves once; saved symbolic values already refer
/// to immutable entry atoms and must never be followed through later bindings.
fn substitute_all(expr: &Expr, assignments: &HashMap<String, SymbolicValue>) -> Option<Expr> {
    crate::symbolic::snapshot::expression(expr, assignments)
}

/// Whether the SMT encoder models this expression exactly.
///
/// `encode_expr_smt` silently falls back to asserting equality for operators it
/// does not know, so anything outside this set must never reach the solver.
fn encodable(expr: &Expr) -> bool {
    match expr {
        Expr::Decimal(_) | Expr::Bool(_) | Expr::Identifier(_) => true,
        Expr::BinaryOp(kind, l, r) => {
            matches!(
                kind,
                BinaryOpKind::Eq
                    | BinaryOpKind::Neq
                    | BinaryOpKind::Lt
                    | BinaryOpKind::Gt
                    | BinaryOpKind::Le
                    | BinaryOpKind::Ge
                    | BinaryOpKind::And
                    | BinaryOpKind::Or
                    | BinaryOpKind::Add
                    | BinaryOpKind::Sub
                    | BinaryOpKind::Mul
                    | BinaryOpKind::Div
                    | BinaryOpKind::Mod
            ) && encodable(l)
                && encodable(r)
        }
        Expr::UnaryOp(kind, inner) => {
            matches!(kind, UnaryOpKind::Not | UnaryOpKind::Neg) && encodable(inner)
        }
        // `s::Length` / `CharCount#(s)` already have an exact word encoding in
        // `smt::encoding`. Admit the same shapes here so the VC gate cannot
        // reject a formula the solver is able to decide. The encoder returns
        // `None` for an unrenderable base, so this remains fail-closed.
        Expr::Reflect(base, target, _) if target == "Length" => {
            crate::smt::encoding::length_symbol_name(base, Measure::Bytes).is_some()
        }
        Expr::Call(name, args, _) if name == "CharCount#" && args.len() == 1 => {
            crate::smt::encoding::length_symbol_name(&args[0], Measure::Characters).is_some()
        }
        _ => false,
    }
}

/// Whether an expression mentions `name` anywhere.
fn mentions_ident(expr: &Expr, name: &str) -> bool {
    match expr {
        Expr::Identifier(ident) => ident == name,
        Expr::BinaryOp(_, l, r) => mentions_ident(l, name) || mentions_ident(r, name),
        Expr::UnaryOp(_, inner) => mentions_ident(inner, name),
        // `term.0` mentions the result hole through its base, so a tuple
        // postcondition's conjuncts are kept (and replaced per field) instead
        // of being dropped before `replace_result` sees them.
        Expr::Field(base, _) | Expr::Reflect(base, _, _) | Expr::Cast(base, _) => {
            mentions_ident(base, name)
        }
        Expr::Consume(inner) | Expr::AddrOf(inner) => mentions_ident(inner, name),
        Expr::Call(_, args, _) => args.iter().any(|arg| mentions_ident(arg, name)),
        _ => false,
    }
}

/// Walk one statement block, forking on guard blocks.
///
/// Terminating paths (states where the returned value is bound, or the path
/// ends without a value) are appended to `terminated`; the returned vec holds
/// the states that reach the END of this block without terminating — the
/// caller decides their continuation (guard fall-through continues into the
/// enclosing block).
fn walk_block(
    body: &[Statement],
    state: SymbolicState,
    terminated: &mut Vec<SymbolicState>,
) -> Vec<SymbolicState> {
    let mut conts = vec![state];
    for stmt in body {
        if conts.is_empty() {
            break;
        }
        conts = step_all(stmt, conts, terminated);
    }
    conts
}

/// Apply one statement to every continuation state (the per-statement fan-out
/// of the path walk).
fn step_all(
    stmt: &Statement,
    conts: Vec<SymbolicState>,
    terminated: &mut Vec<SymbolicState>,
) -> Vec<SymbolicState> {
    let mut next = Vec::new();
    for st in conts {
        step_statement(stmt, st, &mut next, terminated);
    }
    next
}

/// Apply one statement to one continuation state.
fn step_statement(
    stmt: &Statement,
    st: SymbolicState,
    next: &mut Vec<SymbolicState>,
    terminated: &mut Vec<SymbolicState>,
) {
    match stmt {
        Statement::Guarded(cond, inner) => step_guard(cond, inner, st, next, terminated),
        Statement::Assign(lhs, expr) => step_assign(lhs, expr, st, next),
        Statement::Let {
            name,
            ty,
            names,
            expr: Some(e),
            ..
        } => {
            let mut s = st;
            // `names` holds the declared names; a plain `let x = e;` has one.
            if names.len() <= 1 {
                s.assign(name, e);
                // 2026-12-06 (typed-asm plan C2): a range-typed binding's
                // bound is a fact, not a runtime check. Planted here — the
                // body prover's own executor is this walker, not
                // symbolic::enumerate_paths — so the fact is visible to the
                // postcondition VC (Rule 25: the proof removes the check).
                crate::symbolic::assume_range_bound(ty.as_ref(), name, &mut s);
            }
            next.push(s);
        }
        Statement::Term(Some(e)) | Statement::EndProgram(Some(e)) | Statement::Tail(e) => {
            terminated.push(bind_output(st, e));
        }
        // Paths that end without producing a value.
        Statement::Term(None)
        | Statement::EndProgram(None)
        | Statement::Rollback(_)
        | Statement::Halt
        | Statement::Trap => {}
        // Static assertions: recorded as facts on the path.
        Statement::Gate(c) | Statement::Check(c) => {
            let mut s = st;
            s.add_constraint(c, true);
            pin_points(&mut s, c);
            next.push(s);
        }
        // A condition table lowers to a statement-position match. Fork by
        // arm order; an arm block may terminate the function or fall through
        // with its assignments visible after the match.
        Statement::Expression(Expr::Match(_, arms)) => {
            step_condition_table(arms, st, next, terminated)
        }
        // Pure expression statement: no effect on the symbolic state.
        Statement::Expression(_) => next.push(st),
        // Everything else is filtered by body_supported before we get here.
        _ => next.push(st),
    }
}

/// Execute a first-match condition table.
///
/// `prior` carries the negated guards of every earlier arm. Arm `i` starts
/// from that state so later arms cannot be reached when an earlier guard held.
/// A guard that is already known true closes the later-arm path; one known
/// false is omitted from the selected arm, while an undecided guard forks both.
fn step_condition_table(
    arms: &[crate::ast::MatchArm],
    st: SymbolicState,
    next: &mut Vec<SymbolicState>,
    terminated: &mut Vec<SymbolicState>,
) {
    let mut prior = st;
    for arm in arms {
        let Some(guard) = &arm.guard else {
            // Final unguarded fallback: exactly the path where every prior
            // guard was false.
            step_match_arm(&arm.body, prior, next, terminated);
            return;
        };
        let decision = verdict_for_path(guard, &prior);
        if decision != ProofVerdict::Violated {
            let mut selected = prior.clone();
            selected.add_constraint(guard, true);
            pin_points(&mut selected, guard);
            step_match_arm(&arm.body, selected, next, terminated);
        }
        if decision == ProofVerdict::Holds {
            return;
        }
        prior.add_constraint(guard, false);
    }
}

/// Execute one selected match arm. A block arm runs its statement list with
/// the outer termination sink; a plain expression arm is evaluated and
/// discarded (the condition table is a statement, not a value expression).
fn step_match_arm(
    body: &Expr,
    state: SymbolicState,
    next: &mut Vec<SymbolicState>,
    terminated: &mut Vec<SymbolicState>,
) {
    match body {
        Expr::Block(statements) => next.extend(walk_block(statements, state, terminated)),
        _ => next.push(state),
    }
}

/// Fork a continuation around a guard: the taken branch descends with the
/// guard as a fact (inner fall-through re-enters this block); the skipped
/// branch continues with the negated fact.
fn step_guard(
    cond: &Expr,
    inner: &[Statement],
    st: SymbolicState,
    next: &mut Vec<SymbolicState>,
    terminated: &mut Vec<SymbolicState>,
) {
    let decision = verdict_for_path(cond, &st);
    // Guard TAKEN: descend with the guard as a fact; whatever reaches the
    // inner block's end falls through with the guard still true.
    if decision != ProofVerdict::Violated {
        let mut taken = st.clone();
        taken.add_constraint(cond, true);
        pin_points(&mut taken, cond);
        next.extend(walk_block(inner, taken, terminated));
    }
    // Guard NOT taken: continue in the enclosing block with the negated fact.
    if decision != ProofVerdict::Holds {
        let mut skipped = st;
        skipped.add_constraint(cond, false);
        next.push(skipped);
    }
}

/// Track a pure-integer assignment symbolically.
fn step_assign(lhs: &Expr, expr: &Expr, st: SymbolicState, next: &mut Vec<SymbolicState>) {
    let mut s = st;
    if let Expr::Identifier(name) = lhs {
        s.assign(name, expr);
    } else if let Expr::Field(base, field) = lhs {
        if let Expr::Identifier(base_name) = base.as_ref() {
            s.assign_field(base_name, field, expr);
        }
    }
    next.push(s);
}

/// Evaluate a terminating value and bind it as the function's result.
fn bind_output(st: SymbolicState, expr: &Expr) -> SymbolicState {
    let mut s = st;
    // A multi-value result (`term (acc, k)`) has no single scalar, so each field
    // is bound separately under `term.N`. The whole-value spelling is deliberately
    // left unbound: `term` alone is not a word, and binding it would let a
    // contract about the tuple as a value appear decidable when it is not.
    if let Expr::Tuple(elements) = expr {
        for (index, element) in elements.iter().enumerate() {
            let sym = eval_symbolic(element, &s);
            if sym != SymbolicValue::Unknown {
                // A bare `term` names the FIRST component of a multi-value result
                // (the convention `post_facts_components` already uses), so a
                // contract may speak either of `term` or of `term.N`.
                if index == 0 {
                    s.assignments.insert("term".to_string(), sym.clone());
                    s.assignments.insert("__result".to_string(), sym.clone());
                }
                s.assignments.insert(format!("term.{index}"), sym);
            }
        }
        return s;
    }
    let sym = eval_symbolic(expr, &s);
    if sym != SymbolicValue::Unknown {
        // The postcondition names the result `term`; bind both spellings.
        s.assignments.insert("term".to_string(), sym.clone());
        s.assignments.insert("__result".to_string(), sym);
    }
    s
}

/// Drain a path's constraints into per-identifier numeric bounds.
fn bounds_of(state: &SymbolicState) -> Option<HashMap<String, Bound>> {
    let mut bounds: HashMap<String, Bound> = HashMap::new();
    for constraint in &state.path_constraints {
        if !update_bounds(constraint, &mut bounds) {
            return None;
        }
    }
    if bounds.values().any(|bound| bound.is_empty()) {
        return None;
    }
    Some(bounds)
}

/// Merge one comparison fact into the identifier bounds map.
///
/// Recurses through conjunctions (a precondition like
/// `[a >= 0 && a <= 255]` contributes both facts) and maps negated
/// comparisons to their flipped forms (`!(a > 5)` bounds `a <= 5`).
fn update_bounds(constraint: &Expr, bounds: &mut HashMap<String, Bound>) -> bool {
    match constraint {
        Expr::Bool(value) => *value,
        Expr::BinaryOp(BinaryOpKind::And, l, r) => {
            update_bounds(l, bounds) && update_bounds(r, bounds)
        }
        Expr::UnaryOp(UnaryOpKind::Not, inner) => match inner.as_ref() {
            Expr::Bool(value) => !value,
            Expr::BinaryOp(op, left, right) => Relation::from_ast(*op)
                .is_none_or(|op| comparison_bounds(op.negate(), left, right, bounds)),
            _ => true,
        },
        Expr::BinaryOp(op, left, right) => {
            Relation::from_ast(*op).is_none_or(|op| comparison_bounds(op, left, right, bounds))
        }
        _ => true,
    }
}

/// Exact constant-word evaluation shared with symbolic and SMT positions.
///
/// This includes constant shifts (`1 << 52`), wrapping arithmetic and bitwise
/// expressions, while leaving exceptional divisions and out-of-range shifts
/// undecidable.
fn constant_word(expr: &Expr) -> Option<i64> {
    crate::const_eval::fold_expr(expr)
}

/// Normalize literal-left facts through the same production relation mirror
/// checked by Kani; unknown/nonlinear facts retain their original SMT form.
fn comparison_bounds(
    op: Relation,
    left: &Expr,
    right: &Expr,
    bounds: &mut HashMap<String, Bound>,
) -> bool {
    if let (Some(a), Some(b)) = (constant_word(left), constant_word(right)) {
        return op.holds(a, b);
    }
    let (name, value, op) = match (left, right) {
        (Expr::Identifier(name), value) => (name, constant_word(value), op),
        (value, Expr::Identifier(name)) => (name, constant_word(value), op.mirror()),
        _ => return true,
    };
    if let Some(value) = value {
        let current = bounds.entry(name.clone()).or_insert(Bound::FULL);
        *current = current.restrict(op, value);
    }
    true
}

/// Tri-state evaluation of the postcondition against one path's state.
fn verdict_for_path(post: &Expr, state: &SymbolicState) -> ProofVerdict {
    let Some(mut bounds) = bounds_of(state) else {
        return ProofVerdict::Holds;
    };
    // Mask expressions contribute intervals: `x & MASK32` is in [0, MASK32].
    // Without this the uint-range postconditions never have a bound to consult.
    add_mask_bounds(state, &mut bounds);
    // 2026-11-12 (point bounds): a precondition that pins an identifier
    // (`[a == 5]`) is a fact about its VALUE, not merely a range. Binding such
    // an identifier to its literal lets arithmetic over it fold — otherwise
    // `term == a + a` stays Undecided even though `a` is fully known.
    let pinned = with_point_bounds(state, &bounds);
    eval_post(post, &pinned, &bounds)
}

/// Clone a state with point-bounded identifiers bound to their literal value.
///
/// An existing assignment wins: a body-local that was actually computed is more
/// precise than a constraint-derived pin.
fn with_point_bounds(state: &SymbolicState, bounds: &HashMap<String, Bound>) -> SymbolicState {
    let mut pinned = state.clone();
    for (name, bound) in bounds {
        let Some(lower) = bound.point() else {
            continue;
        };
        pinned
            .assignments
            .entry(name.clone())
            .or_insert(SymbolicValue::Literal(lower, "int".to_string()));
    }
    pinned
}

/// Recursive tri-state postcondition evaluator over the (term-bound) state.
fn eval_post(post: &Expr, state: &SymbolicState, bounds: &HashMap<String, Bound>) -> ProofVerdict {
    match post {
        Expr::Bool(b) => {
            if *b {
                ProofVerdict::Holds
            } else {
                ProofVerdict::Violated
            }
        }
        Expr::BinaryOp(kind, l, r) => match *kind {
            // Conjunction / disjunction decompose so each conjunct is proven
            // independently (e.g. `[term >= -149 && term <= 104]`).
            BinaryOpKind::And => {
                if let Some(verdict) = tautology_verdict(BinaryOpKind::And, l, r) {
                    return verdict;
                }
                let lv = eval_post(l, state, bounds);
                let rv = eval_post(r, state, bounds);
                combine_and(lv, rv)
            }
            BinaryOpKind::Or => {
                if let Some(verdict) = tautology_verdict(BinaryOpKind::Or, l, r) {
                    return verdict;
                }
                let lv = eval_post(l, state, bounds);
                let rv = eval_post(r, state, bounds);
                combine_or(lv, rv)
            }
            _ => {
                let lv = eval_symbolic(l, state);
                let rv = eval_symbolic(r, state);
                rel_verdict(*kind, &lv, &rv, bounds)
            }
        },
        Expr::UnaryOp(UnaryOpKind::Not, inner) => not_verdict(eval_post(inner, state, bounds)),
        _ => ProofVerdict::Undecided,
    }
}

/// Decide a disjunction/conjunction whose operands are logically exhaustive.
///
/// Two shapes are exhaustive by construction, and deciding them syntactically
/// avoids routing them to the solver (84 baseline escalations came from exactly
/// these two):
///
/// * `p || !p` — a comparison paired with its flipped complement.
/// * `a == true || a == false` — the whole Bool domain for one operand.
///
/// For `||` an exhaustive pair makes the postcondition TRUE; for `&&` the
/// conjunction is unsatisfiable, which refutes the path.
fn tautology_verdict(op: BinaryOpKind, l: &Expr, r: &Expr) -> Option<ProofVerdict> {
    if !is_complement(l, r) && !is_bool_exhaustive(l, r) {
        return None;
    }
    match op {
        BinaryOpKind::Or => Some(ProofVerdict::Holds),
        BinaryOpKind::And => Some(ProofVerdict::Violated),
        _ => None,
    }
}

/// True when one operand is the comparison complement of the other.
///
/// `negate` flips `<`/`>=`, `<=`/`>`, `==`/`!=` exactly over the integers, so
/// the two comparisons together cover every value of the left operand.
fn is_complement(l: &Expr, r: &Expr) -> bool {
    negate(l) == *r || negate(r) == *l
}

/// True for `a == true` paired with `a == false` on the same operand.
///
/// Sound without type information: in a well-typed program only a Bool compares
/// equal to a Bool literal, and Bool has exactly these two values. Deliberately
/// narrow — `a == 0 || a == 1` is NOT exhaustive for an Int and must stay
/// undecided.
fn is_bool_exhaustive(l: &Expr, r: &Expr) -> bool {
    let (Expr::BinaryOp(lop, ll, lr), Expr::BinaryOp(rop, rl, rr)) = (l, r) else {
        return false;
    };
    if *lop != BinaryOpKind::Eq || *rop != BinaryOpKind::Eq || ll != rl {
        return false;
    }
    matches!(
        (&**lr, &**rr),
        (Expr::Bool(true), Expr::Bool(false)) | (Expr::Bool(false), Expr::Bool(true))
    )
}

/// Kleene negation.
fn not_verdict(v: ProofVerdict) -> ProofVerdict {
    match v {
        ProofVerdict::Holds => ProofVerdict::Violated,
        ProofVerdict::Violated => ProofVerdict::Holds,
        ProofVerdict::Undecided => ProofVerdict::Undecided,
    }
}

/// Kleene conjunction: one refuted conjunct refutes the path.
fn combine_and(left: ProofVerdict, right: ProofVerdict) -> ProofVerdict {
    match (left, right) {
        (ProofVerdict::Violated, _) | (_, ProofVerdict::Violated) => ProofVerdict::Violated,
        (ProofVerdict::Holds, ProofVerdict::Holds) => ProofVerdict::Holds,
        _ => ProofVerdict::Undecided,
    }
}

/// Kleene disjunction: one proven disjunct proves the path.
fn combine_or(left: ProofVerdict, right: ProofVerdict) -> ProofVerdict {
    match (left, right) {
        (ProofVerdict::Holds, _) | (_, ProofVerdict::Holds) => ProofVerdict::Holds,
        (ProofVerdict::Violated, ProofVerdict::Violated) => ProofVerdict::Violated,
        _ => ProofVerdict::Undecided,
    }
}

/// Resolve a comparison between two symbolic values to a tri-state verdict.
fn rel_verdict(
    op: BinaryOpKind,
    lv: &SymbolicValue,
    rv: &SymbolicValue,
    bounds: &HashMap<String, Bound>,
) -> ProofVerdict {
    // Both concrete: a total order decides outright. Either side may still be
    // a constant shift/arithmetic tree that has not been materialized yet.
    if let (Some(a), Some(b)) = (lv.try_to_literal(), rv.try_to_literal()) {
        return order_verdict(op, a.cmp(&b));
    }
    // Structurally identical values (pure terms of equal subterms): every
    // reflexive operator holds, its strict/inequality opposite is refuted.
    if structural_eq(lv, rv) {
        return match op {
            BinaryOpKind::Eq | BinaryOpKind::Le | BinaryOpKind::Ge => ProofVerdict::Holds,
            BinaryOpKind::Neq | BinaryOpKind::Lt | BinaryOpKind::Gt => ProofVerdict::Violated,
            _ => ProofVerdict::Undecided,
        };
    }
    if let Some(verdict) = arithmetic_verdict(op, lv, rv, bounds, false)
        .or_else(|| arithmetic_verdict(op, rv, lv, bounds, true))
    {
        return verdict;
    }
    // Identifier-vs-constant: decide through the path's interval bounds.
    // The other side may be a folded constant term (`1 << 24`) as well as a
    // plain literal, so both spellings resolve through `try_to_literal`.
    if let SymbolicValue::Identifier(name) = lv
        && let Some(v) = rv.try_to_literal()
    {
        return ident_verdict(op, name, v, false, bounds);
    }
    if let SymbolicValue::Identifier(name) = rv
        && let Some(v) = lv.try_to_literal()
    {
        return ident_verdict(op, name, v, true, bounds);
    }
    // Masked value vs literal: `x & M` with `M >= 0` lies in `[0, M]`, which
    // decides the uint-range postconditions (`term <= MASK32`) without a solver.
    if let Some((bound, limit, flipped)) = masked_comparison(lv, rv) {
        return interval_verdict(op, bound, limit, flipped);
    }
    // Non-negativity of bit composition, for `x >= 0` goals only.
    //
    // `a | b >= 0` holds when both operands are non-negative: the sign bit is
    // clear in each, so the OR cannot set it. `(x & m) << k >= 0` holds when the
    // shifted maximum still fits below the sign bit — a *checked* shift, because
    // wrapping shift can otherwise push a positive value negative.
    if op == BinaryOpKind::Ge
        && rv.try_to_literal().is_some_and(|limit| limit <= 0)
        && non_negative_bound(lv, bounds).is_some()
    {
        return ProofVerdict::Holds;
    }
    ProofVerdict::Undecided
}

fn masked_comparison(lv: &SymbolicValue, rv: &SymbolicValue) -> Option<(Bound, i64, bool)> {
    match (lv, rv) {
        (_, SymbolicValue::Literal(v, _)) => Some((mask_bound(lv)?, *v, false)),
        (SymbolicValue::Literal(v, _), _) => Some((mask_bound(rv)?, *v, true)),
        _ => None,
    }
}

/// 2027-01-02 (#353, supersedes #200's unguarded sign rules).
/// Ordering facts about sums and products require a non-wrapping range.
/// Otherwise defer to the bit-vector solver. This includes masked offsets:
/// (bits & 0x7fffff) + 0x800000 fits below 1 << 24, but MAX + 1 wraps.
fn arithmetic_verdict(
    op: BinaryOpKind,
    expression: &SymbolicValue,
    other: &SymbolicValue,
    bounds: &HashMap<String, Bound>,
    flipped: bool,
) -> Option<ProofVerdict> {
    let SymbolicValue::Binary(operator, left, right) = expression else {
        return None;
    };
    let a = value_bound(left, bounds)?;
    let b = value_bound(right, bounds)?;
    let result = match operator.as_str() {
        "+" => a.checked_sum(b)?,
        "*" => a.checked_product(b)?,
        _ => return None,
    };
    if let Some(limit) = other.try_to_literal() {
        return Some(interval_verdict(op, result, limit, flipped));
    }
    let ge = if flipped {
        BinaryOpKind::Le
    } else {
        BinaryOpKind::Ge
    };
    if op != ge || !matches!(other, SymbolicValue::Identifier(_)) {
        return None;
    }
    // a + b >= a needs b >= 0. For a * b >= a, zero is not a
    // sufficient multiplier. Check either operand order independently.
    let preserves = |base: Bound, factor: Bound| match operator.as_str() {
        "+" => factor.lower >= 0,
        "*" => base.lower >= 0 && factor.lower >= 1,
        _ => false,
    };
    let holds = (structural_eq(left, other) && preserves(a, b))
        || (structural_eq(right, other) && preserves(b, a));
    holds.then_some(ProofVerdict::Holds)
}

/// An interval for a value built by bit composition, when it is provably
/// non-negative.
///
/// Narrow on purpose: `|` of two non-negative values, and a masked value shifted
/// by a literal that keeps the result under the sign bit. Anything else stays
/// undecided rather than assuming the sign bit is clear.
fn non_negative_bound(value: &SymbolicValue, bounds: &HashMap<String, Bound>) -> Option<Bound> {
    match value {
        SymbolicValue::Binary(op, l, r) if op == "|" => {
            let a = non_negative_bound(l, bounds)?;
            let b = non_negative_bound(r, bounds)?;
            (a.lower >= 0 && b.lower >= 0).then_some(Bound {
                lower: 0,
                // OR can combine different set bits from both operands.
                upper: a.upper.saturating_add(b.upper),
            })
        }
        SymbolicValue::Binary(op, l, r) if op == "<<" => {
            let shift = r.try_to_literal()?;
            if !(0..63).contains(&shift) {
                return None;
            }
            let inner = non_negative_bound(l, bounds)?;
            if inner.lower < 0 {
                return None;
            }
            let factor = 1_i64.checked_shl(shift as u32)?;
            let upper = inner.upper.checked_mul(factor)?;
            (upper < i64::MAX).then_some(Bound { lower: 0, upper })
        }
        other => value_bound(other, bounds).filter(|b| b.lower >= 0),
    }
}

/// The best interval known for one symbolic operand.
///
/// Two sources contribute, and both are needed by the masked-offset rule:
/// a mask expression (`x & MASK`) carries its own interval, while an ordinary
/// identifier carries whatever the path's precondition and guards established.
/// Returning `None` (rather than `Bound::FULL`) keeps the caller from treating
/// "no information" as "the whole range is decided".
fn value_bound(value: &SymbolicValue, bounds: &HashMap<String, Bound>) -> Option<Bound> {
    if let Some(n) = value.try_to_literal() {
        return Some(Bound { lower: n, upper: n });
    }
    match value {
        SymbolicValue::Identifier(name) => bounds.get(name).copied(),
        _ => mask_bound(value),
    }
}

/// The interval of a value masked by a non-negative constant.
///
/// `x & M` with `M >= 0` lies in `[0, M]`: the AND can never set a bit above
/// the mask's highest set bit, and a non-negative mask keeps the sign bit clear.
/// This is the general rule behind every `term <= MASK32` obligation rather than
/// a rule for one function.
///
/// Deliberately narrow: a negative mask is not a range (`x & -1 == x`), so it
/// contributes nothing instead of a bound that could be wrong.
fn mask_bound(value: &SymbolicValue) -> Option<Bound> {
    let SymbolicValue::Binary(op, left, right) = value else {
        return None;
    };
    if op != "&" {
        return None;
    }
    let mask = literal_value(left).or_else(|| literal_value(right))?;
    if mask < 0 {
        return None;
    }
    Some(Bound {
        lower: 0,
        upper: mask,
    })
}

/// The integer behind a literal symbolic value.
fn literal_value(value: &SymbolicValue) -> Option<i64> {
    match value {
        SymbolicValue::Literal(inner, _) => Some(*inner),
        _ => None,
    }
}

/// Fold mask-derived intervals for assigned locals into the path's bounds.
///
/// `let lo: Int = x & MASK32` binds `lo` to a mask expression; recording its
/// interval lets a later `lo <= MASK32` resolve through `ident_verdict`.
fn add_mask_bounds(state: &SymbolicState, bounds: &mut HashMap<String, Bound>) {
    for (name, value) in &state.assignments {
        let Some(masked) = mask_bound(value) else {
            continue;
        };
        let entry = bounds.entry(name.clone()).or_insert(Bound::FULL);
        *entry = entry.intersect(masked);
    }
}

/// Decide `lit <op> x` (flipped) or `x <op> lit` for a bounded identifier.
fn ident_verdict(
    op: BinaryOpKind,
    name: &str,
    lit: i64,
    flipped: bool,
    bounds: &HashMap<String, Bound>,
) -> ProofVerdict {
    let bound = bounds.get(name).copied().unwrap_or(Bound::FULL);
    interval_verdict(op, bound, lit, flipped)
}

/// Decide a comparison against a literal from a known interval.
///
/// `None` from `classify` means the interval straddles the literal, which is a
/// genuine undecided — never reported as holding.
fn interval_verdict(op: BinaryOpKind, bound: Bound, lit: i64, flipped: bool) -> ProofVerdict {
    let Some(relation) = Relation::from_ast(op) else {
        return ProofVerdict::Undecided;
    };
    let relation = if flipped { relation.mirror() } else { relation };
    match bound.classify(relation, lit) {
        Some(value) => tri(value),
        None => ProofVerdict::Undecided,
    }
}

/// Map a boolean claim to its verdict.
fn tri(holds: bool) -> ProofVerdict {
    if holds {
        ProofVerdict::Holds
    } else {
        ProofVerdict::Violated
    }
}

/// Decide a comparison between two concrete literals.
fn order_verdict(op: BinaryOpKind, ord: std::cmp::Ordering) -> ProofVerdict {
    use std::cmp::Ordering as O;
    let holds = match op {
        BinaryOpKind::Eq => ord == O::Equal,
        BinaryOpKind::Neq => ord != O::Equal,
        BinaryOpKind::Lt => ord == O::Less,
        BinaryOpKind::Le => ord != O::Greater,
        BinaryOpKind::Gt => ord == O::Greater,
        BinaryOpKind::Ge => ord != O::Less,
        _ => return ProofVerdict::Undecided,
    };
    if holds {
        ProofVerdict::Holds
    } else {
        ProofVerdict::Violated
    }
}

/// Reduce a symbolic value through one pass of algebraic simplification.
///
/// Applies `simplify_binary` to `Binary` nodes; returns the simplified value.
/// Handles the common cases that would otherwise route to Z3:
///   a + 0 → a,  a - 0 → a,  a * 1 → a,  a * 0 → 0
///   (a+b) − b → a,  2 + 3 → 5
///
/// Single pass (no recursion) — keeps O(1) complexity; nested reductions
/// like (a+0)+1 are handled by `eval_symbolic`'s bottom-up construction.
fn simplifies_to(sv: &SymbolicValue) -> SymbolicValue {
    let SymbolicValue::Binary(op, l, r) = sv else {
        return sv.clone();
    };
    let Some(simplified) = simplify_binary(op.as_str(), l, r) else {
        return sv.clone();
    };
    simplified
}

/// Structural equality of two symbolic values — proves `x + 1 == x + 1`
/// without a concrete numeric value. Unknown never equals anything (two
/// unanalysable values are NOT provably identical).  Both sides are first
/// reduced through `simplifies_to` so algebraically equal terms match even
/// when their surface forms differ.
fn structural_eq(lv: &SymbolicValue, rv: &SymbolicValue) -> bool {
    // Algebraic simplification: if both sides reduce to the same canonical form
    // they are equal even when surface syntax differs (e.g. (a+0) vs a).
    let sl = simplifies_to(lv);
    let sr = simplifies_to(rv);
    match (sl, sr) {
        (SymbolicValue::Literal(a, _), SymbolicValue::Literal(b, _)) => a == b,
        (SymbolicValue::Identifier(a), SymbolicValue::Identifier(b)) => a == b,
        (SymbolicValue::Previous(a), SymbolicValue::Previous(b)) => a == b,
        (SymbolicValue::Binary(a, al, ar), SymbolicValue::Binary(b, bl, br)) => {
            a == b && structural_eq(&*al, &*bl) && structural_eq(&*ar, &*br)
        }
        _ => false,
    }
}

/// Terse counterexample for the diagnostic: the captured result value.
fn render_counterexample(state: &SymbolicState) -> String {
    match state.assignments.get("term") {
        Some(SymbolicValue::Literal(v, _)) => {
            format!("a path returns term = {v}, which contradicts the contract")
        }
        _ => "a path produces a value that contradicts the contract".to_string(),
    }
}

/// Names a statement list writes.
fn assigned_names(stmts: &[Statement]) -> Vec<String> {
    let mut out = Vec::new();
    collect_assigned(stmts, &mut out);
    out
}

/// Collect assignment and binding targets, descending into guards and
/// statement-position condition tables.
fn collect_assigned(stmts: &[Statement], out: &mut Vec<String>) {
    for stmt in stmts {
        match stmt {
            Statement::Assign(Expr::Identifier(name), _) => {
                if !out.contains(name) {
                    out.push(name.clone());
                }
            }
            Statement::Guarded(_, inner) => collect_assigned(inner, out),
            Statement::Block(inner)
            | Statement::SyncBlock(inner)
            | Statement::Defer(inner)
            | Statement::Mutex(inner) => collect_assigned(inner, out),
            Statement::Expression(Expr::Match(_, arms)) => {
                for arm in arms {
                    if let Expr::Block(inner) = arm.body.as_ref() {
                        collect_assigned(inner, out);
                    }
                }
            }
            Statement::Let { name, .. } => {
                if !out.contains(name) {
                    out.push(name.clone());
                }
            }
            _ => {}
        }
    }
}

/// Guess an inductive invariant for a loop, or `None` when nothing survives.
///
/// Houdini-style: propose candidates drawn from the code, then keep only those
/// that are inductive on their own — established by the precondition at entry
/// and preserved by one pass. Filtering each candidate independently is
/// complete-but-conservative: a conjunct that is only inductive *alongside*
/// another is dropped. That is the standard trade, and it keeps the procedure
/// linear in the candidate count.
fn infer_invariant(
    contract: &Contract,
    var: &str,
    lower: &Expr,
    bound: &Expr,
    inclusive: bool,
    loop_body: &[Statement],
    prefix: &[Statement],
) -> Option<Expr> {
    let loop_var = Expr::Identifier(var.to_string());
    let zero = Expr::Decimal(0);

    // Candidates come from the code that exists: the variables the loop writes,
    // their bindings before the loop, and the loop variable's own range.
    let mut vars = assigned_names(loop_body);
    for stmt in prefix {
        let Statement::Let { name, .. } = stmt else {
            continue;
        };
        if !vars.contains(name) {
            vars.push(name.clone());
        }
    }
    let mut candidates: Vec<Expr> = Vec::new();
    for name in &vars {
        let value = Expr::Identifier(name.clone());
        candidates.push(binop(BinaryOpKind::Eq, value.clone(), loop_var.clone()));
        candidates.push(binop(BinaryOpKind::Ge, value.clone(), zero.clone()));
        candidates.push(binop(BinaryOpKind::Ge, value.clone(), lower.clone()));
        candidates.push(binop(BinaryOpKind::Le, value, bound.clone()));
    }
    candidates.push(binop(BinaryOpKind::Le, loop_var.clone(), bound.clone()));
    candidates.push(binop(BinaryOpKind::Ge, loop_var.clone(), lower.clone()));

    // #347: a known trip bound (including zero) can matter at exit. Treat
    // it as a candidate, not an assumption: run both induction checks below.
    let mut entry = Vec::new();
    split_conjuncts(&contract.pre_condition, &mut entry);
    candidates.extend(entry.into_iter().filter(|fact| {
        matches!(fact, Expr::BinaryOp(BinaryOpKind::Eq, a, b)
            if (a.as_ref() == bound && matches!(**b, Expr::Decimal(_)))
                || (b.as_ref() == bound && matches!(**a, Expr::Decimal(_))))
    }));

    let within = if inclusive {
        binop(BinaryOpKind::Le, loop_var.clone(), bound.clone())
    } else {
        binop(BinaryOpKind::Lt, loop_var.clone(), bound.clone())
    };

    let survivors: Vec<Expr> = candidates
        .into_iter()
        .filter(|candidate| {
            // Established at entry. The pre-loop bindings are RUN so that a
            // candidate like `acc == i` sees `acc = 0`; the loop variable is
            // pinned to the lower bound, as the entry obligation does.
            let mut entry_body = strip_callable_returns(prefix);
            entry_body.push(Statement::Term(Some(zero.clone())));
            let entry_pre = conjunction(vec![
                contract.pre_condition.clone(),
                binop(BinaryOpKind::Eq, loop_var.clone(), lower.clone()),
            ]);
            let entry = matches!(
                verify_one(&entry_pre, candidate, &entry_body),
                BodyOutcome::Proven
            );
            if !entry {
                return false;
            }
            // Preserved by one pass.
            let mut step = strip_callable_returns(loop_body);
            step.push(Statement::Assign(
                loop_var.clone(),
                binop(BinaryOpKind::Add, loop_var.clone(), Expr::Decimal(1)),
            ));
            step.push(Statement::Term(Some(zero.clone())));
            let preserve = conjunction(vec![
                candidate.clone(),
                binop(BinaryOpKind::Ge, loop_var.clone(), lower.clone()),
                within.clone(),
            ]);
            matches!(verify_one(&preserve, candidate, &step), BodyOutcome::Proven)
        })
        .collect();

    if survivors.is_empty() {
        None
    } else {
        Some(conjunction(survivors))
    }
}

/// Prove an unannotated loop by inferring its invariant first.
fn inferred_loop_obligations(
    name: &str,
    contract: &Contract,
    body: &[Statement],
    early_returns_end_callable: bool,
) -> Option<(Vec<(String, Expr, Expr, Vec<Statement>)>, usize)> {
    let mut patched: Vec<Statement> = body.to_vec();
    let mut inferred = false;
    for at in 0..patched.len() {
        let (var, lower, bound, inclusive, loop_body) = match &patched[at] {
            Statement::Foreach {
                item,
                list,
                body: inner,
                modifiers,
            } => {
                if modifiers
                    .iter()
                    .any(|annotation| annotation.name == "invariant")
                {
                    continue;
                }
                let Expr::Range {
                    start,
                    end,
                    inclusive,
                } = list.as_ref()
                else {
                    continue;
                };
                (
                    item.clone(),
                    (**start).clone(),
                    (**end).clone(),
                    *inclusive,
                    inner.clone(),
                )
            }
            _ => continue,
        };
        let Some(frozen_lower) = frozen_endpoint(&lower, &patched[..at], &loop_body) else {
            continue;
        };
        let Some(frozen_bound) = frozen_endpoint(&bound, &patched[..at], &loop_body) else {
            continue;
        };
        let Some(invariant) = infer_invariant(
            contract,
            &var,
            &frozen_lower,
            &frozen_bound,
            inclusive,
            &loop_body,
            &patched[..at],
        ) else {
            continue;
        };
        if let Statement::Foreach { modifiers, .. } = &mut patched[at] {
            modifiers.push(Annotation {
                name: "invariant".to_string(),
                value: Some(invariant),
            });
            inferred = true;
        }
    }
    if !inferred {
        return None;
    }
    loop_obligations(name, contract, &patched, early_returns_end_callable)
}

/// The negation of a condition, preferring a flipped comparison.
///
/// A flipped comparison is a numeric fact the bounds reasoning can use;
/// `!(a > 5)` is not.
fn negate(condition: &Expr) -> Expr {
    if let Expr::BinaryOp(op, left, right) = condition {
        let flipped = match op {
            BinaryOpKind::Lt => Some(BinaryOpKind::Ge),
            BinaryOpKind::Le => Some(BinaryOpKind::Gt),
            BinaryOpKind::Gt => Some(BinaryOpKind::Le),
            BinaryOpKind::Ge => Some(BinaryOpKind::Lt),
            BinaryOpKind::Eq => Some(BinaryOpKind::Neq),
            BinaryOpKind::Neq => Some(BinaryOpKind::Eq),
            _ => None,
        };
        if let Some(kind) = flipped {
            return binop(kind, (**left).clone(), (**right).clone());
        }
    }
    Expr::UnaryOp(UnaryOpKind::Not, Box::new(condition.clone()))
}

/// Whether a source statement list contains a convergence gate.
fn contains_gate(stmts: &[Statement]) -> bool {
    stmts.iter().any(statement_contains_gate)
}

fn statement_contains_gate(stmt: &Statement) -> bool {
    match stmt {
        Statement::Gate(_) => true,
        Statement::Guarded(_, inner)
        | Statement::Block(inner)
        | Statement::SyncBlock(inner)
        | Statement::Defer(inner)
        | Statement::Mutex(inner)
        | Statement::Foreach { body: inner, .. } => contains_gate(inner),
        Statement::Match { arms, .. } => arms.iter().any(|arm| contains_gate(&arm.body)),
        Statement::Expression(expr) => expression_contains_gate(expr),
        Statement::Let {
            expr: Some(expr), ..
        }
        | Statement::Assign(_, expr)
        | Statement::Term(Some(expr))
        | Statement::EndProgram(Some(expr))
        | Statement::Tail(expr)
        | Statement::Check(expr)
        | Statement::Wait(expr) => expression_contains_gate(expr),
        _ => false,
    }
}

/// A convergence gate can also sit in a statement block nested in an
/// expression position. Visit every expression node so the veto sees it.
fn expression_contains_gate(expr: &Expr) -> bool {
    let mut found = false;
    crate::ast::visit::walk_expr(expr, &mut |node| {
        if let Expr::Block(inner) = node {
            found |= contains_gate(inner);
        }
    });
    found
}

/// A callable, non-reactive `txn` whose invariant was not written explicitly.
fn is_unannotated_callable_txn(item: &TopLevel) -> bool {
    transaction_of(item)
        .is_some_and(|txn| !txn.is_reactive && explicit_convergent_invariant(txn).is_none())
}

/// Unwrap Export/SyncGroup wrappers to the underlying transaction.
fn transaction_of(item: &TopLevel) -> Option<&crate::ast::Transaction> {
    match item {
        TopLevel::Transaction(txn) => Some(txn),
        TopLevel::Export(export) => transaction_of(export.inner.as_ref()),
        TopLevel::SyncGroup { item: inner, .. } => transaction_of(inner.as_ref()),
        _ => None,
    }
}

/// The explicitly written third-bracket invariant of a convergent body.
fn explicit_convergent_invariant(txn: &crate::ast::Transaction) -> Option<Expr> {
    txn.modifiers
        .iter()
        .find(|annotation| annotation.name == "invariant")?
        .value
        .clone()
}

/// The explicitly written progress measure of a convergent body.
fn explicit_convergent_variant(txn: &crate::ast::Transaction) -> Option<Expr> {
    txn.modifiers
        .iter()
        .find(|annotation| annotation.name == "variant")
        .and_then(|annotation| annotation.value.clone())
}

/// The obligations of a convergent body (`node` / `txn`) carrying an invariant.
///
/// There is no index range: the body runs until the postcondition holds, so the
/// guard of a pass is the *negation of the postcondition* and there is no exit
/// obligation to state — the loop leaves precisely because `post` holds, and `I`
/// is then a free fact about the exit state.
///
///   init       pre        =>  I
///   preserve   pre && I && !post  =>  I   after one pass
///
/// Progress — that the body actually drives `post` towards truth — needs a
/// variant and is not claimed here.
fn convergent_obligations(
    item: &TopLevel,
    name: &str,
    contract: &Contract,
    body: &[Statement],
) -> Option<Vec<(String, Expr, Expr, Vec<Statement>)>> {
    let txn = transaction_of(item)?;
    let invariant = explicit_convergent_invariant(txn)?;
    let measure = explicit_convergent_variant(txn);
    Some(convergent_loop_obligations(ConvergentObligationSpec {
        name,
        contract,
        body,
        invariant,
        measure,
        // Keep the historical explicit-invariant obligation shape unchanged:
        // the documented rule assumes the written precondition alongside I.
        include_pre_in_step: true,
    }))
}

/// Parameters for one convergent-loop obligation bundle.
struct ConvergentObligationSpec<'a> {
    name: &'a str,
    contract: &'a Contract,
    body: &'a [Statement],
    invariant: Expr,
    measure: Option<Expr>,
    /// Whether the preservation/step guard includes the original precondition.
    /// Inferred invariants use `I && !post` because a callable txn checks its
    /// precondition once, not at every loop head.
    include_pre_in_step: bool,
}

/// Build the init/preserve (and optional variant) obligations from a concrete
/// invariant and measure. Shared by the explicit and inferred txn paths so
/// there is one obligation shape, not two drifting copies.
fn convergent_loop_obligations(
    spec: ConvergentObligationSpec<'_>,
) -> Vec<(String, Expr, Expr, Vec<Statement>)> {
    let name = spec.name;
    let contract = spec.contract;
    let invariant = spec.invariant;
    let zero = Expr::Decimal(0);

    let init = (
        format!("{name}_init"),
        contract.pre_condition.clone(),
        invariant.clone(),
        vec![Statement::Term(Some(zero.clone()))],
    );

    let mut step_premises = Vec::new();
    if spec.include_pre_in_step {
        step_premises.push(contract.pre_condition.clone());
    }
    step_premises.push(invariant.clone());
    step_premises.push(negate(&contract.post_condition));
    let preserve = step_premises.clone();
    let mut preserve_body = spec.body.to_vec();
    preserve_body.push(Statement::Term(Some(zero.clone())));
    let keep = (
        format!("{name}_preserve"),
        conjunction(preserve),
        invariant.clone(),
        preserve_body,
    );

    // A `variant` adds the two obligations that turn the loop's progress — and
    // therefore its termination — into a proof instead of a shape check.
    if let Some(measure) = spec.measure {
        let active = conjunction(step_premises);
        // Bounded below: the measure cannot fall for ever.
        let bounded = (
            format!("{name}_variant_bound"),
            active.clone(),
            binop(BinaryOpKind::Ge, measure.clone(), zero.clone()),
            vec![Statement::Term(Some(zero.clone()))],
        );
        // Strictly decreasing: the entry value is snapshotted into a name, and
        // the postcondition — evaluated in the FINAL state — compares against
        // that snapshot.
        let snapshot = Expr::Identifier("__variant0".to_string());
        let step_pre = conjunction(vec![
            active,
            binop(BinaryOpKind::Eq, snapshot.clone(), measure.clone()),
        ]);
        let mut step_body = spec.body.to_vec();
        step_body.push(Statement::Term(Some(zero)));
        let step = (
            format!("{name}_variant_step"),
            step_pre,
            binop(BinaryOpKind::Lt, measure, snapshot),
            step_body,
        );
        return vec![init, keep, bounded, step];
    }

    vec![init, keep]
}

/// Infer a loop invariant for an unannotated callable `txn`.
///
/// The language already has explicit invariants for convergent loops, but the
/// common counter-to-bound shape (`[i < n][i == n]`) should not require one to
/// be spelled at every call site. Candidate relations come from the written
/// pre/post comparisons and are weakened to their non-strict forms (for example
/// `i < n` contributes `i <= n`). A candidate is kept only when the precondition
/// establishes it at entry and one pass under `!post` preserves it. This is the
/// same Houdini filtering rule used for `foreach`, applied to the convergent
/// loop's guard/post pair; it never assumes the postcondition.
fn inferred_convergent_obligations(
    item: &TopLevel,
    name: &str,
    contract: &Contract,
    body: &[Statement],
    sums: &HashMap<String, Summary>,
) -> Option<Vec<(String, Expr, Expr, Vec<Statement>)>> {
    let txn = transaction_of(item)?;
    if txn.is_reactive || explicit_convergent_invariant(txn).is_some() {
        return None;
    }
    // Do not spend solver queries on a body that the ordinary admission gate
    // will skip anyway; the fallback path reports that gate's own reason.
    if unsupported_reason(body, sums).is_some() {
        return None;
    }
    // A postcondition that mentions the returned value is a statement about a
    // value produced across passes; the sequence of assignments is not modelled
    // by an invariant over the entry parameters. Leave it to the ordinary path
    // walk (or an explicit invariant) instead of guessing.
    if mentions_ident(&contract.pre_condition, "term")
        || mentions_ident(&contract.post_condition, "term")
    {
        return None;
    }
    let Ok(flattened) = inline_body(body, sums) else {
        return None;
    };
    let invariant = infer_convergent_invariant(contract, &flattened)?;
    Some(convergent_loop_obligations(ConvergentObligationSpec {
        name,
        contract,
        body,
        invariant,
        measure: None,
        include_pre_in_step: false,
    }))
}

/// Houdini-style invariant inference for a convergent txn body.
///
/// Candidate comparisons are drawn from the active precondition and the exit
/// postcondition. Strict comparisons also contribute their non-strict
/// weakening, which is the standard invariant for a counter advancing toward a
/// bound. Each candidate is tested independently; only candidates that are
/// established at entry and preserved by one pass under `!post` survive.
fn infer_convergent_invariant(contract: &Contract, body: &[Statement]) -> Option<Expr> {
    let mut candidates = Vec::new();
    collect_weakened_comparisons(&contract.pre_condition, &mut candidates);
    collect_weakened_comparisons(&contract.post_condition, &mut candidates);
    let zero = Expr::Decimal(0);
    let mut survivors = Vec::new();
    for candidate in candidates {
        if candidate == Expr::Bool(true) || candidate == Expr::Bool(false) {
            continue;
        }
        let entry_fact = contract.pre_condition.clone();
        let entry = verify_one(
            &entry_fact,
            &candidate,
            &[Statement::Term(Some(zero.clone()))],
        );
        if !matches!(entry, BodyOutcome::Proven) {
            continue;
        }
        // The txn precondition is checked at entry, not again on retries, so
        // an inferred invariant must survive `I && !post` without assuming
        // `pre` is still true at the loop head.
        let preserve_pre = conjunction(vec![candidate.clone(), negate(&contract.post_condition)]);
        let mut step_body = body.to_vec();
        step_body.push(Statement::Term(Some(zero.clone())));
        if matches!(
            verify_one(&preserve_pre, &candidate, &step_body),
            BodyOutcome::Proven
        ) {
            survivors.push(candidate);
        }
    }
    if survivors.is_empty() {
        None
    } else {
        Some(conjunction(survivors))
    }
}

/// Collect comparison expressions and their non-strict weakenings.
fn collect_weakened_comparisons(expr: &Expr, out: &mut Vec<Expr>) {
    fn push_unique(out: &mut Vec<Expr>, candidate: Expr) {
        if !out.contains(&candidate) {
            out.push(candidate);
        }
    }

    match expr {
        Expr::BinaryOp(op, left, right) if op.is_comparison() => {
            push_unique(out, expr.clone());
            match op {
                BinaryOpKind::Lt => {
                    push_unique(
                        out,
                        binop(BinaryOpKind::Le, (**left).clone(), (**right).clone()),
                    );
                }
                BinaryOpKind::Gt => {
                    push_unique(
                        out,
                        binop(BinaryOpKind::Ge, (**left).clone(), (**right).clone()),
                    );
                }
                BinaryOpKind::Eq => {
                    push_unique(
                        out,
                        binop(BinaryOpKind::Le, (**left).clone(), (**right).clone()),
                    );
                    push_unique(
                        out,
                        binop(BinaryOpKind::Ge, (**left).clone(), (**right).clone()),
                    );
                }
                _ => {}
            }
            collect_weakened_comparisons(left, out);
            collect_weakened_comparisons(right, out);
        }
        Expr::BinaryOp(_, left, right) => {
            collect_weakened_comparisons(left, out);
            collect_weakened_comparisons(right, out);
        }
        Expr::UnaryOp(_, inner)
        | Expr::Field(inner, _)
        | Expr::Cast(inner, _)
        | Expr::AddrOf(inner)
        | Expr::Consume(inner)
        | Expr::Deref(inner)
        | Expr::Await(inner) => collect_weakened_comparisons(inner, out),
        Expr::Reflect(base, _, _) => collect_weakened_comparisons(base, out),
        Expr::Call(_, args, _) | Expr::Tuple(args) | Expr::List(args) => {
            args.iter()
                .for_each(|arg| collect_weakened_comparisons(arg, out));
        }
        Expr::MethodCall(receiver, _, args, _) => {
            collect_weakened_comparisons(receiver, out);
            args.iter()
                .for_each(|arg| collect_weakened_comparisons(arg, out));
        }
        Expr::Index(base, index) | Expr::Within(base, index) => {
            collect_weakened_comparisons(base, out);
            collect_weakened_comparisons(index, out);
        }
        _ => {}
    }
}

/// `left op right`.
fn binop(kind: BinaryOpKind, left: Expr, right: Expr) -> Expr {
    Expr::BinaryOp(kind, Box::new(left), Box::new(right))
}

/// Conjoin the facts, right-associated. `true` when there are none.
fn conjunction(parts: Vec<Expr>) -> Expr {
    let mut iter = parts.into_iter().rev();
    let Some(mut combined) = iter.next() else {
        return Expr::Bool(true);
    };
    for part in iter {
        combined = binop(BinaryOpKind::And, part, combined);
    }
    combined
}

/// Any statement that ends the current path (value return, result-less
/// `term;`, or process exit). Continuation obligations must not continue past
/// one of these even when its semantics are not part of the current model.
fn is_path_exit(stmt: &Statement) -> bool {
    matches!(
        stmt,
        Statement::Term(_) | Statement::EndProgram(_) | Statement::Tail(_)
    )
}

/// A value-producing return that owes the callable's postcondition. Result-less
/// `term;` and `endprogram` are deliberately excluded until their semantics are
/// modeled separately.
fn is_value_return(stmt: &Statement) -> bool {
    matches!(stmt, Statement::Term(Some(_)) | Statement::Tail(_))
}

/// Whether any path through `stmts` can return a value from the callable.
fn has_callable_return(stmts: &[Statement]) -> bool {
    stmts.iter().any(statement_has_callable_return)
}

fn statement_has_callable_return(stmt: &Statement) -> bool {
    if is_value_return(stmt) {
        return true;
    }
    match stmt {
        Statement::Guarded(_, inner) => has_callable_return(inner),
        Statement::Expression(Expr::Match(_, arms)) => {
            arms.iter().any(match_arm_has_callable_return)
        }
        _ => false,
    }
}

fn match_arm_has_callable_return(arm: &crate::ast::MatchArm) -> bool {
    match arm.body.as_ref() {
        Expr::Block(stmts) => has_callable_return(stmts),
        _ => false,
    }
}

/// Replace every path exit with `halt` so a continuation obligation sees only
/// the paths that actually reach its end. The guard around the exit still
/// contributes its negated fact to the fall-through path.
fn strip_callable_returns(stmts: &[Statement]) -> Vec<Statement> {
    stmts.iter().map(strip_return_in_statement).collect()
}

fn strip_return_in_statement(stmt: &Statement) -> Statement {
    if is_path_exit(stmt) {
        return Statement::Halt;
    }
    match stmt {
        Statement::Guarded(cond, inner) => {
            Statement::Guarded(cond.clone(), strip_callable_returns(inner))
        }
        Statement::Expression(Expr::Match(scrutinee, arms)) => Statement::Expression(Expr::Match(
            scrutinee.clone(),
            arms.iter().map(strip_return_in_arm).collect(),
        )),
        other => other.clone(),
    }
}

fn strip_return_in_arm(arm: &crate::ast::MatchArm) -> crate::ast::MatchArm {
    let mut cloned = arm.clone();
    if let Expr::Block(stmts) = arm.body.as_ref() {
        cloned.body = Box::new(Expr::Block(strip_callable_returns(stmts)));
    }
    cloned
}

/// Keep value returns for postcondition checking but deaden result-less terms
/// and process exits, whose semantics are not postcondition returns.
fn return_check_body(stmts: &[Statement]) -> Vec<Statement> {
    stmts.iter().map(return_check_statement).collect()
}

fn return_check_statement(stmt: &Statement) -> Statement {
    match stmt {
        Statement::Term(None) | Statement::EndProgram(_) => Statement::Halt,
        Statement::Guarded(cond, inner) => {
            Statement::Guarded(cond.clone(), return_check_body(inner))
        }
        Statement::Expression(Expr::Match(scrutinee, arms)) => Statement::Expression(Expr::Match(
            scrutinee.clone(),
            arms.iter().map(return_check_arm).collect(),
        )),
        other => other.clone(),
    }
}

fn return_check_arm(arm: &crate::ast::MatchArm) -> crate::ast::MatchArm {
    let mut cloned = arm.clone();
    if let Expr::Block(stmts) = arm.body.as_ref() {
        cloned.body = Box::new(Expr::Block(return_check_body(stmts)));
    }
    cloned
}

/// A `foreach` carrying an explicit invariant and a range.
struct AnnotatedForeach<'a> {
    at: usize,
    var: String,
    lower: Expr,
    bound: Expr,
    inclusive: bool,
    prefix: &'a [Statement],
    body: &'a [Statement],
    invariant: Expr,
}

/// Find the first `foreach` carrying an explicit invariant and a range.
fn annotated_foreach(body: &[Statement]) -> Option<AnnotatedForeach<'_>> {
    body.iter().enumerate().find_map(|(at, stmt)| {
        let Statement::Foreach {
            item,
            list,
            body: inner,
            modifiers,
        } = stmt
        else {
            return None;
        };
        let invariant = modifiers
            .iter()
            .find(|annotation| annotation.name == "invariant")?
            .value
            .clone()?;
        let Expr::Range {
            start,
            end,
            inclusive,
        } = list.as_ref()
        else {
            return None;
        };
        Some(AnnotatedForeach {
            at,
            var: item.clone(),
            lower: (**start).clone(),
            bound: (**end).clone(),
            inclusive: *inclusive,
            prefix: &body[..at],
            body: inner.as_slice(),
            invariant,
        })
    })
}

/// A `foreach` range with no invariant requirement, used for concrete replay.
struct ForeachLoop<'a> {
    var: String,
    lower: Expr,
    bound: Expr,
    inclusive: bool,
    prefix: &'a [Statement],
    body: &'a [Statement],
}

fn foreach_loop_at(body: &[Statement], at: usize) -> Option<ForeachLoop<'_>> {
    let Statement::Foreach {
        item,
        list,
        body: inner,
        ..
    } = body.get(at)?
    else {
        return None;
    };
    let Expr::Range {
        start,
        end,
        inclusive,
    } = list.as_ref()
    else {
        return None;
    };
    Some(ForeachLoop {
        var: item.clone(),
        lower: (**start).clone(),
        bound: (**end).clone(),
        inclusive: *inclusive,
        prefix: &body[..at],
        body: inner.as_slice(),
    })
}

/// Iteration and path budgets for bounded concrete replay of early returns.
const REPLAY_ITERATIONS: usize = 16;
const REPLAY_PATHS: usize = 64;

/// Prepared bounded-replay inputs for one `foreach` loop.
struct ReplayLoop {
    var: String,
    prefix: Vec<Statement>,
    body: Vec<Statement>,
    lower: Expr,
    bound: Expr,
    inclusive: bool,
}

fn prepare_replay_loop(ctx: &BodyContext<'_>, at: usize) -> Option<ReplayLoop> {
    let loop_ = foreach_loop_at(ctx.body, at)?;
    if unsupported_reason(loop_.prefix, &ctx.sums).is_some()
        || unsupported_reason(loop_.body, &ctx.sums).is_some()
        || crate::domain::unsupported_expression(&ctx.contract.pre_condition).is_some()
        || crate::domain::unsupported_expression(&ctx.contract.post_condition).is_some()
    {
        return None;
    }
    let prefix = inline_body(loop_.prefix, &ctx.sums).ok()?;
    let body = inline_body(loop_.body, &ctx.sums).ok()?;
    let lower = inline_expr(&loop_.lower, &ctx.sums, 0).ok()?;
    let bound = inline_expr(&loop_.bound, &ctx.sums, 0).ok()?;
    let lower = frozen_endpoint(&lower, &prefix, &body)?;
    let bound = frozen_endpoint(&bound, &prefix, &body)?;
    Some(ReplayLoop {
        var: loop_.var,
        prefix,
        body,
        lower,
        bound,
        inclusive: loop_.inclusive,
    })
}

fn replay_iteration(
    loop_: &ReplayLoop,
    post: &Expr,
    states: Vec<SymbolicState>,
    iteration: usize,
) -> Result<(Vec<SymbolicState>, bool), ()> {
    let mut next = Vec::new();
    for mut state in states {
        let i_expr = binop(
            BinaryOpKind::Add,
            loop_.lower.clone(),
            Expr::Decimal(iteration as i64),
        );
        state.assign(&loop_.var, &i_expr);
        let var_expr = Expr::Identifier(loop_.var.clone());
        let lower_ok = binop(BinaryOpKind::Ge, var_expr.clone(), loop_.lower.clone());
        let upper_ok = if loop_.inclusive {
            binop(BinaryOpKind::Le, var_expr, loop_.bound.clone())
        } else {
            binop(BinaryOpKind::Lt, var_expr, loop_.bound.clone())
        };
        state.add_constraint(&binop(BinaryOpKind::And, lower_ok, upper_ok), true);

        let mut terminated = Vec::new();
        let conts = walk_block(&loop_.body, state, &mut terminated);
        for returned in terminated {
            if reachable_verdict(post, &returned) == ProofVerdict::Violated {
                return Ok((Vec::new(), true));
            }
        }
        next.extend(conts);
        if next.len() > REPLAY_PATHS {
            return Err(());
        }
    }
    Ok((next, false))
}

/// Search for a concrete trace from a precondition-satisfying input through the
/// executed prefix and at most [`REPLAY_ITERATIONS`] loop iterations that ends
/// in an early `term` violating the callable's postcondition.
///
/// This is the only way a loop-body return VC may become a hard violation. The
/// invariant obligations establish theorems; an abstract invariant state does
/// not by itself prove a state is observable. Exceeding the iteration or path
/// budget fails closed (returns `false`) so the caller leaves the obligation
/// unresolved instead of guessing.
fn concrete_loop_return_violation(ctx: &BodyContext<'_>, at: usize) -> bool {
    let Some(loop_) = prepare_replay_loop(ctx, at) else {
        return false;
    };
    let mut initial = SymbolicState::new(&ctx.contract.pre_condition);
    pin_points(&mut initial, &ctx.contract.pre_condition);
    let mut prefix_returns = Vec::new();
    let mut current = walk_block(&loop_.prefix, initial, &mut prefix_returns);
    if current.len() > REPLAY_PATHS {
        return false;
    }
    for iteration in 0..REPLAY_ITERATIONS {
        if current.is_empty() {
            return false;
        }
        match replay_iteration(&loop_, &ctx.contract.post_condition, current, iteration) {
            Ok((_, true)) => return true,
            Ok((next, false)) => current = next,
            Err(()) => return false,
        }
    }
    false
}

/// The loop's range evaluated as it was after the prefix ran.
///
/// The runtime snapshots `lower` and `bound` before the first iteration. A
/// body that mutates a variable named by the endpoint expression must not move
/// that endpoint; resolve prefix bindings first and refuse when the survivor
/// is still loop-mutated.
struct FrozenRange {
    lower: Expr,
    bound: Expr,
    within: Expr,
}

fn frozen_range(form: &AnnotatedForeach<'_>) -> Option<FrozenRange> {
    let lower = frozen_endpoint(&form.lower, form.prefix, form.body)?;
    let bound = frozen_endpoint(&form.bound, form.prefix, form.body)?;
    let loop_var = Expr::Identifier(form.var.clone());
    let upper = if form.inclusive {
        binop(BinaryOpKind::Le, loop_var.clone(), bound.clone())
    } else {
        binop(BinaryOpKind::Lt, loop_var.clone(), bound.clone())
    };
    let within = binop(
        BinaryOpKind::And,
        binop(BinaryOpKind::Ge, loop_var, lower.clone()),
        upper,
    );
    Some(FrozenRange {
        lower,
        bound,
        within,
    })
}

fn frozen_endpoint(expr: &Expr, prefix: &[Statement], loop_body: &[Statement]) -> Option<Expr> {
    let bindings = prefix_value_bindings(prefix);
    let conditional = nested_assigned_names(prefix);
    let frozen = substitute_frozen(expr, &bindings, &conditional, 0)?;
    let mutated = assigned_names(loop_body);
    if free_idents(&frozen)
        .iter()
        .any(|name| mutated.contains(name))
    {
        return None;
    }
    Some(frozen)
}

/// Top-level prefix bindings in source order (the last one wins).
fn prefix_value_bindings(prefix: &[Statement]) -> Vec<(String, Expr)> {
    let mut bindings = Vec::new();
    for stmt in prefix {
        let (name, value) = match stmt {
            Statement::Let {
                name,
                names,
                expr: Some(value),
                ..
            } if names.len() <= 1 => (name, value),
            Statement::Assign(Expr::Identifier(name), value) => (name, value),
            _ => continue,
        };
        bindings.retain(|(bound, _)| bound != name);
        bindings.push((name.clone(), value.clone()));
    }
    bindings
}

/// Names assigned inside a guard, block, or condition table in the prefix.
fn nested_assigned_names(stmts: &[Statement]) -> Vec<String> {
    let mut out = Vec::new();
    for stmt in stmts {
        match stmt {
            Statement::Guarded(_, inner)
            | Statement::Block(inner)
            | Statement::SyncBlock(inner)
            | Statement::Defer(inner)
            | Statement::Mutex(inner) => collect_assigned(inner, &mut out),
            Statement::Expression(Expr::Match(_, arms)) => {
                for arm in arms {
                    if let Expr::Block(inner) = arm.body.as_ref() {
                        collect_assigned(inner, &mut out);
                    }
                }
            }
            _ => {}
        }
    }
    out
}

/// Substitute prefix bindings into an interval endpoint without ever reading a
/// later (loop-mutated) binding. Unsupported expression shapes fail closed.
fn substitute_frozen(
    expr: &Expr,
    bindings: &[(String, Expr)],
    conditional: &[String],
    depth: usize,
) -> Option<Expr> {
    if depth > 16 {
        return None;
    }
    match expr {
        Expr::Identifier(name) => {
            if conditional.iter().any(|bound| bound == name) {
                return None;
            }
            match bindings.iter().rev().find(|(bound, _)| bound == name) {
                Some((_, value)) => substitute_frozen(value, bindings, conditional, depth + 1),
                None => Some(expr.clone()),
            }
        }
        // 2026-12-31 (#344) endpoints::unsupported checked the original
        // parameter identity and excluded writes before call lowering.
        Expr::Reflect(base, target, _) if target == "Length" => {
            let Expr::Identifier(name) = base.as_ref() else {
                return None;
            };
            if conditional.contains(name) || bindings.iter().any(|(n, _)| n == name) {
                return None;
            }
            Some(expr.clone())
        }
        Expr::Decimal(_)
        | Expr::Char(_)
        | Expr::Bool(_)
        | Expr::Float(_)
        | Expr::UnitLiteral { .. }
        | Expr::BeginProgram => Some(expr.clone()),
        Expr::BinaryOp(op, left, right) => Some(binop(
            *op,
            substitute_frozen(left, bindings, conditional, depth + 1)?,
            substitute_frozen(right, bindings, conditional, depth + 1)?,
        )),
        Expr::UnaryOp(op, inner) => Some(Expr::UnaryOp(
            *op,
            Box::new(substitute_frozen(inner, bindings, conditional, depth + 1)?),
        )),
        Expr::Cast(inner, ty) => Some(Expr::Cast(
            Box::new(substitute_frozen(inner, bindings, conditional, depth + 1)?),
            ty.clone(),
        )),
        Expr::Field(base, field) => Some(Expr::Field(
            Box::new(substitute_frozen(base, bindings, conditional, depth + 1)?),
            field.clone(),
        )),
        _ => None,
    }
}

/// The Hoare obligations for a loop carrying an `invariant` annotation, plus
/// one postcondition obligation for each region that can return early.
///
/// Returns the obligations and loop index, or `None` when the body has no
/// annotated loop. The continuation obligations are loop-free:
///
///   VC1  pre && prefix                        =>  I
///   VC2  I && i in range                      =>  I   after the body and i+1
///   VC3  I && i past the end                  =>  post
///
/// VC2/VC3 do not re-assume the entry precondition: the loop may have mutated
/// a parameter the precondition talks about. Facts that must survive an
/// iteration belong in the invariant. Any `term` before or inside the loop is
/// removed from VC1/VC2 and checked against the callable's postcondition.
/// A convergent `txn`/`node` returns from a pass on `term` rather than from
/// the callable, so those paths instead belong to its pass-end invariant.
fn loop_obligations(
    name: &str,
    contract: &Contract,
    body: &[Statement],
    early_returns_end_callable: bool,
) -> Option<(Vec<(String, Expr, Expr, Vec<Statement>)>, usize)> {
    let form = annotated_foreach(body)?;
    let range = frozen_range(&form)?;
    let mut obligations = loop_continuation_obligations(name, contract, body, &form, &range)?;
    if early_returns_end_callable {
        append_early_return_obligations(&mut obligations, name, contract, &form, &range);
    }
    Some((obligations, form.at))
}

/// VC1/VC2/VC3 for the loop itself.
fn loop_continuation_obligations(
    name: &str,
    contract: &Contract,
    body: &[Statement],
    form: &AnnotatedForeach<'_>,
    range: &FrozenRange,
) -> Option<Vec<(String, Expr, Expr, Vec<Statement>)>> {
    let exit_body: Vec<Statement> = body.iter().skip(form.at + 1).cloned().collect();
    if exit_body.is_empty() {
        return None;
    }
    let loop_var = Expr::Identifier(form.var.clone());
    let zero = Expr::Decimal(0);
    let lower_bound = binop(BinaryOpKind::Ge, loop_var.clone(), range.lower.clone());

    // VC1 — run the prefix (excluding its early returns) so entry sees every
    // prefix binding, assignment and guard that leads into the loop.
    let mut init_body = strip_callable_returns(form.prefix);
    init_body.push(Statement::Assign(loop_var.clone(), range.lower.clone()));
    init_body.push(Statement::Term(Some(zero.clone())));

    // VC2 — the body preserves it under the invariant and range guard only.
    let preserve = vec![
        form.invariant.clone(),
        lower_bound.clone(),
        range.within.clone(),
    ];
    let mut preserve_body = strip_callable_returns(form.body);
    preserve_body.push(Statement::Assign(
        loop_var.clone(),
        binop(BinaryOpKind::Add, loop_var.clone(), Expr::Decimal(1)),
    ));
    preserve_body.push(Statement::Term(Some(zero)));

    // VC3 — the invariant at exit is enough for the contract.
    let past = if form.inclusive {
        binop(BinaryOpKind::Gt, loop_var, range.bound.clone())
    } else {
        binop(BinaryOpKind::Ge, loop_var, range.bound.clone())
    };
    let exit = vec![form.invariant.clone(), lower_bound, past];
    let obligations = vec![
        (
            format!("{name}_init"),
            contract.pre_condition.clone(),
            form.invariant.clone(),
            init_body,
        ),
        (
            format!("{name}_preserve"),
            conjunction(preserve),
            form.invariant.clone(),
            preserve_body,
        ),
        (
            format!("{name}_exit"),
            conjunction(exit),
            contract.post_condition.clone(),
            exit_body,
        ),
    ];
    Some(obligations)
}

/// Discharge every prefix/loop-body return against the callable postcondition.
fn append_early_return_obligations(
    obligations: &mut Vec<(String, Expr, Expr, Vec<Statement>)>,
    name: &str,
    contract: &Contract,
    form: &AnnotatedForeach<'_>,
    range: &FrozenRange,
) {
    if has_callable_return(form.prefix) {
        obligations.push((
            format!("{name}_return_prefix"),
            contract.pre_condition.clone(),
            contract.post_condition.clone(),
            return_check_body(form.prefix),
        ));
    }
    if !has_callable_return(form.body) {
        return;
    }
    let loop_var = Expr::Identifier(form.var.clone());
    obligations.push((
        format!("{name}_return_loop"),
        conjunction(vec![
            form.invariant.clone(),
            binop(BinaryOpKind::Ge, loop_var, range.lower.clone()),
            range.within.clone(),
        ]),
        contract.post_condition.clone(),
        return_check_body(form.body),
    ));
}

/// Whether the entire body is within the supported pure-integer surface.
fn body_supported(body: &[Statement], sums: &HashMap<String, Summary>) -> bool {
    unsupported_reason(body, sums).is_none()
}

/// The first construct that puts a body outside the prover's reach, named.
///
/// The boolean this replaces said only "not supported", which tells an author
/// nothing and makes a census impossible. Naming the construct makes the skip
/// actionable: a reader learns what to avoid, and extending the prover can be
/// aimed at whatever blocks the most bodies.
fn unsupported_reason(stmts: &[Statement], sums: &HashMap<String, Summary>) -> Option<String> {
    stmts.iter().find_map(|stmt| statement_reason(stmt, sums))
}

/// Whether an assignment target is in the prover's reach: a plain name
/// (`x`), or a field of a plain name (`x.n`).  Index bases (`arr[i].n`) and
/// any deeper projection stay out of reach — the field map keys on the base
/// identifier and cannot track which element of a collection is written.
fn plain_assignment_target(lhs: &Expr) -> bool {
    match lhs {
        Expr::Identifier(_) => true,
        Expr::Field(base, _) => matches!(base.as_ref(), Expr::Identifier(_)),
        _ => false,
    }
}

/// The reason one statement is unsupported, if it is.
fn statement_reason(stmt: &Statement, sums: &HashMap<String, Summary>) -> Option<String> {
    match stmt {
        Statement::Assign(lhs, e) => {
            if !plain_assignment_target(lhs) {
                return Some(
                    "an assignment whose target is not a plain name or a field of a plain name"
                        .to_string(),
                );
            }
            expr_reason(e, sums)
        }
        Statement::Let { names, expr, .. } => {
            // A plain `let x = e;` carries exactly one name — the parser fills
            // `names` with it. Only a multi-target binding is out of reach.
            if names.len() > 1 {
                return Some("a `let` binding more than one name".to_string());
            }
            expr.as_ref().and_then(|e| expr_reason(e, sums))
        }
        Statement::Guarded(c, inner) => {
            expr_reason(c, sums).or_else(|| unsupported_reason(inner, sums))
        }
        Statement::Term(Some(e)) | Statement::EndProgram(Some(e)) | Statement::Tail(e) => {
            expr_reason(e, sums)
        }
        // Paths that terminate without a value are always modelable.
        Statement::Term(None) | Statement::EndProgram(None) => None,
        Statement::Gate(c) | Statement::Check(c) => expr_reason(c, sums),
        Statement::Expression(e) => statement_expression_reason(e, sums),
        Statement::Rollback(_) | Statement::Halt | Statement::Trap => None,
        Statement::Foreach { .. } => Some("a `foreach` loop".to_string()),
        Statement::Match { .. } => Some("a `match` statement".to_string()),
        Statement::Break => Some("`break`".to_string()),
        Statement::Yield => Some("`yield`".to_string()),
        Statement::Expect(_) => Some("`expect`".to_string()),
        Statement::MetadataAssignment(..) => Some("a metadata assignment".to_string()),
        Statement::SyncBlock(_) => Some("a sync block".to_string()),
        Statement::Defer(_) => Some("a `defer` block".to_string()),
        Statement::Mutex(_) => Some("a `mutex` block".to_string()),
        Statement::TrgBinding { .. } => Some("a trigger binding".to_string()),
        Statement::InlineAsm { .. } => Some("inline asm".to_string()),
        Statement::Block(_) => Some("a nested block".to_string()),
        _ => Some("an unsupported statement".to_string()),
    }
}

/// The reason one expression is unsupported, if it is.
///
/// A call is supported **only** when the callee has a value summary, so the
/// prover never claims a proof over a value it cannot evaluate.
fn expr_reason(expr: &Expr, sums: &HashMap<String, Summary>) -> Option<String> {
    if let Some(reason) = crate::domain::expression_node_reason(expr) {
        return Some(reason);
    }
    match expr {
        Expr::Decimal(_)
        | Expr::Char(_)
        | Expr::Bool(_)
        | Expr::Float(_)
        | Expr::BeginProgram
        | Expr::UnitLiteral { .. }
        | Expr::Identifier(_)
        | Expr::Wildcard => None,
        Expr::BinaryOp(_, l, r) => expr_reason(l, sums).or_else(|| expr_reason(r, sums)),
        Expr::UnaryOp(_, x) => expr_reason(x, sums),
        Expr::AddrOf(x) | Expr::Consume(x) => expr_reason(x, sums),
        Expr::Call(name, args, _) => {
            // A `Load#` with a modellable literal width is admitted: its value
            // is a zero-extended word, so the prover can bound it. Everything
            // else still needs a summary (or stays out of reach).
            let modelled_load = name == "Load#" && crate::symbolic::load_width(args).is_some();
            let modelled_length = name == "CharCount#" && args.len() == 1;
            if !modelled_load && !modelled_length && !sums.contains_key(name) {
                return Some(format!("a call to `{name}`, which has no value summary"));
            }
            args.iter().find_map(|a| expr_reason(a, sums))
        }
        Expr::Field(..) => Some("field access".to_string()),
        Expr::Index(..) => Some("indexing".to_string()),
        Expr::MethodCall(..) => Some("a method call".to_string()),
        // A condition table is parsed as a statement-position match. Value
        // matches and nested matches still need a result-binding model.
        Expr::Match(..) => Some("a `match` expression outside a statement position".to_string()),
        Expr::Block(..) => Some("a block expression outside a verified match arm".to_string()),
        // A tuple *literal* is the shape a multi-value result returns; its
        // components are checked individually and the result is bound per field
        // (`term.N`). Lists stay out of the model.
        Expr::Tuple(items) => items.iter().find_map(|item| expr_reason(item, sums)),
        Expr::List(_) => Some("a list or tuple literal".to_string()),
        // Length reflection on a handle is modelled (phase 2b); the *base* type
        // is checked by `unsupported_length_reflection`, which can see the
        // declared types this expression-level gate cannot.
        Expr::Reflect(_, target, _) if target == "Length" => None,
        Expr::Reflect(..) => Some("reflection".to_string()),
        _ => Some("an unsupported expression".to_string()),
    }
}

/// Validate an expression used as a whole statement.
///
/// The parser lowers `when { cond => body, ... }` to
/// `Statement::Expression(Expr::Match(0, arms))`. That shared match shape is
/// admitted here only for the supported guarded-wildcard condition-table
/// subset; every other expression keeps the ordinary expression gate and every
/// other match remains an explicit skip.
fn statement_expression_reason(expr: &Expr, sums: &HashMap<String, Summary>) -> Option<String> {
    match expr {
        Expr::Match(scrutinee, arms) => match_table_reason(scrutinee, arms, sums),
        _ => expr_reason(expr, sums),
    }
}

/// Admission for a statement-position condition table.
///
/// The supported subset is exactly the semantics the path walker can model:
/// wildcard arms in source order, each non-final arm guarded by a modeled Bool
/// expression, one final unguarded fallback, and arm bodies that are either a
/// modeled expression or a block of modeled statements. Restricting the
/// patterns here is what prevents a value-pattern match from being treated as
/// if every arm could run.
fn match_table_reason(
    scrutinee: &Expr,
    arms: &[crate::ast::MatchArm],
    sums: &HashMap<String, Summary>,
) -> Option<String> {
    if let Some(reason) = expr_reason(scrutinee, sums) {
        return Some(reason);
    }
    let Some((fallback, guarded)) = arms.split_last() else {
        return Some("an empty `match`".to_string());
    };
    if fallback.guard.is_some() {
        return Some("a `match` without a final unguarded `_` fallback".to_string());
    }
    for arm in guarded {
        if let Some(reason) = match_arm_reason(arm, sums) {
            return Some(reason);
        }
        if arm.guard.is_none() {
            return Some("an unguarded `match` arm before the final fallback".to_string());
        }
    }
    match_arm_reason(fallback, sums)
}

fn match_arm_reason(arm: &crate::ast::MatchArm, sums: &HashMap<String, Summary>) -> Option<String> {
    if !matches!(arm.pattern, crate::ast::Pattern::Wildcard) {
        return Some("a non-wildcard `match` pattern".to_string());
    }
    if let Some(guard) = &arm.guard {
        if let Some(reason) = expr_reason(guard, sums) {
            return Some(reason);
        }
    }
    match arm.body.as_ref() {
        Expr::Block(statements) => unsupported_reason(statements, sums),
        body => expr_reason(body, sums),
    }
}

/// A function's returned value, as an expression over its parameters.
///
/// Only unconditional single-value bodies get one: a value that depends on a
/// guard has no single expression to substitute, and guessing one would turn an
/// unproved contract into a false proof.
#[derive(Debug, Clone)]
struct Summary {
    params: Vec<String>,
    value: Expr,
}

/// Build parameter-only word and Boolean summaries, closing over pure callees.
///
/// Iterates to a fixpoint: a body calling a function with no summary yet is
/// retried next round. Recursion therefore never acquires a summary — the sound
/// answer, since a self-referential summary would be a guess rather than a
/// proof.
fn build_summaries<'a>(
    items: impl Iterator<Item = &'a TopLevel>,
    resolve: &crate::domain::TypeResolver<'_>,
    globals: &std::collections::HashSet<String>,
) -> HashMap<String, Summary> {
    let candidates: Vec<(&str, Vec<String>, &[Statement])> = items
        .filter(|item| crate::domain::unsupported_declaration(item, resolve, globals).is_none())
        .filter_map(summary_candidate)
        .collect();
    let mut sums: HashMap<String, Summary> = HashMap::new();
    // Each round adds a summary or ends the loop, so this terminates.
    for _ in 0..=candidates.len() {
        let mut added = false;
        for (name, params, body) in &candidates {
            if sums.contains_key(*name) || !body_supported(body, &sums) {
                continue;
            }
            let Ok(flattened) = inline_body(body, &sums) else {
                continue;
            };
            let Ok(value) = evaluate_body(&flattened) else {
                continue;
            };
            if !summary_mentions_only_params(&value, params) {
                continue;
            }
            sums.insert(
                (*name).to_string(),
                Summary {
                    params: params.clone(),
                    value,
                },
            );
            added = true;
        }
        if !added {
            break;
        }
    }
    sums
}

/// The (name, parameters, body) a summary could be built from.
fn summary_candidate(item: &TopLevel) -> Option<(&str, Vec<String>, &[Statement])> {
    match item {
        TopLevel::Definition(d) => Some((
            &d.name,
            d.parameters.iter().map(|(n, _)| n.clone()).collect(),
            d.body.as_slice(),
        )),
        TopLevel::Transaction(t) => Some((
            &t.name,
            t.parameters.iter().map(|(n, _)| n.clone()).collect(),
            t.body.as_slice(),
        )),
        _ => None,
    }
}

/// Evaluate a call-free, guard-free body to the expression it returns.
///
/// Parameters stay unbound so `eval_symbolic` captures their immutable entry
/// atoms. Returning a saved value must not resolve those atoms through the
/// callee's final assignments (which may have overwritten its parameters).
fn evaluate_body(body: &[Statement]) -> Result<Expr, ()> {
    let mut state = SymbolicState::empty();
    for stmt in body {
        match stmt {
            Statement::Assign(lhs, e) => {
                let Expr::Identifier(name) = lhs else {
                    return Err(());
                };
                state
                    .assignments
                    .insert(name.clone(), eval_symbolic(e, &state));
            }
            Statement::Let {
                name, names, expr, ..
            } => {
                // A plain `let x = e;` carries one name; only a multi-target
                // binding stops the body from having a single value. Requiring
                // an empty list silently denied a summary to every callee whose
                // body contained an ordinary `let`.
                if names.len() > 1 {
                    return Err(());
                }
                if let Some(e) = expr {
                    state
                        .assignments
                        .insert(name.clone(), eval_symbolic(e, &state));
                }
            }
            Statement::Term(Some(e)) | Statement::EndProgram(Some(e)) | Statement::Tail(e) => {
                return evaluate_result(e, &state);
            }
            Statement::Gate(_) | Statement::Check(_) => {}
            // A statement-position expression is normally pure. A lowered
            // match is control flow with assignments inside its arms, so it
            // cannot be ignored when deriving a call-free value summary.
            Statement::Expression(Expr::Match(..)) => return Err(()),
            Statement::Expression(_) => {}
            // Guards pick between values; a non-value exit has no result.
            _ => return Err(()),
        }
    }
    Err(())
}

/// Evaluate a terminating expression into a summary value.
///
/// A single-valued result is its snapshot expression. A multi-value (tuple)
/// result becomes a tuple of per-field expressions, so a caller can read
/// `term.N` through `bind_output` — the same field split the postcondition and
/// the path walk already use. Without this, a tuple-returning callee could
/// never earn a summary and its callers stayed out of the model
/// ("a call to X, which has no value summary" — value-summaries phase 2).
fn evaluate_result(expr: &Expr, state: &SymbolicState) -> Result<Expr, ()> {
    if let Expr::Tuple(elements) = expr {
        let mut fields = Vec::with_capacity(elements.len());
        for element in elements {
            fields.push(
                crate::symbolic::snapshot::value_expr(&eval_symbolic(element, state)).ok_or(())?,
            );
        }
        return Ok(Expr::Tuple(fields));
    }
    crate::symbolic::snapshot::value_expr(&eval_symbolic(expr, state)).ok_or(())
}

/// Replace every summarised call in a body with the callee's value form.
fn inline_body(body: &[Statement], sums: &HashMap<String, Summary>) -> Result<Vec<Statement>, ()> {
    body.iter().map(|stmt| inline_stmt(stmt, sums)).collect()
}

/// Replace summarised calls in one statement.
fn inline_stmt(stmt: &Statement, sums: &HashMap<String, Summary>) -> Result<Statement, ()> {
    Ok(match stmt {
        Statement::Assign(lhs, e) => Statement::Assign(lhs.clone(), inline_expr(e, sums, 0)?),
        Statement::Let {
            name,
            names,
            ty,
            expr,
            modifiers,
        } => Statement::Let {
            name: name.clone(),
            names: names.clone(),
            ty: ty.clone(),
            expr: match expr {
                Some(e) => Some(inline_expr(e, sums, 0)?),
                None => None,
            },
            modifiers: modifiers.clone(),
        },
        Statement::Guarded(c, inner) => {
            Statement::Guarded(inline_expr(c, sums, 0)?, inline_body(inner, sums)?)
        }
        Statement::Term(Some(e)) => Statement::Term(Some(inline_expr(e, sums, 0)?)),
        Statement::EndProgram(Some(e)) => Statement::EndProgram(Some(inline_expr(e, sums, 0)?)),
        Statement::Tail(e) => Statement::Tail(inline_expr(e, sums, 0)?),
        Statement::Gate(c) => Statement::Gate(inline_expr(c, sums, 0)?),
        Statement::Check(c) => Statement::Check(inline_expr(c, sums, 0)?),
        Statement::Expression(e) => Statement::Expression(inline_expr(e, sums, 0)?),
        // These statements were admitted as non-returning path ends; they carry
        // no call to summarise, and rejecting them here would turn an admitted
        // dead path into a misleading "call could not be inlined" skip.
        Statement::Halt | Statement::Trap | Statement::Rollback(_) => stmt.clone(),
        // Everything else is rejected before inlining is attempted.
        _ => return Err(()),
    })
}

/// Replace summarised calls in one expression.
fn inline_expr(expr: &Expr, sums: &HashMap<String, Summary>, depth: usize) -> Result<Expr, ()> {
    if depth > SUBST_DEPTH_CAP {
        return Err(());
    }
    Ok(match expr {
        Expr::BinaryOp(kind, l, r) => Expr::BinaryOp(
            *kind,
            Box::new(inline_expr(l, sums, depth)?),
            Box::new(inline_expr(r, sums, depth)?),
        ),
        Expr::UnaryOp(kind, x) => Expr::UnaryOp(*kind, Box::new(inline_expr(x, sums, depth)?)),
        // A tuple literal's components are inlined individually so a nested
        // summarised call inside one still reaches its value form.
        Expr::Tuple(items) => Expr::Tuple(
            items
                .iter()
                .map(|item| inline_expr(item, sums, depth))
                .collect::<Result<_, _>>()?,
        ),
        Expr::Call(name, args, _) => {
            // A modelled intrinsic keeps its call form: it has no summary to
            // inline, but `eval_symbolic` gives it an interval directly.
            if name == "Load#" && crate::symbolic::load_width(args).is_some() {
                return Ok(expr.clone());
            }
            // `CharCount#` is a handle's length atom (phase 2b). Without this the
            // body fails as "a call could not be inlined" even though the call is
            // modelled — the two gates have to agree on what is in the model.
            if name == "CharCount#" && args.len() == 1 {
                return Ok(expr.clone());
            }
            let Some(sum) = sums.get(name) else {
                return Err(());
            };
            if sum.params.len() != args.len() {
                return Err(());
            }
            let inlined: Vec<Expr> = args
                .iter()
                .map(|a| inline_expr(a, sums, depth + 1))
                .collect::<Result<_, _>>()?;
            substitute_params(&sum.value, &sum.params, &inlined)
        }
        other => other.clone(),
    })
}

/// Replace the callee's parameters with the caller's argument expressions.
///
/// `Field` and `Tuple` arms are what let a multi-field summary substitute into
/// a caller: a callee whose result is `(acc, i)` yields `term.0`/`term.1`
/// bindings via these arms (value-summaries phase 2).
fn substitute_params(expr: &Expr, params: &[String], args: &[Expr]) -> Expr {
    match expr {
        Expr::Identifier(name) => match params.iter().position(|p| p == name) {
            Some(index) => args[index].clone(),
            None => expr.clone(),
        },
        Expr::BinaryOp(kind, l, r) => Expr::BinaryOp(
            *kind,
            Box::new(substitute_params(l, params, args)),
            Box::new(substitute_params(r, params, args)),
        ),
        Expr::UnaryOp(kind, x) => {
            Expr::UnaryOp(*kind, Box::new(substitute_params(x, params, args)))
        }
        Expr::Field(base, field) => Expr::Field(
            Box::new(substitute_params(base, params, args)),
            field.clone(),
        ),
        Expr::Tuple(items) => Expr::Tuple(
            items
                .iter()
                .map(|item| substitute_params(item, params, args))
                .collect(),
        ),
        other => other.clone(),
    }
}

/// Whether a summary value mentions only the callee's parameters.
///
/// `free_idents` does not descend into tuples, so a tuple summary is checked
/// field by field — otherwise a summary that referenced one of the callee's
/// locals would pass vacuously and smuggle a caller-invisible name into the
/// caller's model.
fn summary_mentions_only_params(value: &Expr, params: &[String]) -> bool {
    match value {
        Expr::Tuple(fields) => fields
            .iter()
            .all(|field| summary_mentions_only_params(field, params)),
        _ => mentions_only(value, params),
    }
}

/// Whether every free identifier of `expr` is one of `allowed`.
fn mentions_only(expr: &Expr, allowed: &[String]) -> bool {
    free_idents(expr)
        .iter()
        .all(|name| allowed.iter().any(|p| p == name))
}

#[cfg(test)]
mod prover_api_tests {
    use super::verify_bodies;
    use crate::ast::{BinaryOpKind, Contract, Definition, Expr, Statement, TopLevel};

    /// Build `defn f(x) [x >= 0][term >= 0] { term x; }` without any frontend.
    #[test]
    fn a_constructed_definition_is_proved() {
        let ge = |lhs: Expr, rhs: i64| {
            Expr::BinaryOp(
                BinaryOpKind::Ge,
                Box::new(lhs),
                Box::new(Expr::Decimal(rhs)),
            )
        };
        let contract = Contract::proven(
            ge(Expr::Identifier("x".into()), 0),
            ge(Expr::Identifier("term".into()), 0),
        );
        let body = vec![Statement::Term(Some(Expr::Identifier("x".into())))];
        let item = TopLevel::Definition(Definition::prover_defn("f", contract, body));

        let report = verify_bodies(&[item]);
        assert_eq!(
            report.proven,
            vec!["f".to_string()],
            "unproven: {:?}",
            report.unproven
        );
        assert!(report.violated.is_empty());
    }

    /// A false contract built the same way is refuted, not silently accepted.
    #[test]
    fn a_constructed_false_contract_is_violated() {
        let contract = Contract::proven(
            Expr::Bool(true),
            Expr::BinaryOp(
                BinaryOpKind::Eq,
                Box::new(Expr::Identifier("term".into())),
                Box::new(Expr::Decimal(0)),
            ),
        );
        let body = vec![Statement::Term(Some(Expr::Decimal(5)))];
        let item = TopLevel::Definition(Definition::prover_defn("g", contract, body));

        let report = verify_bodies(&[item]);
        assert_eq!(report.violated.len(), 1, "proven: {:?}", report.proven);
    }
}

#[cfg(test)]
mod structural_derivation_tests {
    use super::verify_bodies;
    use crate::ast::{BinaryOpKind, Contract, Definition, Expr, Statement, TopLevel};

    /// A field projection in a postcondition is resolved structurally from the
    /// body's field assignment, without Z3: `x.n = 5; [x.n > 0]` holds because
    /// the field map records `("x", "n") -> 5` and `5 > 0` is a concrete order.
    #[test]
    fn field_assignment_proves_field_postcondition() {
        let x_n = || Expr::Field(Box::new(Expr::Identifier("x".into())), "n".into());
        let body = vec![
            Statement::Assign(x_n(), Expr::Decimal(5)),
            Statement::Term(Some(Expr::Decimal(0))),
        ];
        let post = Expr::BinaryOp(
            BinaryOpKind::Gt,
            Box::new(x_n()),
            Box::new(Expr::Decimal(0)),
        );
        let contract = Contract::proven(Expr::Bool(true), post);
        let item = TopLevel::Definition(Definition::prover_defn("f_field", contract, body));

        let report = verify_bodies(&[item]);
        assert!(
            report.proven.iter().any(|n| n == "f_field"),
            "field postcondition should be proved structurally; unproven: {:?}; skipped: {:?}",
            report.unproven,
            report.skipped
        );
        assert!(report.violated.is_empty());
    }

    /// Reassigning the base object (`x = y`) invalidates any earlier `x.n = …`
    /// value.  The stale entry must NOT be used to prove `x.n > 0` after the
    /// reassignment, so the body must not appear as proven (the postcondition
    /// is undecidable without a value for the new `x`).
    #[test]
    fn field_reassignment_invalidates_stale_value() {
        let x_n = || Expr::Field(Box::new(Expr::Identifier("x".into())), "n".into());
        let body = vec![
            Statement::Assign(x_n(), Expr::Decimal(5)),
            Statement::Assign(Expr::Identifier("x".into()), Expr::Identifier("y".into())),
            Statement::Term(Some(Expr::Decimal(0))),
        ];
        let post = Expr::BinaryOp(
            BinaryOpKind::Gt,
            Box::new(x_n()),
            Box::new(Expr::Decimal(0)),
        );
        let contract = Contract::proven(Expr::Bool(true), post);
        let item = TopLevel::Definition(Definition::prover_defn("f_stale", contract, body));

        let report = verify_bodies(&[item]);
        assert!(
            !report.proven.iter().any(|n| n == "f_stale"),
            "stale field value was incorrectly used to prove; proven: {:?}",
            report.proven
        );
    }

    /// Additive identity: `term = a + 0` reduces to `a`, so `term == a` is
    /// structural equality, provable without Z3.
    #[test]
    fn additive_identity_proves_structural_equality() {
        let a = Expr::Identifier("a".into());
        let body = vec![Statement::Term(Some(Expr::BinaryOp(
            BinaryOpKind::Add,
            Box::new(a.clone()),
            Box::new(Expr::Decimal(0)),
        )))];
        let post = Expr::BinaryOp(
            BinaryOpKind::Eq,
            Box::new(Expr::Identifier("term".into())),
            Box::new(a),
        );
        let contract = Contract::proven(Expr::Bool(true), post);
        let item = TopLevel::Definition(Definition::prover_defn("f_id", contract, body));

        let report = verify_bodies(&[item]);
        assert!(
            report.proven.iter().any(|n| n == "f_id"),
            "a + 0 == a should be proved structurally; unproven: {:?}",
            report.unproven
        );
    }

    /// Zero absorption: `term = a * 0` reduces to `0`, so `term == 0` holds
    /// for any `a`, provable without Z3.
    #[test]
    fn zero_multiplication_proves_zero_result() {
        let body = vec![Statement::Term(Some(Expr::BinaryOp(
            BinaryOpKind::Mul,
            Box::new(Expr::Identifier("a".into())),
            Box::new(Expr::Decimal(0)),
        )))];
        let post = Expr::BinaryOp(
            BinaryOpKind::Eq,
            Box::new(Expr::Identifier("term".into())),
            Box::new(Expr::Decimal(0)),
        );
        let contract = Contract::proven(Expr::Bool(true), post);
        let item = TopLevel::Definition(Definition::prover_defn("f_zero", contract, body));

        let report = verify_bodies(&[item]);
        assert!(
            report.proven.iter().any(|n| n == "f_zero"),
            "a * 0 == 0 should be proved structurally; unproven: {:?}",
            report.unproven
        );
    }
}

#[cfg(test)]
mod tautology_discharge_tests {
    use super::verify_bodies;
    use crate::ast::{BinaryOpKind, Contract, Definition, Expr, Statement, TopLevel};

    /// Build `defn name() [true][post] { term <body_expr>; }` and return the report.
    ///
    /// The cache guard is held because a postcondition outside the structural
    /// rules escalates to the solver, whose cache and statistics are
    /// process-global and shared with `smt::tests`.
    fn report_for(name: &str, post: Expr, body_expr: Expr) -> crate::verify::BodyReport {
        let _guard = crate::smt::cache_test_guard();
        let body = vec![Statement::Term(Some(body_expr))];
        let contract = Contract::proven(Expr::Bool(true), post);
        let item = TopLevel::Definition(Definition::prover_defn(name, contract, body));
        verify_bodies(&[item])
    }

    fn ident(name: &str) -> Expr {
        Expr::Identifier(name.into())
    }

    fn binop(op: BinaryOpKind, l: Expr, r: Expr) -> Expr {
        Expr::BinaryOp(op, Box::new(l), Box::new(r))
    }

    /// `x == 0 || x != 0` is a complementary pair: every integer satisfies it,
    /// so the postcondition holds without consulting the solver.
    #[test]
    fn complementary_comparisons_are_a_tautology() {
        let post = binop(
            BinaryOpKind::Or,
            binop(BinaryOpKind::Eq, ident("x"), Expr::Decimal(0)),
            binop(BinaryOpKind::Neq, ident("x"), Expr::Decimal(0)),
        );
        let report = report_for("f_complement", post, ident("x"));
        assert!(
            report.proven.iter().any(|n| n == "f_complement"),
            "x == 0 || x != 0 must be a tautology; unproven: {:?}",
            report.unproven
        );
    }

    /// Order pairs are complementary too: `x < k || x >= k`.
    #[test]
    fn complementary_order_pair_is_a_tautology() {
        let post = binop(
            BinaryOpKind::Or,
            binop(BinaryOpKind::Lt, ident("x"), Expr::Decimal(5)),
            binop(BinaryOpKind::Ge, ident("x"), Expr::Decimal(5)),
        );
        let report = report_for("f_order", post, ident("x"));
        assert!(report.proven.iter().any(|n| n == "f_order"));
    }

    /// The same pair under `&&` can never hold, so the path is refuted —
    /// a violation, not an undecided obligation.
    #[test]
    fn complementary_conjunction_is_refuted() {
        let post = binop(
            BinaryOpKind::And,
            binop(BinaryOpKind::Eq, ident("x"), Expr::Decimal(0)),
            binop(BinaryOpKind::Neq, ident("x"), Expr::Decimal(0)),
        );
        let report = report_for("f_contra", post, ident("x"));
        assert!(
            report.violated.iter().any(|n| n.contains("f_contra")),
            "x == 0 && x != 0 must be refuted; violated: {:?}; unproven: {:?}",
            report.violated,
            report.unproven
        );
    }

    /// `b_term == true || b_term == false` covers the whole Bool domain.
    /// Mirrors `is_ws_byte`, whose term is a disjunction of comparisons.
    #[test]
    fn bool_domain_exhaustion_is_a_tautology() {
        let term_expr = || binop(BinaryOpKind::Eq, ident("x"), Expr::Decimal(0));
        let post = binop(
            BinaryOpKind::Or,
            binop(BinaryOpKind::Eq, term_expr(), Expr::Bool(true)),
            binop(BinaryOpKind::Eq, term_expr(), Expr::Bool(false)),
        );
        let report = report_for("f_bool", post, term_expr());
        assert!(
            report.proven.iter().any(|n| n == "f_bool"),
            "(x == 0) == true || (x == 0) == false must be a tautology; unproven: {:?}",
            report.unproven
        );
    }

    /// Over-discharge guard: a repeated comparison is NOT exhaustive, so it
    /// must stay undecided rather than being reported as proved.
    #[test]
    fn repeated_comparison_is_not_a_tautology() {
        let term_expr = || binop(BinaryOpKind::Eq, ident("x"), Expr::Decimal(0));
        let post = binop(
            BinaryOpKind::Or,
            binop(BinaryOpKind::Eq, term_expr(), Expr::Bool(true)),
            binop(BinaryOpKind::Eq, term_expr(), Expr::Bool(true)),
        );
        let report = report_for("f_repeat", post, term_expr());
        assert!(
            !report.proven.iter().any(|n| n == "f_repeat"),
            "a repeated comparison is not exhaustive and must not be proved"
        );
    }

    /// Over-discharge guard: two distinct integer constants do NOT exhaust the
    /// Int domain, so `x == 0 || x == 1` must stay undecided.
    #[test]
    fn integer_domain_is_not_exhausted_by_two_constants() {
        let post = binop(
            BinaryOpKind::Or,
            binop(BinaryOpKind::Eq, ident("x"), Expr::Decimal(0)),
            binop(BinaryOpKind::Eq, ident("x"), Expr::Decimal(1)),
        );
        let report = report_for("f_int", post, ident("x"));
        assert!(
            !report.proven.iter().any(|n| n == "f_int"),
            "x == 0 || x == 1 must not be treated as exhaustive"
        );
        assert!(!report.violated.iter().any(|n| n.contains("f_int")));
    }
}

#[cfg(test)]
mod wrapping_comparison_tests {
    use super::*;
    use BinaryOpKind::{Ge, Gt, Le, Lt};
    use ProofVerdict::{Holds, Undecided, Violated};
    use SymbolicValue::{Binary, Identifier};
    fn lit(n: i64) -> SymbolicValue {
        SymbolicValue::int_literal(n)
    }

    fn binary(op: &str, a: SymbolicValue, b: SymbolicValue) -> SymbolicValue {
        Binary(op.into(), Box::new(a), Box::new(b))
    }

    #[test]
    fn wrapping_ranges_cannot_discharge_or_refute_ordering() {
        let n = Identifier("n".into());
        let bounds = HashMap::from([(
            "n".into(),
            Bound {
                lower: 0,
                upper: i64::MAX,
            },
        )]);
        let increment = binary("+", n.clone(), lit(1));
        for op in [Gt, Ge, Lt, Le] {
            assert_eq!(
                rel_verdict(op, &increment, &lit(0), &bounds),
                Undecided,
                "{op:?}"
            );
        }
        for (op, k) in [("+", 1), ("*", 2)] {
            let value = binary(op, n.clone(), lit(k));
            assert_eq!(rel_verdict(Ge, &value, &n, &bounds), Undecided);
            assert_eq!(rel_verdict(Ge, &value, &lit(0), &bounds), Undecided);
        }
    }

    #[test]
    fn signed_endpoints_and_masked_offsets_are_checked() {
        let n = Identifier("n".into());
        let bounds = HashMap::from([(
            "n".into(),
            Bound {
                lower: i64::MIN,
                upper: 0,
            },
        )]);
        for (op, k) in [("+", -1), ("*", -1)] {
            let value = binary(op, n.clone(), lit(k));
            assert_eq!(rel_verdict(Ge, &value, &lit(0), &bounds), Undecided);
        }
        let masked = binary("&", n, lit(255));
        let safe = binary("+", masked.clone(), lit(i64::MAX - 255));
        let wraps = binary("+", masked, lit(i64::MAX - 254));
        assert_eq!(rel_verdict(Gt, &safe, &lit(0), &bounds), Holds);
        assert_eq!(rel_verdict(Gt, &wraps, &lit(0), &bounds), Undecided);
    }

    #[test]
    fn bounded_ordering_uses_the_actual_operation() {
        let n = Identifier("n".into());
        let bounds = HashMap::from([(
            "n".into(),
            Bound {
                lower: 0,
                upper: 10,
            },
        )]);
        let sum = binary("+", n.clone(), lit(1));
        assert_eq!(rel_verdict(Gt, &sum, &lit(0), &bounds), Holds);
        assert_eq!(rel_verdict(Ge, &sum, &n, &bounds), Holds);
        let double = binary("*", lit(2), n.clone());
        assert_eq!(rel_verdict(Ge, &double, &n, &bounds), Holds);
        let zero = binary("*", n.clone(), lit(0));
        assert_ne!(rel_verdict(Ge, &zero, &n, &bounds), Holds);
        let signed = HashMap::from([(
            "n".into(),
            Bound {
                lower: -5,
                upper: 2,
            },
        )]);
        for value in [binary("+", n.clone(), lit(-1)), binary("*", n, lit(2))] {
            assert_ne!(rel_verdict(Ge, &value, &lit(-5), &signed), Holds);
        }
    }

    #[test]
    fn comparisons_require_nonwrapping_extrema_before_solver_escalation() {
        let n = Identifier("n".into());
        let plus = binary("+", n.clone(), lit(1));
        let times = binary("*", lit(2), n.clone());
        let masked = binary("+", binary("&", n.clone(), lit(i64::MAX)), lit(1));
        let mut bounds = HashMap::from([(
            "n".into(),
            Bound {
                lower: 0,
                upper: i64::MAX,
            },
        )]);
        for expr in [&plus, &times, &masked] {
            assert_eq!(rel_verdict(Gt, expr, &lit(0), &bounds), Undecided);
            assert_eq!(rel_verdict(Ge, expr, &lit(0), &bounds), Undecided);
            assert_eq!(rel_verdict(Le, expr, &lit(0), &bounds), Undecided);
            assert_eq!(rel_verdict(Ge, expr, &n, &bounds), Undecided);
        }
        bounds.insert(
            "n".into(),
            Bound {
                lower: 0,
                upper: i64::MAX / 2,
            },
        );
        assert_eq!(rel_verdict(Ge, &times, &n, &bounds), Holds);
        assert_eq!(rel_verdict(Le, &n, &times, &bounds), Holds);
        assert_eq!(rel_verdict(Lt, &lit(0), &plus, &bounds), Holds);
        assert_eq!(rel_verdict(Ge, &plus, &lit(i64::MAX), &bounds), Violated);
        bounds.insert(
            "n".into(),
            Bound {
                lower: 0,
                upper: i64::MAX - 1,
            },
        );
        assert_eq!(rel_verdict(Gt, &plus, &lit(0), &bounds), Holds);
    }

    #[test]
    fn disjoint_bits_can_exceed_either_operand() {
        let bounds = HashMap::from([
            ("a".into(), Bound { lower: 0, upper: 1 }),
            ("b".into(), Bound { lower: 0, upper: 2 }),
        ]);
        let bits = binary("|", Identifier("a".into()), Identifier("b".into()));
        assert_eq!(non_negative_bound(&bits, &bounds).unwrap().upper, 3);
    }

    #[test]
    fn signed_corners_and_zero_factors_constrain_ordering() {
        let n = Identifier("n".into());
        let k = Identifier("k".into());
        let bounds = HashMap::from([
            (
                "n".into(),
                Bound {
                    lower: 1,
                    upper: 10,
                },
            ),
            ("k".into(), Bound { lower: 0, upper: 1 }),
        ]);
        assert_eq!(
            rel_verdict(Ge, &binary("*", n.clone(), k), &n, &bounds),
            Undecided
        );
        let mixed = Bound {
            lower: -4,
            upper: 2,
        };
        assert_eq!(
            mixed.checked_product(mixed),
            Some(Bound {
                lower: -8,
                upper: 16
            })
        );
        assert_eq!(
            mixed.checked_sum(mixed),
            Some(Bound {
                lower: -8,
                upper: 4
            })
        );
        assert_eq!(mixed.checked_product(Bound::FULL), None);
        assert_eq!(mixed.checked_sum(Bound::FULL), None);
    }
}

#[cfg(test)]
mod mask_bound_tests {
    use super::verify_bodies;
    use crate::ast::{BinaryOpKind, Contract, Definition, Expr, Statement, TopLevel};

    fn report_for(name: &str, post: Expr, body: Vec<Statement>) -> crate::verify::BodyReport {
        let _guard = crate::smt::cache_test_guard();
        let contract = Contract::proven(Expr::Bool(true), post);
        let item = TopLevel::Definition(Definition::prover_defn(name, contract, body));
        verify_bodies(&[item])
    }

    fn ident(name: &str) -> Expr {
        Expr::Identifier(name.into())
    }

    fn masked(mask: i64) -> Expr {
        Expr::BinaryOp(
            BinaryOpKind::BitAnd,
            Box::new(ident("x")),
            Box::new(Expr::Decimal(mask)),
        )
    }

    fn cmp(op: BinaryOpKind, l: Expr, r: Expr) -> Expr {
        Expr::BinaryOp(op, Box::new(l), Box::new(r))
    }

    /// `x & 0xFF` is in [0, 255], so the upper bound is decided.
    ///
    /// The postcondition names `term` rather than the mask expression: a
    /// contract that itself contains `&` is rejected as ill-sorted by the word
    /// model (the same admission gate that rejected shift expressions), so
    /// writing it inline would test the gate, not the inference.
    #[test]
    fn byte_mask_is_non_negative_and_bounded() {
        let post = cmp(BinaryOpKind::Le, ident("term"), Expr::Decimal(255));
        let report = report_for(
            "f_byte_mask",
            post,
            vec![Statement::Term(Some(masked(0xFF)))],
        );
        assert!(
            report.proven.iter().any(|n| n == "f_byte_mask"),
            "x & 0xFF <= 255 must be proved; unproven: {:?}",
            report.unproven
        );
    }

    /// The 32-bit mask case (`sha1_f`, `rotl32`).
    #[test]
    fn word_mask_is_bounded_by_the_mask() {
        let post = cmp(BinaryOpKind::Le, ident("term"), Expr::Decimal(4294967295));
        let report = report_for(
            "f_word_mask",
            post,
            vec![Statement::Term(Some(masked(4294967295)))],
        );
        assert!(
            report.proven.iter().any(|n| n == "f_word_mask"),
            "x & MASK32 <= MASK32 must be proved; unproven: {:?}",
            report.unproven
        );
    }

    /// Soundness guard: a negative mask is the identity, not a range, so a
    /// small upper bound must NOT be inferred.
    #[test]
    fn negative_mask_yields_no_bound() {
        let post = cmp(BinaryOpKind::Le, ident("term"), Expr::Decimal(5));
        let report = report_for("f_neg_mask", post, vec![Statement::Term(Some(masked(-1)))]);
        assert!(
            !report.proven.iter().any(|n| n == "f_neg_mask"),
            "x & -1 must not be bounded by 5"
        );
        assert!(!report.violated.iter().any(|n| n.contains("f_neg_mask")));
    }

    /// A masked value assigned to a local carries its interval to that local.
    #[test]
    fn assigned_mask_interval_reaches_the_local() {
        let body = vec![
            Statement::Let {
                name: "lo".into(),
                names: Vec::new(),
                ty: None,
                expr: Some(masked(4294967295)),
                modifiers: Vec::new(),
            },
            Statement::Term(Some(ident("lo"))),
        ];
        let post = cmp(BinaryOpKind::Le, ident("lo"), Expr::Decimal(4294967295));
        let report = report_for("f_mask_let", post, body);
        assert!(
            report.proven.iter().any(|n| n == "f_mask_let"),
            "a masked local must carry its interval; unproven: {:?}",
            report.unproven
        );
    }
}

#[cfg(test)]
mod constant_shift_bound_tests {
    use super::verify_bodies;
    use crate::ast::{BinaryOpKind as Op, Contract, Definition, Expr, Statement, TopLevel};

    fn ident(name: &str) -> Expr {
        Expr::Identifier(name.into())
    }

    fn int(value: i64) -> Expr {
        Expr::Decimal(value)
    }

    fn bin(op: Op, left: Expr, right: Expr) -> Expr {
        Expr::BinaryOp(op, Box::new(left), Box::new(right))
    }

    fn shift(value: i64, count: i64) -> Expr {
        bin(Op::Shl, int(value), int(count))
    }

    fn guarded(condition: Expr, body: Vec<Statement>) -> Statement {
        Statement::Guarded(condition, body)
    }

    fn term(expr: Expr) -> Statement {
        Statement::Term(Some(expr))
    }

    fn issue_313_body() -> Vec<Statement> {
        vec![
            guarded(
                bin(
                    Op::And,
                    bin(Op::Eq, ident("exp11"), int(0)),
                    bin(Op::Eq, ident("mant"), int(0)),
                ),
                vec![term(int(1))],
            ),
            guarded(
                bin(
                    Op::And,
                    bin(Op::Eq, ident("exp11"), int(0)),
                    bin(Op::Gt, ident("mant"), int(0)),
                ),
                vec![term(ident("mant"))],
            ),
            term(bin(Op::Add, ident("mant"), shift(1, 52))),
        ]
    }

    #[test]
    fn issue_313_constant_shift_bounds_prove() {
        let _guard = crate::smt::cache_test_guard();
        let pre = bin(
            Op::And,
            bin(
                Op::And,
                bin(Op::Ge, ident("exp11"), int(0)),
                bin(Op::Le, ident("exp11"), int(2047)),
            ),
            bin(
                Op::And,
                bin(Op::Ge, ident("mant"), int(0)),
                bin(Op::Lt, ident("mant"), shift(1, 52)),
            ),
        );
        let post = bin(
            Op::And,
            bin(Op::Ge, ident("term"), int(1)),
            bin(Op::Lt, ident("term"), shift(1, 53)),
        );
        let item = TopLevel::Definition(Definition::prover_defn(
            "probe_mantissa",
            Contract::proven(pre, post),
            issue_313_body(),
        ));
        let report = verify_bodies(&[item]);
        assert!(
            report.proven.iter().any(|name| name == "probe_mantissa"),
            "constant-shift bounds must prove the issue #313 shape: unproven={:?} skipped={:?}",
            report.unproven,
            report.skipped
        );
        assert!(report.violated.is_empty(), "{:?}", report.violated);
    }

    #[test]
    fn out_of_range_constant_shift_stays_undecided() {
        let _guard = crate::smt::cache_test_guard();
        let pre = bin(
            Op::And,
            bin(Op::Ge, ident("mant"), int(0)),
            bin(Op::Lt, ident("mant"), shift(1, 64)),
        );
        let post = bin(Op::Lt, ident("term"), shift(1, 64));
        let item = TopLevel::Definition(Definition::prover_defn(
            "out_of_range_shift",
            Contract::proven(pre, post),
            vec![term(ident("mant"))],
        ));
        let report = verify_bodies(&[item]);
        assert!(
            !report
                .proven
                .iter()
                .any(|name| name == "out_of_range_shift"),
            "a shift outside 0..64 must not invent a bound: {:?}",
            report.proven
        );
        assert!(
            report
                .unproven
                .iter()
                .any(|entry| entry.starts_with("out_of_range_shift")),
            "the obligation must remain advisory-undecided: {:?}",
            report.unproven
        );
    }

    #[test]
    fn result_bound_summary_accepts_a_constant_shift() {
        let shifted_bound = bin(
            Op::And,
            bin(Op::Ge, ident("term"), int(0)),
            bin(Op::Lt, ident("term"), shift(1, 53)),
        );
        assert!(super::bounds_result_against_constant(&shifted_bound));
        let symbolic_bound = bin(Op::Lt, ident("term"), ident("limit"));
        assert!(!super::bounds_result_against_constant(&symbolic_bound));
    }

    #[test]
    fn constant_shift_equality_pins_a_point_value() {
        let _guard = crate::smt::cache_test_guard();
        let item = TopLevel::Definition(Definition::prover_defn(
            "pinned_shift",
            Contract::proven(
                bin(Op::Eq, ident("a"), shift(1, 4)),
                bin(Op::Eq, ident("term"), int(16)),
            ),
            vec![term(ident("a"))],
        ));
        let report = verify_bodies(&[item]);
        assert!(
            report.proven.iter().any(|name| name == "pinned_shift"),
            "a constant-shift equality must pin the value: unproven={:?}",
            report.unproven
        );
    }
}

#[cfg(test)]
mod unknown_identity_tests {
    use super::*;
    #[test]
    fn pointer_identity_does_not_prove_unknown_trees_equal() {
        let unknown = SymbolicValue::Unknown;
        assert!(!structural_eq(&unknown, &unknown));
        let tree = SymbolicValue::Binary(
            "+".into(),
            Box::new(unknown),
            Box::new(SymbolicValue::int_literal(1)),
        );
        assert!(!structural_eq(&tree, &tree));
    }
}

/// Origin attribution tests (2026-11-17, skip-origin reporting).
///
/// The point of the feature is that labels are *metadata*: these tests pin both
/// halves — the split is correct, and adding it cannot change a verdict.
/// 2026-12-06 (typed-asm plan C2 / INV-17): the BODY prover's own executor
/// must plant a range-typed binding's bound. `symbolic::enumerate_paths` is
/// not the path the VC takes — `walk_block` is — so the fact is pinned
/// here, at the executor the prover actually runs.
#[cfg(test)]
mod range_fact_tests {
    use super::*;
    use crate::ast::BitRange;

    #[test]
    fn range_typed_let_reaches_the_body_prover_state() {
        let ty = Type::Constrained(Box::new(Type::int()), BitRange::Range(0, 64));
        let body = vec![
            Statement::Let {
                name: "n".to_string(),
                names: Vec::new(),
                ty: Some(ty),
                expr: Some(Expr::Decimal(5)),
                modifiers: Vec::new(),
            },
            Statement::Term(Some(Expr::Decimal(0))),
        ];
        let mut terminated = Vec::new();
        walk_block(
            &body,
            SymbolicState::new(&Expr::Bool(true)),
            &mut terminated,
        );
        assert_eq!(terminated.len(), 1, "one straight-line path");
        let facts: Vec<String> = terminated[0]
            .path_constraints
            .iter()
            .map(|f| format!("{f}"))
            .collect();
        assert!(
            facts.iter().any(|f| f.contains('n') && f.contains("64")),
            "the body prover must see `n < 64`: {facts:?}"
        );
        assert!(
            facts.iter().any(|f| f.contains('n') && f.contains('0')),
            "the body prover must see `0 <= n`: {facts:?}"
        );
    }
}

#[cfg(test)]
mod origin_tests {
    use super::*;

    /// A report with one entry of each interesting kind.
    fn report() -> BodyReport {
        BodyReport {
            proven: vec!["mine".into(), "theirs".into()],
            unproven: vec!["dup: needs modular arithmetic".into()],
            violated: vec![],
            skipped: vec![
                "theirs: generic or variadic declaration has no scalar arithmetic model".into(),
                "mine: type Custom(\"Float\") is outside the signed 64-bit word model".into(),
                // Neither set claims this name: it must land in `own`, because an
                // unattributed name must never be written off as somebody else's.
                "unknown: call to Load# — no value summary".into(),
            ],
        }
    }

    fn table() -> OriginTable {
        OriginTable::new(
            ["mine", "dup"].iter().map(|s| s.to_string()).collect(),
            ["theirs", "dup"].iter().map(|s| s.to_string()).collect(),
        )
    }

    #[test]
    fn without_a_table_the_document_is_unchanged() {
        let json = report().to_json();
        let object = json.as_object().expect("object");
        // Exact key set: adding a key unconditionally would break every existing
        // consumer, which is why an empty table must produce the old shape.
        let mut keys: Vec<&str> = object.keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(keys, vec!["proven", "skipped", "unproven", "violated"]);
        assert!(json["skipped"][0].get("origin").is_none());
        assert!(json.get("summary").is_none());
    }

    #[test]
    fn a_table_labels_entries_and_keeps_reasons() {
        let json = report().to_json_with_origins(&table());
        assert_eq!(json["skipped"][0]["origin"], "imported");
        assert_eq!(json["skipped"][1]["origin"], "own");
        assert_eq!(json["skipped"][2]["origin"], "own");
        assert_eq!(json["proven"][0]["origin"], "own");
        assert_eq!(json["proven"][1]["origin"], "imported");
        // In both sets (`dup` is the file's own name, re-loaded as a module by
        // the prelude): `own` wins, because a legal program cannot have a genuine
        // cross-file clash — the import-conflict rule rejects it.
        assert_eq!(json["unproven"][0]["origin"], "own");
        // The reason survives labelling untouched.
        assert_eq!(
            json["skipped"][1]["reason"],
            "type Custom(\"Float\") is outside the signed 64-bit word model"
        );
    }

    #[test]
    fn summary_counts_reconcile_with_each_bucket() {
        let r = report();
        let json = r.to_json_with_origins(&table());
        let summary = &json["summary"];
        for (bucket, entries) in [
            ("proven", &r.proven),
            ("unproven", &r.unproven),
            ("violated", &r.violated),
            ("skipped", &r.skipped),
        ] {
            let own = summary[bucket]["own"].as_u64().unwrap();
            let imported = summary[bucket]["imported"].as_u64().unwrap();
            let total = summary[bucket]["total"].as_u64().unwrap();
            assert_eq!(
                own + imported,
                total,
                "{bucket}: origins must partition the bucket"
            );
            assert_eq!(
                total as usize,
                entries.len(),
                "{bucket}: total must be the bucket length"
            );
        }
        // two own (`mine`, `unknown`) + one imported (`theirs`)
        assert_eq!(summary["skipped"]["own"], 2);
        assert_eq!(summary["skipped"]["imported"], 1);
        assert_eq!(summary["unproven"]["own"], 1);
    }
}
