// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//! PE-5 C3: private scalar-slot width narrowing from HIR range facts.
//!
//! A private local storage slot created by the backend (the entry alloca for a
//! reassigned `let`) may use a narrower signed integer width when every value
//! that can ever be stored into it is proven by the HIR range domain to fit.
//! The consumer is fail-closed: observations, ABI/state boundaries, missing
//! or defeated producer facts, and opaque bodies keep the original width.
//!
//! Values are truncated into the slot and sign-extended back to the declared
//! width at every load, so all downstream arithmetic and ABI seams keep the
//! exact representation they had before the slot narrowed.

use super::{LlvmBackend, TypedRegister};
use crate::ast::Type;
use crate::hir::expr::{HirExpr, HirExprKind};
use crate::hir::fact_layer::{
    ConsumeOutcome, ConsumerId, FactId, FactKey, FactStatus, HirFactLayer, ValueVersion,
};
use crate::hir::ids::NodeId;
use crate::hir::ownership::HirValueKey;
use crate::hir::pattern::{HirPattern, HirPatternKind};
use crate::hir::stmt::{HirStmt, HirStmtKind};
use crate::proof_census::{SiteKind, record_consumed, record_missing_fact};
use std::collections::{BTreeSet, HashMap, HashSet};

pub(crate) const CONSUMER_ID: &str = "llvm.scalar_width.range";
const OBLIGATION: &str = "llvm.scalar_width.range";
const ORIGIN: &str = "llvm.scalar_width";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SlotWidth {
    I8,
    I16,
    I32,
}

impl SlotWidth {
    pub(crate) fn llvm(self) -> &'static str {
        match self {
            SlotWidth::I8 => "i8",
            SlotWidth::I16 => "i16",
            SlotWidth::I32 => "i32",
        }
    }
}

/// Why a candidate slot was not narrowed. `NotCandidate` and
/// `NoNarrowerWidth` are ordinary non-obligations; the rest are proof
/// deficits recorded by the proof census.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum WidthReject {
    NotCandidate,
    NoNarrowerWidth,
    AmbiguousBinding,
    BindingCollision,
    Modifier,
    OpaqueBody,
    Observation(&'static str),
    ArrowWrite,
    NoProducers,
    MissingProducer(u32),
    UnboundedProducer(u32),
    UnknownRecord(u32),
    Defeated { generation: u32, term: String },
    StaleRevision,
    FactNotProven(String),
}

impl WidthReject {
    fn records_deficit(&self) -> bool {
        !matches!(
            self,
            WidthReject::NotCandidate | WidthReject::NoNarrowerWidth
        )
    }

    pub(crate) fn reason(&self) -> String {
        match self {
            WidthReject::NotCandidate => "not-a-private-scalar-slot".to_string(),
            WidthReject::NoNarrowerWidth => "range-exceeds-narrower-width".to_string(),
            WidthReject::AmbiguousBinding => "ambiguous-binding".to_string(),
            WidthReject::BindingCollision => "binding-collision".to_string(),
            WidthReject::Modifier => "modifier-pin".to_string(),
            WidthReject::OpaqueBody => "opaque-hir-body".to_string(),
            WidthReject::Observation(reason) => (*reason).to_string(),
            WidthReject::ArrowWrite => "arrow-write".to_string(),
            WidthReject::NoProducers => "no-producer-ranges".to_string(),
            WidthReject::MissingProducer(generation) => {
                format!("missing-producer/g{generation}")
            }
            WidthReject::UnboundedProducer(generation) => {
                format!("unbounded-producer/g{generation}")
            }
            WidthReject::UnknownRecord(generation) => {
                format!("unknown-range-record/g{generation}")
            }
            WidthReject::Defeated { generation, term } => {
                format!("defeated-producer/g{generation}:{term}")
            }
            WidthReject::StaleRevision => "revision-mismatch".to_string(),
            WidthReject::FactNotProven(fact) => format!("fact-not-proven/{fact}"),
        }
    }
}

/// A proven width for one private scalar slot, with the exact producer facts
/// consumed to license it.
#[derive(Debug, Clone)]
pub(crate) struct SlotWidthPlan {
    pub(crate) width: SlotWidth,
    pub(crate) facts: BTreeSet<FactId>,
    pub(crate) statement: NodeId,
}

#[derive(Debug, Clone)]
struct LetDecl {
    statement: NodeId,
    declared_ty: Option<Type>,
    init_ty: Option<Type>,
    modified: bool,
}

/// One scan of a callable's HIR body: local `let` declarations, other binding
/// names that could shadow them, and every construct that makes a slot's
/// storage observable.
#[derive(Debug, Clone, Default)]
pub(crate) struct BodyScan {
    lets: HashMap<String, Vec<LetDecl>>,
    other_bindings: HashSet<String>,
    observed: HashMap<String, &'static str>,
    arrow_written: HashSet<String>,
    opaque: bool,
}

impl BodyScan {
    pub(crate) fn new(body: &[HirStmt], params: &[(String, Type)]) -> Self {
        let mut scan = Self::default();
        for (name, _) in params {
            scan.other_bindings.insert(name.clone());
        }
        scan.decls_stmts(body);
        crate::hir::expr_walk::walk_stmts(body, &mut |expr| scan.observe_expr(expr));
        scan
    }

    fn decls_stmts(&mut self, stmts: &[HirStmt]) {
        for stmt in stmts {
            self.decls_stmt(stmt);
        }
    }

    fn decls_stmt(&mut self, stmt: &HirStmt) {
        match &stmt.kind {
            HirStmtKind::Let {
                name,
                names,
                ty,
                expr,
                modifiers,
                ..
            } => {
                if names.len() > 1 {
                    for bound in names {
                        self.other_bindings.insert(bound.clone());
                    }
                } else {
                    self.lets.entry(name.clone()).or_default().push(LetDecl {
                        statement: stmt.id,
                        declared_ty: ty.clone(),
                        init_ty: expr.as_ref().and_then(|e| e.ty.clone()),
                        modified: !modifiers.is_empty(),
                    });
                }
                if let Some(expr) = expr {
                    self.decls_expr(expr);
                }
            }
            HirStmtKind::Assign(lhs, rhs) | HirStmtKind::Open(lhs, rhs) => {
                self.decls_expr(lhs);
                self.decls_expr(rhs);
            }
            HirStmtKind::ArrowAssign { target, value, .. } => {
                if let Some(target) = target {
                    if let HirExprKind::Identifier(name) = &target.kind {
                        self.arrow_written.insert(name.clone());
                    }
                    self.decls_expr(target);
                }
                self.decls_expr(value);
            }
            HirStmtKind::Guarded(cond, body) => {
                self.decls_expr(cond);
                self.decls_stmts(body);
            }
            HirStmtKind::Block(body)
            | HirStmtKind::SyncBlock(body)
            | HirStmtKind::Defer(body)
            | HirStmtKind::Mutex(body) => self.decls_stmts(body),
            HirStmtKind::Foreach {
                item, list, body, ..
            } => {
                self.other_bindings.insert(item.clone());
                self.decls_expr(list);
                self.decls_stmts(body);
            }
            HirStmtKind::Match { expr, arms } => {
                self.decls_expr(expr);
                for arm in arms {
                    for pattern in &arm.patterns {
                        self.pattern_bindings(pattern);
                    }
                    self.decls_stmts(&arm.body);
                }
            }
            HirStmtKind::Term(Some(expr))
            | HirStmtKind::EndProgram(Some(expr))
            | HirStmtKind::Rollback(Some(expr))
            | HirStmtKind::Tail(expr)
            | HirStmtKind::Check(expr)
            | HirStmtKind::Expression(expr)
            | HirStmtKind::Gate(expr)
            | HirStmtKind::Wait(expr) => self.decls_expr(expr),
            HirStmtKind::LetInsert { name, expr, .. }
            | HirStmtKind::TempTransfer { name, expr, .. } => {
                self.other_bindings.insert(name.clone());
                self.decls_expr(expr);
            }
            HirStmtKind::ReleaseOwned { name, .. } => {
                self.other_bindings.insert(name.clone());
            }
            HirStmtKind::TrgBinding { instance, .. } => self.decls_expr(instance),
            HirStmtKind::InlineDefn(_) | HirStmtKind::InlineAsm { .. } | HirStmtKind::Other(_) => {
                self.opaque = true;
            }
            _ => {}
        }
    }

    fn decls_expr(&mut self, expr: &HirExpr) {
        match &expr.kind {
            HirExprKind::Block(body) => self.decls_stmts(body),
            HirExprKind::Lambda { params, body } => {
                for param in params {
                    self.other_bindings.insert(param.clone());
                }
                self.decls_expr(body);
            }
            HirExprKind::Match { scrutinee, arms } => {
                self.decls_expr(scrutinee);
                for arm in arms {
                    self.pattern_bindings(&arm.pattern);
                    if let Some(guard) = &arm.guard {
                        self.decls_expr(guard);
                    }
                    self.decls_expr(&arm.body);
                }
            }
            HirExprKind::If {
                condition,
                then_branch,
                else_branch,
            } => {
                self.decls_expr(condition);
                self.decls_expr(then_branch);
                if let Some(else_branch) = else_branch {
                    self.decls_expr(else_branch);
                }
            }
            HirExprKind::Call { args, .. }
            | HirExprKind::Tuple(args)
            | HirExprKind::List(args)
            | HirExprKind::Spawn { args, .. } => {
                for arg in args {
                    self.decls_expr(arg);
                }
            }
            HirExprKind::MethodCall { receiver, args, .. } => {
                self.decls_expr(receiver);
                for arg in args {
                    self.decls_expr(arg);
                }
            }
            HirExprKind::PluginIntercept { args, receiver, .. } => {
                for arg in args {
                    self.decls_expr(arg);
                }
                if let Some(receiver) = receiver {
                    self.decls_expr(receiver);
                }
            }
            HirExprKind::Binary { left, right, .. } => {
                self.decls_expr(left);
                self.decls_expr(right);
            }
            HirExprKind::Unary { inner, .. }
            | HirExprKind::Cast { inner, .. }
            | HirExprKind::Field {
                receiver: inner, ..
            }
            | HirExprKind::Reflect {
                receiver: inner, ..
            }
            | HirExprKind::IsType { inner, .. }
            | HirExprKind::Deref(inner)
            | HirExprKind::AddrOf(inner)
            | HirExprKind::Consume(inner)
            | HirExprKind::Await(inner) => self.decls_expr(inner),
            HirExprKind::Index(a, b) | HirExprKind::Within(a, b) => {
                self.decls_expr(a);
                self.decls_expr(b);
            }
            HirExprKind::Slice {
                array,
                start,
                end,
                stride,
            } => {
                self.decls_expr(array);
                for part in [start, end, stride].into_iter().flatten() {
                    self.decls_expr(part);
                }
            }
            HirExprKind::Range { start, end, .. } => {
                self.decls_expr(start);
                self.decls_expr(end);
            }
            HirExprKind::StructLiteral { fields, specs, .. } => {
                for (_, value) in fields.iter().chain(specs) {
                    self.decls_expr(value);
                }
            }
            HirExprKind::Other(_) => self.opaque = true,
            _ => {}
        }
    }

    fn pattern_bindings(&mut self, pattern: &HirPattern) {
        match &pattern.kind {
            HirPatternKind::Binding(name) | HirPatternKind::TypedBinding(name, _) => {
                self.other_bindings.insert(name.clone());
            }
            HirPatternKind::EnumVariant(_, inner)
            | HirPatternKind::Tuple(inner)
            | HirPatternKind::Multi(inner) => {
                for pattern in inner {
                    self.pattern_bindings(pattern);
                }
            }
            HirPatternKind::Range(a, b) | HirPatternKind::RangeInclusive(a, b) => {
                self.decls_expr(a);
                self.decls_expr(b);
            }
            HirPatternKind::Wildcard | HirPatternKind::Literal(_) => {}
        }
    }

    fn observe_expr(&mut self, expr: &HirExpr) {
        match &expr.kind {
            HirExprKind::Other(_) => self.opaque = true,
            HirExprKind::AddrOf(inner) => {
                let mut roots = Vec::new();
                lvalue_roots(inner, &mut roots);
                self.mark_observed(&roots, "address-observation");
            }
            HirExprKind::Reflect { receiver, name, .. } if name == "StorageClass" => {
                let mut names = Vec::new();
                collect_identifiers(receiver, &mut names);
                self.mark_observed(&names, "storage-class-pin");
            }
            HirExprKind::Call { callee, args, .. } if raw_memory_intrinsic(callee) => {
                let mut names = Vec::new();
                for arg in args {
                    collect_identifiers(arg, &mut names);
                }
                self.mark_observed(&names, "raw-memory-observation");
            }
            HirExprKind::PluginIntercept { args, receiver, .. } => {
                // A macro can substitute an expression argument into an
                // address-taking position after HIR lowering; treat any
                // identifier argument as an observation.
                let mut names = Vec::new();
                for arg in args {
                    collect_identifiers(arg, &mut names);
                }
                if let Some(receiver) = receiver {
                    collect_identifiers(receiver, &mut names);
                }
                self.mark_observed(&names, "plugin-argument");
            }
            _ => {}
        }
    }

    fn mark_observed(&mut self, names: &[String], reason: &'static str) {
        for name in names {
            self.observed.entry(name.clone()).or_insert(reason);
        }
    }
}

fn raw_memory_intrinsic(callee: &str) -> bool {
    matches!(
        callee,
        "Load#"
            | "Store#"
            | "Fill#"
            | "VolatileLoad#"
            | "VolatileStore#"
            | "AtomicLoad#"
            | "AtomicLoadN#"
            | "AtomicStore#"
            | "AtomicStoreN#"
            | "AtomicCas#"
            | "AtomicXchg#"
            | "AtomicAdd#"
            | "AtomicSub#"
            | "AtomicOr#"
            | "AtomicAnd#"
            | "AtomicXor#"
            | "Copy#"
            | "MemMove#"
            | "MemCmp#"
    )
}

fn lvalue_roots(expr: &HirExpr, out: &mut Vec<String>) {
    match &expr.kind {
        HirExprKind::Identifier(name) => out.push(name.clone()),
        HirExprKind::Field {
            receiver: inner, ..
        }
        | HirExprKind::Cast { inner, .. } => lvalue_roots(inner, out),
        HirExprKind::Index(base, _) => lvalue_roots(base, out),
        HirExprKind::Slice { array, .. } => lvalue_roots(array, out),
        HirExprKind::Deref(_) => {}
        _ => collect_identifiers(expr, out),
    }
}

fn collect_identifiers(expr: &HirExpr, out: &mut Vec<String>) {
    crate::hir::expr_walk::walk_expr_pub(expr, &mut |node| {
        if let HirExprKind::Identifier(name) = &node.kind {
            out.push(name.clone());
        }
    });
}

/// Smallest signed slot width (strictly below `original_bits`) that covers
/// the inclusive interval. `None` means the hull is wider than any narrower
/// signed width.
pub(crate) fn narrow_width_for_hull(
    lower: i64,
    upper: i64,
    original_bits: u32,
) -> Option<SlotWidth> {
    if lower > upper {
        return None;
    }
    let lower = i128::from(lower);
    let upper = i128::from(upper);
    let candidates = [
        (
            8u32,
            SlotWidth::I8,
            i128::from(i8::MIN),
            i128::from(i8::MAX),
        ),
        (
            16u32,
            SlotWidth::I16,
            i128::from(i16::MIN),
            i128::from(i16::MAX),
        ),
        (
            32u32,
            SlotWidth::I32,
            i128::from(i32::MIN),
            i128::from(i32::MAX),
        ),
    ];
    candidates
        .into_iter()
        .find(|(bits, _, lo, hi)| *bits < original_bits && lower >= *lo && upper <= *hi)
        .map(|(_, width, _, _)| width)
}

/// Prove a width from the union of every producer generation of one `let`
/// binding. Allocated generations are sequential from zero, and a missing
/// record means the producer's range was unknown. Acyclic `BranchJoin`
/// generations introduce no value of their own (their incoming values are
/// earlier producer generations), so they are skipped; every other defeated,
/// unknown, or unbounded record fails closed.
pub(crate) fn plan_generation_union(
    layer: &HirFactLayer,
    statement: NodeId,
    original_bits: u32,
) -> Result<SlotWidthPlan, WidthReject> {
    let key = HirValueKey::Let {
        statement,
        binding: 0,
    };
    let Some(latest) = layer.value_versions.latest.get(&key).copied() else {
        return Err(WidthReject::NoProducers);
    };
    let mut hull: Option<crate::hir::range::Interval> = None;
    let mut facts = BTreeSet::new();
    for generation in 0..=latest {
        let fact_key = FactKey::Range {
            value: ValueVersion {
                value: key.clone(),
                generation,
            },
        };
        let Some(record) = layer.ranges.get(&fact_key) else {
            return Err(WidthReject::MissingProducer(generation));
        };
        match &record.status {
            FactStatus::Proven(range) => {
                if range.interval.is_empty() || !range.interval.is_fully_bounded() {
                    return Err(WidthReject::UnboundedProducer(generation));
                }
                hull = Some(match hull {
                    Some(current) => current.hull(&range.interval),
                    None => range.interval,
                });
                facts.insert(record.id.clone());
            }
            FactStatus::Defeated(terms) if is_branch_join_only(terms, &key) => {}
            FactStatus::Defeated(terms) => {
                return Err(WidthReject::Defeated {
                    generation,
                    term: terms
                        .iter()
                        .map(ToString::to_string)
                        .collect::<Vec<_>>()
                        .join(","),
                });
            }
            FactStatus::Unknown => return Err(WidthReject::UnknownRecord(generation)),
        }
    }
    let Some(hull) = hull else {
        return Err(WidthReject::NoProducers);
    };
    let (Some(lower), Some(upper)) = (hull.lower, hull.upper) else {
        return Err(WidthReject::NoProducers);
    };
    let width =
        narrow_width_for_hull(lower, upper, original_bits).ok_or(WidthReject::NoNarrowerWidth)?;
    Ok(SlotWidthPlan {
        width,
        facts,
        statement,
    })
}

fn is_branch_join_only(terms: &BTreeSet<crate::hir::DefeatTerm>, key: &HirValueKey) -> bool {
    terms.len() == 1
        && terms
            .iter()
            .next()
            .is_some_and(|term| matches!(term, crate::hir::DefeatTerm::BranchJoin(k) if k == key))
}

fn width_census_key(name: &str, statement: NodeId) -> String {
    format!("slot.{name}#{}", statement.0)
}

impl LlvmBackend {
    /// Check one predeclared reassigned local for private-width narrowing.
    /// Returns `Some(width)` only after every linked producer fact has been
    /// verified and recorded through the revision-bound consumer registry.
    pub(crate) fn private_slot_width(
        &mut self,
        name: &str,
        ast_ty: Option<&Type>,
        scan: &BodyScan,
    ) -> Option<SlotWidth> {
        let decl = match scan.lets.get(name) {
            None => return None,
            Some(decls) if decls.len() > 1 => {
                self.record_width_reject(name, NodeId(0), &WidthReject::AmbiguousBinding);
                return None;
            }
            Some(decls) => decls[0].clone(),
        };
        let effective_ty = ast_ty
            .cloned()
            .or_else(|| decl.declared_ty.clone())
            .or_else(|| decl.init_ty.clone())?;
        let default_word = format!("i{}", self.ctx.int_bits);
        if !self.is_protocol_member(&effective_ty, "Int")
            || self.is_protocol_member(&effective_ty, "UInt")
            || self.llvm_type(&effective_ty) != default_word
        {
            return None;
        }
        // `declare_reassigned_slot` uses the boxed-word convention for an
        // unannotated slot; compare against that exact legacy shape so the
        // candidate fails closed when the target word differs (wasm32).
        let original_slot_ty = ast_ty
            .map(|ty| self.value_slot_llvm_type(ty))
            .unwrap_or_else(|| crate::backend::llvm::context::BOXED_WORD.to_string());
        if original_slot_ty != default_word {
            // An unannotated local on wasm currently gets an i64 slot while
            // its declared width is i32; leave that pre-existing shape alone.
            return None;
        }
        if let Some(reject) = self.private_slot_reject(name, &decl, scan) {
            self.record_width_reject(name, decl.statement, &reject);
            return None;
        }
        match plan_generation_union(
            &self.hir_fact_layer,
            decl.statement,
            self.ctx.int_bits as u32,
        ) {
            Ok(plan) => {
                if self.consume_width_facts(name, &plan) {
                    Some(plan.width)
                } else {
                    None
                }
            }
            Err(reject) => {
                self.record_width_reject(name, decl.statement, &reject);
                None
            }
        }
    }

    fn private_slot_reject(
        &self,
        name: &str,
        decl: &LetDecl,
        scan: &BodyScan,
    ) -> Option<WidthReject> {
        if scan.opaque {
            return Some(WidthReject::OpaqueBody);
        }
        if scan.other_bindings.contains(name) {
            return Some(WidthReject::BindingCollision);
        }
        if decl.modified || self.volatile_let_statements.contains(&decl.statement) {
            return Some(WidthReject::Modifier);
        }
        if let Some(reason) = scan.observed.get(name) {
            return Some(WidthReject::Observation(reason));
        }
        if scan.arrow_written.contains(name) {
            return Some(WidthReject::ArrowWrite);
        }
        None
    }

    fn record_width_reject(&self, name: &str, statement: NodeId, reject: &WidthReject) {
        if !reject.records_deficit() {
            return;
        }
        let key = width_census_key(name, statement);
        record_missing_fact(
            SiteKind::ScalarWidth,
            OBLIGATION,
            ORIGIN,
            &key,
            &reject.reason(),
        );
    }

    fn consume_width_facts(&mut self, name: &str, plan: &SlotWidthPlan) -> bool {
        if self.hir_consumer_registry.revision != self.hir_fact_layer.revision() {
            self.record_width_reject(name, plan.statement, &WidthReject::StaleRevision);
            return false;
        }
        for fact in &plan.facts {
            if !generation_fact_is_proven(&self.hir_fact_layer, fact) {
                self.record_width_reject(
                    name,
                    plan.statement,
                    &WidthReject::FactNotProven(fact.to_string()),
                );
                return false;
            }
        }
        let consumer = ConsumerId::new(CONSUMER_ID);
        let key = width_census_key(name, plan.statement);
        for fact in &plan.facts {
            match self.hir_fact_layer.consume_generation_scoped(
                &mut self.hir_consumer_registry,
                &consumer,
                fact,
                OBLIGATION,
            ) {
                ConsumeOutcome::Consumed => {
                    record_consumed(
                        SiteKind::ScalarWidth,
                        OBLIGATION,
                        ORIGIN,
                        &key,
                        &fact.to_string(),
                        CONSUMER_ID,
                    );
                }
                _ => {
                    record_missing_fact(
                        SiteKind::ScalarWidth,
                        OBLIGATION,
                        ORIGIN,
                        &key,
                        "stale/defeated/unregistered fact",
                    );
                    return false;
                }
            }
        }
        true
    }

    /// Convert a value to the signed width of a narrowed slot (truncating when
    /// the producer is wider, sign-extending when it is narrower).
    pub(crate) fn convert_signed_int_for_slot(
        &mut self,
        out: &mut String,
        indent: &str,
        val: &TypedRegister,
        slot_ty: &str,
    ) -> String {
        let from = self.emitted_operand_width(out, val);
        let bits = |ty: &str| -> Option<u32> { ty.strip_prefix('i')?.parse().ok() };
        let (Some(from_bits), Some(to_bits)) = (bits(&from), bits(slot_ty)) else {
            return val.name.clone();
        };
        if from_bits == to_bits {
            return val.name.clone();
        }
        let op = if from_bits < to_bits { "sext" } else { "trunc" };
        let converted = self.fun.gen_reg();
        std::fmt::Write::write_fmt(
            out,
            format_args!(
                "{indent}{converted} = {op} {from} {} to {slot_ty}\n",
                val.name
            ),
        )
        .ok();
        self.fun
            .record_value_width(converted.clone(), slot_ty.to_string());
        converted
    }

    /// Load a narrowed slot and sign-extend it back to the declared width.
    pub(crate) fn load_narrow_slot(
        &mut self,
        out: &mut String,
        indent: &str,
        slot: &str,
        narrow: &str,
        target: &str,
    ) -> String {
        let raw = self.fun.gen_reg();
        std::fmt::Write::write_fmt(
            out,
            format_args!("{indent}{raw} = load {narrow}, ptr {slot}, align 8\n"),
        )
        .ok();
        if narrow == target {
            self.fun.record_value_width(raw.clone(), target.to_string());
            return raw;
        }
        let wide = self.fun.gen_reg();
        std::fmt::Write::write_fmt(
            out,
            format_args!("{indent}{wide} = sext {narrow} {raw} to {target}\n"),
        )
        .ok();
        self.fun
            .record_value_width(wide.clone(), target.to_string());
        wide
    }
}

fn generation_fact_is_proven(layer: &HirFactLayer, id: &FactId) -> bool {
    if id.revision != layer.revision || !matches!(id.key, FactKey::Range { .. }) {
        return false;
    }
    layer
        .ranges
        .get(&id.key)
        .is_some_and(|record| matches!(record.status, FactStatus::Proven(_)))
}
