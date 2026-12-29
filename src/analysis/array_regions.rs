//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//
//! Affine state-array access regions for the concurrency and thread gates.
//!
//! 2026-12-18 (#275): the thread gate used to track state arrays by root name
//! only. That forced `briev-infer` to split one output array into per-worker
//! arrays and gather the pieces back. A node writing `arr[w * R + r]` for
//! `r in 0..R` carries enough structure to prove its range disjoint from a
//! peer's range without relying on a benchmark-specific shape.
//!
//! This pass derives finite arithmetic progressions `(root, base, stride,
//! extent)` for every global state access. It records an `Unknown` region
//! whenever an index cannot be proven affine over compile-time loop bounds,
//! and marks the whole callable incomplete when a construct is outside the
//! admitted fragment (calls through unknown methods, inline asm, recursion
//! past the depth cap, ...). The gates consume regions only when both
//! summaries are complete; otherwise they keep the existing name-granular
//! conservative fallback. Disjointness is therefore a proof, never a guess.
//!
//! The pass is context-sensitive: typed pointer/slice arguments are bound to
//! the caller's root + affine offset, and callee loops are bounded in the
//! caller's symbol space. That lets one decoder function write four disjoint
//! regions of one array when its callers pass four offsets, while a genuinely
//! overlapping call still collides.

use super::pointer_safety::PreparedBody;
use crate::analysis::gemm_shape::folded_const_map;
use crate::analysis::resource_effects::{
    AccessOverlap, AccessRegion, declarations::Declarations, global_bindings,
    heap_allocation_call as heap_allocation, pointer_like_type,
};
use crate::ast::{BinaryOpKind, TopLevel, Type, UnaryOpKind};
use crate::hir::{
    HirCallable, HirValueKey as Key,
    expr::{HirExpr, HirExprKind as E, HirLiteral as L},
    ids::DefId,
    pattern::{HirPattern, HirPatternKind as P},
    stmt::{HirStmt, HirStmtKind as S},
    walk,
};
use std::collections::{BTreeMap, BTreeSet};

/// Maximum inlined call depth before a cycle/pathological chain is treated as
/// an unmodelled effect (and therefore falls back to name-level checking).
const MAX_CALL_DEPTH: usize = 32;

/// The gate-visible region summary for one callable.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct RegionEffects {
    pub writes: BTreeSet<AccessRegion>,
    pub reads: BTreeSet<AccessRegion>,
    pub complete: bool,
}

/// Result of the whole-program region pass. `constants` and `global_types`
/// are retained so the thread gate can derive read regions for guards with
/// the same evaluator as body writes.
#[derive(Debug, Clone, Default)]
pub(crate) struct RegionAnalysis {
    pub by_callable: BTreeMap<String, RegionEffects>,
    pub constants: BTreeMap<String, i64>,
    pub global_types: BTreeMap<String, Option<Type>>,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Symbol {
    Param(usize),
    Loop(u32),
}

/// An affine expression over formal parameters and active loop binders.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Affine {
    constant: i128,
    terms: BTreeMap<Symbol, i128>,
}

impl Affine {
    fn constant(value: i128) -> Self {
        Self {
            constant: value,
            terms: BTreeMap::new(),
        }
    }

    fn param(index: usize) -> Self {
        let mut terms = BTreeMap::new();
        terms.insert(Symbol::Param(index), 1);
        Self { constant: 0, terms }
    }

    fn loop_var(id: u32) -> Self {
        let mut terms = BTreeMap::new();
        terms.insert(Symbol::Loop(id), 1);
        Self { constant: 0, terms }
    }

    fn as_constant(&self) -> Option<i128> {
        self.terms.is_empty().then_some(self.constant)
    }

    fn add(&self, other: &Self) -> Option<Self> {
        let mut terms = self.terms.clone();
        for (symbol, coefficient) in &other.terms {
            let next = terms
                .get(symbol)
                .copied()
                .unwrap_or(0)
                .checked_add(*coefficient)?;
            if next == 0 {
                terms.remove(symbol);
            } else {
                terms.insert(symbol.clone(), next);
            }
        }
        Some(Self {
            constant: self.constant.checked_add(other.constant)?,
            terms,
        })
    }

    fn sub(&self, other: &Self) -> Option<Self> {
        self.add(&other.scale(-1)?)
    }

    fn scale(&self, factor: i128) -> Option<Self> {
        let mut terms = BTreeMap::new();
        for (symbol, coefficient) in &self.terms {
            let next = coefficient.checked_mul(factor)?;
            if next != 0 {
                terms.insert(symbol.clone(), next);
            }
        }
        Some(Self {
            constant: self.constant.checked_mul(factor)?,
            terms,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Value {
    PrivateArray,
    Affine(Affine),
    Opaque,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Root {
    Global(String),
    Param(usize),
    Local,
    Heap,
    Opaque,
}

/// A pointer/slice/array place. `element` is true when the place denotes one
/// element (the result of an index or dereference), so a known affine offset
/// becomes a finite range instead of a whole-root access.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Place {
    root: Root,
    offset: Option<Affine>,
    element: bool,
}

impl Place {
    fn local() -> Self {
        Self {
            root: Root::Local,
            offset: None,
            element: false,
        }
    }

    fn opaque() -> Self {
        Self {
            root: Root::Opaque,
            offset: None,
            element: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct LoopDomain {
    lo: Affine,
    hi: Affine,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
struct WalkState {
    locals: BTreeMap<String, Key>,
    values: BTreeMap<String, Value>,
    pointers: BTreeMap<String, Place>,
    loops: BTreeMap<u32, LoopDomain>,
}

#[derive(Debug, Default)]
struct RegionSink {
    writes: BTreeSet<AccessRegion>,
    reads: BTreeSet<AccessRegion>,
    complete: bool,
}

// The limit caps retained analysis state. Exhausting it preserves precision
// by walking new contexts normally.
const MAX_RETAINED_CALL_CONTEXTS: usize = 4096;

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
struct CallContext {
    stack: Vec<String>,
    callee: String,
    inputs: WalkState,
}

#[derive(Debug)]
struct RunState {
    next_loop: u32,
    call_stack: Vec<String>,
    sink: RegionSink,
    depth: usize,
    guard_only: bool,
    visited_calls: BTreeSet<CallContext>,
    repeated_calls: usize,
}

impl RunState {
    fn new(root: Option<&str>, complete: bool) -> Self {
        Self {
            next_loop: 0,
            call_stack: root.map(str::to_string).into_iter().collect(),
            sink: RegionSink {
                complete,
                ..RegionSink::default()
            },
            depth: 0,
            guard_only: false,
            visited_calls: BTreeSet::new(),
            repeated_calls: 0,
        }
    }

    fn already_walked(&mut self, callee: &str, inputs: &WalkState) -> bool {
        let key = CallContext {
            stack: self.call_stack.clone(),
            callee: callee.to_owned(),
            inputs: inputs.clone(),
        };
        if self.visited_calls.contains(&key) {
            self.repeated_calls += 1;
            return true;
        }
        if self.visited_calls.len() < MAX_RETAINED_CALL_CONTEXTS {
            self.visited_calls.insert(key);
        }
        false
    }
}

#[derive(Clone, Copy)]
struct Analyzer<'a> {
    callables: &'a BTreeMap<String, &'a PreparedBody>,
    current: Option<&'a PreparedBody>,
    ambiguous: &'a BTreeSet<&'a str>,
    consts: &'a BTreeMap<String, i64>,
    globals: &'a BTreeMap<String, Option<Type>>,
}

/// Analyze every callable in the program. Deterministic by construction:
/// callables, symbols, loop ids and region sets are all ordered.
pub(super) fn analyze(
    items: &[TopLevel],
    declarations: &Declarations,
    bodies: &BTreeMap<DefId, PreparedBody>,
) -> RegionAnalysis {
    let global_types: BTreeMap<String, Option<Type>> = global_bindings(items)
        .into_iter()
        .map(|(name, ty)| (name.to_string(), ty.cloned()))
        .collect();
    let constants: BTreeMap<String, i64> = folded_const_map(items).into_iter().collect();
    // 2026-12-29: the public map still unions duplicate names. A
    // declaration-specific proof cannot certify the union or its callers.
    let mut callables = BTreeMap::new();
    let mut ambiguous = BTreeSet::new();
    for info in declarations.entries.iter().filter(|d| !d.member) {
        let name = info.name;
        if callables
            .insert(name.to_owned(), &bodies[&info.id])
            .is_some()
        {
            ambiguous.insert(name);
        }
    }
    let analyzer = Analyzer {
        current: None,
        ambiguous: &ambiguous,
        callables: &callables,
        consts: &constants,
        globals: &global_types,
    };
    let mut by_callable = BTreeMap::new();
    let profile = std::env::var_os("BRIEV_ARRAY_REGION_COUNTS").is_some();
    for (name, callable) in &callables {
        if ambiguous.contains(name.as_str()) {
            continue;
        }
        let run = analyzer.root(callable);
        if profile && !run.visited_calls.is_empty() {
            eprintln!(
                "array regions {name}: retained={} repeated={}",
                run.visited_calls.len(),
                run.repeated_calls,
            );
        }
        by_callable.insert(
            name.clone(),
            RegionEffects {
                writes: run.sink.writes,
                reads: run.sink.reads,
                complete: run.sink.complete,
            },
        );
    }
    RegionAnalysis {
        by_callable,
        constants,
        global_types,
    }
}

/// Read regions of a guard/contract expression, or `None` when the expression
/// is outside the admitted fragment (the caller then keeps its old
/// name-granular guard check).
pub(crate) fn read_regions_of_expr(
    expr: &crate::ast::Expr,
    constants: &BTreeMap<String, i64>,
    global_types: &BTreeMap<String, Option<Type>>,
) -> Option<Vec<AccessRegion>> {
    let empty_callables = BTreeMap::new();
    let analyzer = Analyzer {
        current: None,
        ambiguous: &BTreeSet::new(),
        callables: &empty_callables,
        consts: constants,
        globals: global_types,
    };
    let mut state = WalkState::default();
    let mut run = RunState::new(None, true);
    run.guard_only = true;
    analyzer.visit_expr(
        &crate::hir::lower::lower_standalone_expr(expr),
        &mut state,
        &mut run,
    );
    run.sink
        .complete
        .then(|| run.sink.reads.into_iter().collect())
}

impl<'a> Analyzer<'a> {
    fn root(&self, body: &'a PreparedBody) -> RunState {
        let callable = &body.callable;
        let mut state = self.initial_state(callable);
        let mut run = RunState::new(Some(&callable.name), callable.params.is_empty());
        self.visit_callable(body, &mut state, &mut run);
        run
    }

    fn visit_callable(&self, body: &'a PreparedBody, state: &mut WalkState, run: &mut RunState) {
        let analyzer = Self {
            current: Some(body),
            ..*self
        };
        analyzer.visit_stmts(&body.callable.body.statements, state, run);
    }

    fn initial_state(&self, callable: &HirCallable) -> WalkState {
        let mut state = WalkState::default();
        for (index, param) in callable.params.iter().enumerate() {
            let (name, ty) = (&param.name, &param.ty);
            state.locals.insert(
                name.clone(),
                crate::hir::fact_layer::body_parameter(callable, index),
            );
            if pointer_like_type(ty) {
                let root = Root::Param(index);
                state.pointers.insert(
                    name.clone(),
                    Place {
                        root,
                        offset: Some(Affine::constant(0)),
                        element: false,
                    },
                );
            } else {
                state
                    .values
                    .insert(name.clone(), Value::Affine(Affine::param(index)));
            }
        }
        state
    }

    fn is_global(&self, name: &str) -> bool {
        self.globals.contains_key(name)
    }

    fn is_array_root(&self, name: &str) -> bool {
        self.globals
            .get(name)
            .and_then(|ty| ty.as_ref())
            .is_some_and(|ty| matches!(ty, Type::Vector(_, _)))
    }

    fn is_single_dim_array(&self, name: &str) -> bool {
        self.globals
            .get(name)
            .and_then(|ty| ty.as_ref())
            .is_some_and(|ty| matches!(ty, Type::Vector(_, dims) if dims.len() == 1))
    }

    fn record_place(&self, place: &Place, write: bool, state: &WalkState, run: &mut RunState) {
        let Root::Global(name) = &place.root else {
            // 2026-12-29: one known access cannot cover another access
            // lost at a join. Use whole-name effects until all roots resolve.
            if matches!(place.root, Root::Opaque) {
                run.sink.complete = false;
            }
            return;
        };
        let region = self.place_region(name, place, state);
        let Some(region) = region else {
            return;
        };
        if write {
            run.sink.writes.insert(region);
        } else {
            run.sink.reads.insert(region);
        }
    }

    fn place_region(&self, name: &str, place: &Place, state: &WalkState) -> Option<AccessRegion> {
        if !self.is_array_root(name) {
            return Some(AccessRegion::Whole(name.to_string()));
        }
        if !self.is_single_dim_array(name) {
            return Some(AccessRegion::Unknown(name.to_string()));
        }
        if !place.element {
            return Some(AccessRegion::Whole(name.to_string()));
        }
        let Some(offset) = &place.offset else {
            return Some(AccessRegion::Unknown(name.to_string()));
        };
        match collapse(offset, &state.loops) {
            Collapse::Empty => None,
            Collapse::Unknown => Some(AccessRegion::Unknown(name.to_string())),
            Collapse::Range {
                base,
                stride,
                extent,
            } => Some(AccessRegion::Range {
                root: name.to_string(),
                base,
                stride,
                extent,
            }),
        }
    }

    fn visit_stmts(&self, stmts: &[HirStmt], state: &mut WalkState, run: &mut RunState) {
        for stmt in stmts {
            self.visit_stmt(stmt, state, run);
        }
    }

    fn bind_let(&self, stmt: &HirStmt, state: &mut WalkState, run: &mut RunState) {
        let S::Let {
            name,
            names,
            ty,
            expr,
            ..
        } = &stmt.kind
        else {
            return;
        };
        if let Some(expr) = expr {
            self.visit_expr(expr, state, run);
        }
        let bound_names = if names.is_empty() {
            std::slice::from_ref(name)
        } else {
            names.as_slice()
        };
        for (binding, bound) in bound_names.iter().enumerate() {
            state.locals.insert(
                bound.clone(),
                Key::Let {
                    statement: stmt.id,
                    binding: binding as u32,
                },
            );
        }
        let place = expr
            .as_ref()
            .and_then(|e| self.pointer_expr_place(e, state))
            .or_else(|| {
                ty.as_ref()
                    .is_some_and(pointer_like_type)
                    .then(Place::opaque)
            });
        if let Some(place) = place {
            state.pointers.insert(name.clone(), place);
            state.values.remove(name);
            return;
        }
        if names.len() > 1 {
            for bound in names {
                state.values.insert(bound.clone(), Value::Opaque);
                state.pointers.remove(bound);
            }
            return;
        }
        let value = match expr.as_ref() {
            None if matches!(ty, Some(Type::Vector(..))) => Value::PrivateArray,
            Some(e) => self
                .eval_affine(e, state)
                .map_or(Value::Opaque, Value::Affine),
            None => Value::Opaque,
        };
        state.values.insert(name.clone(), value);
        state.pointers.remove(name);
    }

    fn visit_stmt(&self, stmt: &HirStmt, state: &mut WalkState, run: &mut RunState) {
        match &stmt.kind {
            S::Let { .. } => self.bind_let(stmt, state, run),
            S::Assign(lhs, rhs) => {
                self.visit_expr(rhs, state, run);
                self.visit_assignment(lhs, state, run);
            }
            S::ArrowAssign { target, value, .. } => {
                self.visit_expr(value, state, run);
                if let Some(target) = target {
                    self.visit_assignment(target, state, run);
                }
            }
            S::Term(expr) | S::EndProgram(expr) | S::Rollback(expr) => {
                if let Some(expr) = expr {
                    self.visit_expr(expr, state, run);
                }
            }
            S::Tail(expr)
            | S::Check(expr)
            | S::Gate(expr)
            | S::Wait(expr)
            | S::Expression(expr) => self.visit_expr(expr, state, run),
            S::Guarded(cond, body) => {
                self.visit_expr(cond, state, run);
                self.visit_scoped_body(body, state, run);
            }
            S::Block(body) | S::SyncBlock(body) | S::Defer(body) | S::Mutex(body) => {
                self.visit_scoped_body(body, state, run)
            }
            S::Foreach { .. } => self.visit_foreach(stmt, state, run),
            S::TrgBinding { instance, .. } => self.visit_expr(instance, state, run),
            S::Match { expr, arms } => {
                self.visit_expr(expr, state, run);
                for arm in arms {
                    let mut inner = state.clone();
                    for pattern in &arm.patterns {
                        self.bind_pattern(pattern, &mut inner);
                    }
                    self.visit_stmts(&arm.body, &mut inner, run);
                    self.invalidate_assigned(&arm.body, state);
                }
            }
            S::Open(left, right) => {
                self.visit_expr(left, state, run);
                self.visit_expr(right, state, run);
            }
            S::InlineDefn(_)
            | S::Other(_)
            | S::ReleaseOwned { .. }
            | S::TempTransfer { .. }
            | S::LetInsert { .. } => run.sink.complete = false,
            S::InlineAsm { .. } => run.sink.complete = false,
            S::Break
            | S::Trap
            | S::Halt
            | S::Yield
            | S::MetadataAssignment(_, _)
            | S::FreeHint(_)
            | S::KeepHint(_) => {}
        }
    }

    fn visit_scoped_body(&self, body: &[HirStmt], state: &mut WalkState, run: &mut RunState) {
        let mut inner = state.clone();
        self.visit_stmts(body, &mut inner, run);
        self.invalidate_assigned(body, state);
    }

    fn visit_foreach(&self, stmt: &HirStmt, state: &mut WalkState, run: &mut RunState) {
        let S::Foreach {
            item, list, body, ..
        } = &stmt.kind
        else {
            return;
        };
        self.visit_expr(list, state, run);
        let range = match &list.kind {
            E::Range {
                start,
                end,
                inclusive,
            } => self
                .eval_affine(start, state)
                .zip(self.eval_affine(end, state))
                .and_then(|(lo, end)| {
                    let hi = if *inclusive {
                        end
                    } else {
                        end.sub(&Affine::constant(1))?
                    };
                    Some((lo, hi))
                }),
            _ => None,
        };
        // Later iterations may observe any rebind in the body, even
        // when the first use precedes the assignment in source order.
        self.invalidate_assigned(body, state);
        let mut inner = state.clone();
        inner
            .locals
            .insert(item.clone(), Key::ForeachItem { statement: stmt.id });
        if let Some((lo, hi)) = range {
            let id = run.next_loop;
            run.next_loop = run.next_loop.wrapping_add(1);
            inner
                .values
                .insert(item.to_string(), Value::Affine(Affine::loop_var(id)));
            inner.pointers.remove(item);
            inner.loops.insert(id, LoopDomain { lo, hi });
        } else {
            inner.values.insert(item.to_string(), Value::Opaque);
            inner.pointers.remove(item);
        }
        self.visit_stmts(body, &mut inner, run);
    }

    fn bind_pattern(&self, pattern: &HirPattern, state: &mut WalkState) {
        match &pattern.kind {
            P::Binding(name) | P::TypedBinding(name, _) => {
                state.locals.insert(
                    name.clone(),
                    Key::PatternBinding {
                        pattern: pattern.id,
                        binding: 0,
                    },
                );
                state.values.insert(name.clone(), Value::Opaque);
                state.pointers.remove(name);
            }
            P::Tuple(items) | P::Multi(items) | P::EnumVariant(_, items) => {
                for item in items {
                    self.bind_pattern(item, state);
                }
            }
            P::Wildcard | P::Literal(_) | P::Range(_, _) | P::RangeInclusive(_, _) => {}
        }
    }
}

impl<'a> Analyzer<'a> {
    fn visit_expr(&self, expr: &HirExpr, state: &mut WalkState, run: &mut RunState) {
        match &expr.kind {
            E::Literal(_)
            | E::Wildcard
            | E::Exists(_)
            | E::FormattingAnnotation(_)
            | E::UnitLiteral { .. } => {}
            E::Identifier(name) => self.visit_identifier(name, state, run),
            E::Call { .. } => self.visit_call(expr, state, run),
            E::MethodCall { receiver, args, .. } => {
                self.visit_expr(receiver, state, run);
                for arg in args {
                    self.visit_expr(arg, state, run);
                }
                // Method bodies live in obj/cell declarations outside the
                // callable map; never let their shared effects fall out of
                // the proof. The name-granular fallback remains conservative.
                run.sink.complete = false;
            }
            E::Binary { left, right, .. } => {
                self.visit_expr(left, state, run);
                self.visit_expr(right, state, run);
            }
            E::Unary { inner, .. }
            | E::Reflect {
                receiver: inner, ..
            }
            | E::Cast { inner, .. }
            | E::IsType { inner, .. }
            | E::Consume(inner)
            | E::Await(inner) => self.visit_expr(inner, state, run),
            E::Field {
                receiver: base,
                name: field,
            } => self.visit_field_read(base, field, state, run),
            E::Index(base, index) => self.visit_index_read(base, index, state, run),
            E::Slice {
                array,
                start,
                end,
                stride,
            } => {
                for part in [start, end, stride].into_iter().flatten() {
                    self.visit_expr(part, state, run);
                }
                if !self.direct_place_base(array, state) {
                    self.visit_expr(array, state, run);
                }
            }
            E::Range { start, end, .. } => {
                self.visit_expr(start, state, run);
                self.visit_expr(end, state, run);
            }
            E::Spawn { args, .. } => {
                for arg in args {
                    self.visit_expr(arg, state, run);
                }
                if args.iter().any(|arg| self.expr_touches_shared(arg, state)) {
                    run.sink.complete = false;
                }
            }
            E::Block(body) => self.visit_scoped_body(body, state, run),
            E::If { .. } | E::Match { .. } => self.visit_choice(expr, state, run),
            E::Tuple(items) | E::List(items) => {
                for item in items {
                    self.visit_expr(item, state, run);
                }
            }
            E::StructLiteral { fields, specs, .. } => {
                for (_, value) in fields.iter().chain(specs.iter()) {
                    self.visit_expr(value, state, run);
                }
            }
            E::Lambda { body, .. } => {
                run.sink.complete = false;
                let mut inner = state.clone();
                self.visit_expr(body, &mut inner, run);
            }
            E::Within(left, right) => {
                self.visit_expr(left, state, run);
                self.visit_expr(right, state, run);
            }
            E::Other(_) => run.sink.complete = false,
            E::Deref(pointer) => self.visit_deref_read(pointer, state, run),
            E::AddrOf(inner) => self.visit_addr_reads(inner, state, run),
            E::PluginIntercept { args, receiver, .. } => {
                for arg in args {
                    self.visit_expr(arg, state, run);
                }
                if let Some(receiver) = receiver {
                    self.visit_expr(receiver, state, run);
                }
                run.sink.complete = false;
            }
        }
    }

    fn visit_choice(&self, expr: &HirExpr, state: &mut WalkState, run: &mut RunState) {
        match &expr.kind {
            E::If {
                condition: cond,
                then_branch,
                else_branch,
            } => {
                self.visit_expr(cond, state, run);
                self.visit_expr_branch(then_branch, state, run);
                if let Some(branch) = else_branch {
                    self.visit_expr_branch(branch, state, run);
                }
            }
            E::Match { scrutinee, arms } => {
                self.visit_expr(scrutinee, state, run);
                for arm in arms {
                    let mut inner = state.clone();
                    self.bind_pattern(&arm.pattern, &mut inner);
                    if let Some(guard) = &arm.guard {
                        self.visit_expr(guard, &mut inner, run);
                        self.invalidate_assigned_expr(guard, state);
                    }
                    self.visit_expr(&arm.body, &mut inner, run);
                    self.invalidate_assigned_expr(&arm.body, state);
                }
            }
            _ => run.sink.complete = false,
        }
    }

    fn visit_expr_branch(&self, expr: &HirExpr, state: &mut WalkState, run: &mut RunState) {
        let mut inner = state.clone();
        self.visit_expr(expr, &mut inner, run);
        self.invalidate_assigned_expr(expr, state);
    }

    /// Reads needed to compute a pointer/slice argument without treating the
    /// addressed element (or a bare array decay) as a data read.
    fn visit_pointer_argument_reads(
        &self,
        arg: &HirExpr,
        state: &mut WalkState,
        run: &mut RunState,
    ) {
        match &arg.kind {
            E::AddrOf(inner) => self.visit_addr_reads(inner, state, run),
            E::Slice {
                array,
                start,
                end,
                stride,
            } => {
                for part in [start, end, stride].into_iter().flatten() {
                    self.visit_expr(part, state, run);
                }
                if !self.direct_place_base(array, state) {
                    self.visit_expr(array, state, run);
                }
            }
            E::Identifier(_) => {}
            E::Field {
                receiver: base,
                name: field,
            } => {
                if field == "data" {
                    if let E::Identifier(name) = &base.kind
                        && !state.pointers.contains_key(name)
                    {
                        self.visit_identifier(name, state, run);
                    }
                } else {
                    self.visit_expr(base, state, run);
                }
            }
            E::Cast { inner, .. } => self.visit_pointer_argument_reads(inner, state, run),
            E::Deref(inner) => self.visit_deref_read(inner, state, run),
            _ => self.visit_expr(arg, state, run),
        }
    }

    fn visit_identifier(&self, name: &str, state: &WalkState, run: &mut RunState) {
        if state.values.contains_key(name) || state.pointers.contains_key(name) {
            return;
        }
        if self.is_global(name) {
            self.record_place(
                &Place {
                    root: Root::Global(name.to_string()),
                    offset: Some(Affine::constant(0)),
                    element: false,
                },
                false,
                state,
                run,
            );
            return;
        }
        if self.consts.contains_key(name) || name.ends_with('#') {
            return;
        }
        run.sink.complete = false;
    }

    fn visit_index_read(
        &self,
        base: &HirExpr,
        index: &HirExpr,
        state: &mut WalkState,
        run: &mut RunState,
    ) {
        self.visit_expr(index, state, run);
        if !self.direct_place_base(base, state) {
            self.visit_expr(base, state, run);
        }
        let place = self.resolve_index_place(base, index, state);
        self.record_place(&place, false, state, run);
    }

    fn visit_deref_read(&self, pointer: &HirExpr, state: &mut WalkState, run: &mut RunState) {
        self.visit_expr(pointer, state, run);
        let mut place = self.resolve_place(pointer, state);
        place.element = true;
        self.record_place(&place, false, state, run);
    }

    fn visit_field_read(
        &self,
        base: &HirExpr,
        field: &str,
        state: &mut WalkState,
        run: &mut RunState,
    ) {
        if field == "data" {
            if let E::Identifier(name) = &base.kind {
                if !state.pointers.contains_key(name) && self.is_global(name) {
                    self.visit_identifier(name, state, run);
                }
            }
            return;
        }
        self.visit_expr(base, state, run);
        let place = self.resolve_field_place(base, field, state);
        if place.element {
            self.record_place(&place, false, state, run);
        }
    }

    fn visit_addr_reads(&self, inner: &HirExpr, state: &mut WalkState, run: &mut RunState) {
        match &inner.kind {
            E::Identifier(_) => {}
            E::Index(base, index) => {
                self.visit_expr(index, state, run);
                if !self.direct_place_base(base, state) {
                    self.visit_expr(base, state, run);
                }
            }
            E::Slice {
                array,
                start,
                end,
                stride,
            } => {
                for part in [start, end, stride].into_iter().flatten() {
                    self.visit_expr(part, state, run);
                }
                if !self.direct_place_base(array, state) {
                    self.visit_expr(array, state, run);
                }
            }
            E::Field { receiver: base, .. } => {
                if !self.direct_place_base(base, state) {
                    self.visit_expr(base, state, run);
                }
            }
            E::Deref(pointer) => self.visit_expr(pointer, state, run),
            _ => self.visit_expr(inner, state, run),
        }
    }

    fn visit_arguments(
        &self,
        callee: Option<&PreparedBody>,
        args: &[HirExpr],
        state: &mut WalkState,
        run: &mut RunState,
    ) {
        for (index, arg) in args.iter().enumerate() {
            if callee
                .and_then(|c| c.callable.params.get(index))
                .is_some_and(|p| pointer_like_type(&p.ty))
            {
                self.visit_pointer_argument_reads(arg, state, run);
            } else {
                self.visit_expr(arg, state, run);
            }
        }
    }

    fn visit_call(&self, expr: &HirExpr, state: &mut WalkState, run: &mut RunState) {
        let E::Call {
            callee: name, args, ..
        } = &expr.kind
        else {
            return;
        };
        let callee = self.callables.get(name).copied();
        self.visit_arguments(callee, args, state, run);
        // 2026-12-29: a value call cannot inherit a free declaration's
        // affine proof. Require agreement with this HIR occurrence.
        if self.ambiguous.contains(name.as_str())
            || state.locals.contains_key(name)
            || self.is_global(name)
        {
            run.sink.complete = false;
            return;
        }
        let Some(callee) = callee else {
            run.sink.complete &= (!run.guard_only || name.ends_with('#'))
                && !args
                    .iter()
                    .any(|arg| self.argument_is_shared_pointer(arg, state));
            return;
        };
        let target = self.current.and_then(|body| body.direct_target(expr.id));
        if target != Some(callee.callable.id) || callee.callable.variadic {
            run.sink.complete = false;
            return;
        }
        self.visit_user_call(callee, args, state, run);
    }

    fn visit_user_call(
        &self,
        body: &'a PreparedBody,
        args: &[HirExpr],
        state: &WalkState,
        run: &mut RunState,
    ) {
        let callee = &body.callable;
        if run.call_stack.iter().any(|seen| seen == &callee.name) || run.depth >= MAX_CALL_DEPTH {
            run.sink.complete = false;
            return;
        }
        let mut callee_state = WalkState {
            loops: state.loops.clone(),
            ..WalkState::default()
        };
        for (index, formal) in callee.params.iter().enumerate() {
            let (param, ty) = (&formal.name, &formal.ty);
            callee_state.locals.insert(
                param.clone(),
                crate::hir::fact_layer::body_parameter(callee, index),
            );
            if pointer_like_type(ty) {
                let place = args
                    .get(index)
                    .map(|arg| self.resolve_place(arg, state))
                    .unwrap_or_else(Place::opaque);
                callee_state.pointers.insert(param.clone(), place);
            } else {
                let value = args
                    .get(index)
                    .and_then(|arg| self.eval_affine(arg, state))
                    .map_or(Value::Opaque, Value::Affine);
                callee_state.values.insert(param.clone(), value);
            }
        }
        // 2026-12-26: shared call graphs can revisit identical contexts
        // exponentially. Effects only accumulate in this root traversal.
        // Callee-local loop IDs are fresh and collapse to numeric ranges
        // before publication. Keep the active caller domains and call stack
        // in the key because bounds and recursion refusals depend on them.
        if run.already_walked(&callee.name, &callee_state) {
            return;
        }
        run.call_stack.push(callee.name.to_owned());
        run.depth += 1;
        self.visit_callable(body, &mut callee_state, run);
        run.depth -= 1;
        run.call_stack.pop();
    }

    fn argument_is_shared_pointer(&self, arg: &HirExpr, state: &WalkState) -> bool {
        let place = self.resolve_place(arg, state);
        matches!(place.root, Root::Global(_) | Root::Param(_))
            && matches!(
                &arg.kind,
                E::AddrOf(_)
                    | E::Slice { .. }
                    | E::Deref(_)
                    | E::Identifier(_)
                    | E::Cast { .. }
                    | E::Field { .. }
            )
    }

    fn expr_touches_shared(&self, expr: &HirExpr, state: &WalkState) -> bool {
        let place = self.resolve_place(expr, state);
        matches!(place.root, Root::Global(_) | Root::Param(_))
    }

    fn visit_assignment(&self, lhs: &HirExpr, state: &mut WalkState, run: &mut RunState) {
        if run.guard_only {
            run.sink.complete = false;
        }
        self.visit_lvalue_reads(lhs, state, run);
        let place = self.lvalue_place(lhs, state);
        if let E::Identifier(name) = &lhs.kind {
            self.assign_identifier(name, &place, state, run);
            return;
        }
        self.record_lvalue_write(lhs, &place, state, run);
    }

    fn assign_identifier(
        &self,
        name: &str,
        place: &Place,
        state: &mut WalkState,
        run: &mut RunState,
    ) {
        if state.pointers.contains_key(name) {
            state.pointers.insert(name.to_string(), Place::opaque());
            return;
        }
        if state.values.contains_key(name) {
            state.values.insert(name.to_string(), Value::Opaque);
            return;
        }
        if self.is_global(name) {
            self.record_place(place, true, state, run);
            return;
        }
        run.sink.complete = false;
    }

    fn record_lvalue_write(
        &self,
        lhs: &HirExpr,
        place: &Place,
        state: &WalkState,
        run: &mut RunState,
    ) {
        match &lhs.kind {
            E::Index(_, _) | E::Deref(_) => {
                self.record_place(place, true, state, run);
            }
            E::Field { receiver: base, .. } => {
                if matches!(place.root, Root::Global(_)) || self.expr_is_pointer_chain(base, state)
                {
                    self.record_place(place, true, state, run);
                }
            }
            _ => run.sink.complete = false,
        }
    }

    fn visit_lvalue_reads(&self, lhs: &HirExpr, state: &mut WalkState, run: &mut RunState) {
        match &lhs.kind {
            E::Identifier(_) => {}
            E::Index(base, index) => {
                self.visit_expr(index, state, run);
                if !self.direct_place_base(base, state) {
                    self.visit_expr(base, state, run);
                }
            }
            E::Deref(pointer) => self.visit_expr(pointer, state, run),
            E::Field { receiver: base, .. } => self.visit_lvalue_reads(base, state, run),
            _ => self.visit_expr(lhs, state, run),
        }
    }

    fn lvalue_place(&self, lhs: &HirExpr, state: &WalkState) -> Place {
        match &lhs.kind {
            E::Identifier(name) => self.identifier_lvalue(name, state),
            E::Index(base, index) => self.resolve_index_place(base, index, state),
            E::Deref(pointer) => self.deref_place(pointer, state),
            E::Field {
                receiver: base,
                name: field,
            } => self.resolve_field_place(base, field, state),
            _ => Place::opaque(),
        }
    }

    fn identifier_lvalue(&self, name: &str, state: &WalkState) -> Place {
        if let Some(place) = state.pointers.get(name) {
            return place.clone();
        }
        if state.values.contains_key(name) {
            return Place::local();
        }
        if self.is_global(name) {
            return Place {
                root: Root::Global(name.to_string()),
                offset: Some(Affine::constant(0)),
                element: false,
            };
        }
        Place::opaque()
    }

    fn deref_place(&self, pointer: &HirExpr, state: &WalkState) -> Place {
        let mut place = self.resolve_place(pointer, state);
        place.element = true;
        place
    }

    fn direct_place_base(&self, expr: &HirExpr, state: &WalkState) -> bool {
        match &expr.kind {
            E::Identifier(name) => {
                state.pointers.contains_key(name)
                    || state.values.contains_key(name)
                    || self.globals.get(name).is_some_and(|ty| {
                        ty.as_ref().is_some_and(|ty| {
                            matches!(
                                ty,
                                Type::Vector(_, _)
                                    | Type::Ptr(_)
                                    | Type::PtrConst(_)
                                    | Type::Slice { .. }
                            )
                        })
                    })
            }
            E::AddrOf(_) | E::Slice { .. } | E::Deref(_) => true,
            E::Field { name: field, .. } if field == "data" => true,
            _ => false,
        }
    }

    fn expr_is_pointer_chain(&self, expr: &HirExpr, state: &WalkState) -> bool {
        let place = self.resolve_place(expr, state);
        matches!(
            place.root,
            Root::Global(_) | Root::Param(_) | Root::Local | Root::Heap
        )
    }

    fn pointer_expr_place(&self, expr: &HirExpr, state: &WalkState) -> Option<Place> {
        let explicit = matches!(
            &expr.kind,
            E::AddrOf(_) | E::Slice { .. } | E::Deref(_) | E::Cast { .. }
        );
        let field_pointer = match &expr.kind {
            E::Field {
                receiver: base,
                name: field,
            } => field == "data" || self.resolve_place(base, state).element,
            _ => false,
        };
        let identifier_pointer = match &expr.kind {
            E::Identifier(name) => {
                state.pointers.contains_key(name)
                    || self.globals.get(name).is_some_and(|ty| {
                        ty.as_ref().is_some_and(|ty| {
                            matches!(
                                ty,
                                Type::Vector(_, _)
                                    | Type::Ptr(_)
                                    | Type::PtrConst(_)
                                    | Type::Slice { .. }
                            )
                        })
                    })
            }
            _ => false,
        };
        let call_pointer = matches!(&expr.kind, E::Call {callee:name,..} if heap_allocation(name));
        (explicit || field_pointer || identifier_pointer || call_pointer)
            .then(|| self.resolve_place(expr, state))
    }

    fn resolve_place(&self, expr: &HirExpr, state: &WalkState) -> Place {
        match &expr.kind {
            E::Identifier(name) => {
                if let Some(place) = state.pointers.get(name) {
                    return place.clone();
                }
                if let Some(value) = state.values.get(name) {
                    return match value {
                        Value::PrivateArray => Place::local(),
                        Value::Opaque | Value::Affine(_) => Place::opaque(),
                    };
                }
                if self.global_is_pointer_value(name) {
                    return Place::opaque();
                }
                if self.is_global(name) {
                    return Place {
                        root: Root::Global(name.clone()),
                        offset: Some(Affine::constant(0)),
                        element: false,
                    };
                }
                Place::opaque()
            }
            E::AddrOf(inner) => self.resolve_address_of(inner, state),
            E::Index(base, index) => self.resolve_index_place(base, index, state),
            E::Field {
                receiver: base,
                name: field,
            } => self.resolve_field_place(base, field, state),
            E::Deref(pointer) => {
                let mut place = self.resolve_place(pointer, state);
                place.element = true;
                place
            }
            E::Slice {
                array,
                start,
                stride,
                ..
            } => self.resolve_slice_place(array, start.as_deref(), stride.as_deref(), state),
            // A cast can change indexing units. Until a checked cast
            // proves the same units, never reuse the source offset.
            E::Cast { .. } => Place::opaque(),
            E::Call { callee: name, .. } if heap_allocation(name) => Place {
                root: Root::Heap,
                offset: Some(Affine::constant(0)),
                element: false,
            },
            _ => Place::opaque(),
        }
    }

    fn global_is_pointer_value(&self, name: &str) -> bool {
        self.globals.get(name).is_some_and(|ty| {
            ty.as_ref().is_some_and(|ty| {
                matches!(ty, Type::Ptr(_) | Type::PtrConst(_) | Type::Slice { .. })
            })
        })
    }

    fn resolve_address_of(&self, inner: &HirExpr, state: &WalkState) -> Place {
        match &inner.kind {
            E::Identifier(name) => {
                if self.is_global(name)
                    && !state.pointers.contains_key(name)
                    && !state.values.contains_key(name)
                {
                    Place {
                        root: Root::Global(name.clone()),
                        offset: Some(Affine::constant(0)),
                        element: false,
                    }
                } else {
                    Place::local()
                }
            }
            E::Index(base, index) => self.resolve_index_place(base, index, state),
            E::Field {
                receiver: base,
                name: field,
            } => self.resolve_field_place(base, field, state),
            E::Deref(pointer) => self.resolve_place(pointer, state),
            E::Slice { .. } => self.resolve_place(inner, state),
            _ => self.resolve_place(inner, state),
        }
    }

    fn resolve_field_place(&self, base: &HirExpr, field: &str, state: &WalkState) -> Place {
        if field == "data" {
            let place = self.resolve_place(base, state);
            if matches!(
                place.root,
                Root::Global(_) | Root::Param(_) | Root::Local | Root::Heap
            ) {
                return place;
            }
        }
        let base_place = self.resolve_place(base, state);
        if base_place.element {
            return base_place;
        }
        match base_place.root {
            Root::Global(name) if !self.is_array_root(&name) => Place {
                root: Root::Global(name),
                offset: None,
                element: false,
            },
            Root::Local => Place::local(),
            Root::Heap => Place {
                root: Root::Heap,
                offset: None,
                element: false,
            },
            _ => Place::opaque(),
        }
    }

    fn resolve_slice_place(
        &self,
        array: &HirExpr,
        start: Option<&HirExpr>,
        stride: Option<&HirExpr>,
        state: &WalkState,
    ) -> Place {
        let stride_ok = match stride {
            None => true,
            Some(expr) => self
                .eval_affine(expr, state)
                .and_then(|value| value.as_constant())
                .is_some_and(|value| value == 1),
        };
        if !stride_ok {
            return Place::opaque();
        }
        let mut place = self.resolve_place(array, state);
        if !matches!(
            place.root,
            Root::Global(_) | Root::Param(_) | Root::Local | Root::Heap
        ) {
            return Place::opaque();
        }
        if let Some(start) = start {
            let Some(offset) = self.eval_affine(start, state) else {
                place.offset = None;
                return place;
            };
            place.offset = place.offset.and_then(|base| base.add(&offset));
        }
        place.element = false;
        place
    }

    fn resolve_index_place(&self, base: &HirExpr, index: &HirExpr, state: &WalkState) -> Place {
        if matches!(&base.kind, E::Field {name:field,..} if field != "data") {
            return Place::opaque();
        }
        let base_place = self.index_base_place(base, state);
        let offset = self
            .eval_affine(index, state)
            .and_then(|index| base_place.offset.as_ref()?.add(&index));
        Place {
            root: base_place.root,
            offset,
            element: true,
        }
    }

    fn index_base_place(&self, base: &HirExpr, state: &WalkState) -> Place {
        match &base.kind {
            E::Identifier(name) => self.identifier_index_base(name, state),

            _ => self.resolve_place(base, state),
        }
    }

    fn identifier_index_base(&self, name: &str, state: &WalkState) -> Place {
        if let Some(place) = state.pointers.get(name) {
            return place.clone();
        }
        if matches!(state.values.get(name), Some(Value::PrivateArray)) {
            return Place::local();
        }
        if state.values.contains_key(name) || self.global_is_pointer_value(name) {
            return Place::opaque();
        }
        if self.is_array_root(name) {
            return Place {
                root: Root::Global(name.to_string()),
                offset: Some(Affine::constant(0)),
                element: false,
            };
        }
        Place::local()
    }

    fn eval_affine(&self, expr: &HirExpr, state: &WalkState) -> Option<Affine> {
        self.eval_affine_depth(expr, state, 0)
    }

    fn eval_affine_depth(&self, expr: &HirExpr, state: &WalkState, depth: usize) -> Option<Affine> {
        if depth > 64 {
            return None;
        }
        match &expr.kind {
            E::Literal(L::Int(value)) => Some(Affine::constant(i128::from(*value))),
            E::Literal(L::Char(value)) => Some(Affine::constant(i128::from(*value as u32))),
            E::Literal(L::TaggedInt(value, _)) => Some(Affine::constant(i128::from(*value))),
            E::Identifier(name) => {
                if state.pointers.contains_key(name) {
                    return None;
                }
                match state.values.get(name) {
                    Some(Value::Affine(value)) => Some(value.clone()),
                    Some(Value::Opaque | Value::PrivateArray) => None,
                    None if self.is_global(name) => None,
                    None => self
                        .consts
                        .get(name)
                        .map(|value| Affine::constant(i128::from(*value))),
                }
            }
            E::Unary {
                op: UnaryOpKind::Neg,
                inner,
            } => self.eval_affine_depth(inner, state, depth + 1)?.scale(-1),
            E::Unary {
                op: UnaryOpKind::BitNot,
                inner,
            } => {
                let value = self.eval_affine_depth(inner, state, depth + 1)?;
                let constant = i64::try_from(value.as_constant()?).ok()?;
                Some(Affine::constant(i128::from(!constant)))
            }
            E::Binary { op, left, right } => {
                let left = self.eval_affine_depth(left, state, depth + 1)?;
                let right = self.eval_affine_depth(right, state, depth + 1)?;
                eval_binary_affine(*op, &left, &right)
            }
            // The input constant may narrow or change signedness.
            E::Cast { .. } => None,
            _ => None,
        }
    }
}

fn eval_binary_affine(op: BinaryOpKind, left: &Affine, right: &Affine) -> Option<Affine> {
    match op {
        BinaryOpKind::Add => left.add(right),
        BinaryOpKind::Sub => left.sub(right),
        BinaryOpKind::Mul => {
            if let Some(factor) = left.as_constant() {
                right.scale(factor)
            } else if let Some(factor) = right.as_constant() {
                left.scale(factor)
            } else {
                None
            }
        }
        BinaryOpKind::Div => divide_affine(left, right),
        BinaryOpKind::Mod => {
            let (a, b) = (left.as_constant()?, right.as_constant()?);
            (b > 0 && a >= 0).then(|| Affine::constant(a % b))
        }
        BinaryOpKind::Shl => {
            let shift = usize::try_from(right.as_constant()?).ok()?;
            if shift > 62 {
                return None;
            }
            left.scale(1i128.checked_shl(shift as u32)?)
        }
        BinaryOpKind::BitAnd | BinaryOpKind::BitOr | BinaryOpKind::BitXor => {
            let (a, b) = (
                i64::try_from(left.as_constant()?).ok()?,
                i64::try_from(right.as_constant()?).ok()?,
            );
            let value = match op {
                BinaryOpKind::BitAnd => a & b,
                BinaryOpKind::BitOr => a | b,
                _ => a ^ b,
            };
            Some(Affine::constant(i128::from(value)))
        }
        _ => None,
    }
}

fn divide_affine(left: &Affine, right: &Affine) -> Option<Affine> {
    let divisor = right.as_constant()?;
    if divisor <= 0 {
        return None;
    }
    if left.constant % divisor != 0 {
        return None;
    }
    let mut terms = BTreeMap::new();
    for (symbol, coefficient) in &left.terms {
        if coefficient % divisor != 0 {
            return None;
        }
        terms.insert(symbol.clone(), coefficient / divisor);
    }
    Some(Affine {
        constant: left.constant / divisor,
        terms,
    })
}

enum Collapse {
    Empty,
    Range { base: i64, stride: u64, extent: u64 },
    Unknown,
}

fn collapse(affine: &Affine, loops: &BTreeMap<u32, LoopDomain>) -> Collapse {
    let mut min = affine.constant;
    let mut max = affine.constant;
    let mut step = 0i128;
    let mut saw_loop = false;
    for (symbol, coefficient) in &affine.terms {
        let id = match symbol {
            Symbol::Loop(id) => *id,
            Symbol::Param(_) => return Collapse::Unknown,
        };
        let Some(domain) = loops.get(&id) else {
            return Collapse::Unknown;
        };
        if *coefficient == 0 {
            continue;
        }
        let (Some(lo), Some(hi)) = (domain.lo.as_constant(), domain.hi.as_constant()) else {
            return Collapse::Unknown;
        };
        if lo > hi {
            return Collapse::Empty;
        }
        saw_loop = true;
        let first = coefficient.checked_mul(lo);
        let second = coefficient.checked_mul(hi);
        let (Some(first), Some(second)) = (first, second) else {
            return Collapse::Unknown;
        };
        let (Some(next_min), Some(next_max)) = (
            min.checked_add(first.min(second)),
            max.checked_add(first.max(second)),
        ) else {
            return Collapse::Unknown;
        };
        min = next_min;
        max = next_max;
        let Some(magnitude) = coefficient.checked_abs() else {
            return Collapse::Unknown;
        };
        step = gcd(step, magnitude);
    }
    if !saw_loop || step == 0 {
        let Ok(base) = i64::try_from(min) else {
            return Collapse::Unknown;
        };
        return Collapse::Range {
            base,
            stride: 1,
            extent: 1,
        };
    }
    let present = i128::from(u64::MAX);
    let extent = max
        .checked_sub(min)
        .and_then(|span| span.checked_div(step))
        .and_then(|count| count.checked_add(1));
    let Some(extent) = extent else {
        return Collapse::Unknown;
    };
    if extent <= 0 || extent >= present {
        return Collapse::Unknown;
    }
    let (Ok(base), Ok(stride), Ok(extent)) = (
        i64::try_from(min),
        u64::try_from(step),
        u64::try_from(extent),
    ) else {
        return Collapse::Unknown;
    };
    Collapse::Range {
        base,
        stride,
        extent,
    }
}

fn gcd(mut a: i128, mut b: i128) -> i128 {
    debug_assert!(a >= 0 && b >= 0);
    while b != 0 {
        let next = a % b;
        a = b;
        b = next;
    }
    a
}

// 2026-12-29: HIR includes hidden assignments in expression blocks.
// Only kill a fact if the assignment targets the declaration live at
// scope entry. Element stores do not rebind the enclosing pointer.
impl Analyzer<'_> {
    fn invalidate_assigned(&self, body: &[HirStmt], state: &mut WalkState) {
        walk::walk_body(body, &mut |expr| self.invalidate_target(expr, state));
    }
    fn invalidate_assigned_expr(&self, expr: &HirExpr, state: &mut WalkState) {
        walk::walk_expr(expr, &mut |inner| self.invalidate_target(inner, state));
    }
    fn invalidate_target(&self, expr: &HirExpr, state: &mut WalkState) {
        let E::Identifier(name) = &expr.kind else {
            return;
        };
        let Some(body) = self.current else { return };
        if !body.bindings.write_targets.contains(&expr.id) {
            return;
        }
        if let Some(key) = body.bindings.uses.get(&expr.id)
            && state.locals.get(name) != Some(key)
        {
            return;
        }
        if let Some(place) = state.pointers.get_mut(name) {
            *place = Place::opaque();
        } else if let Some(value) = state.values.get_mut(name) {
            *value = Value::Opaque;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::resource_effects::{AccessOverlap, AccessRegion};
    use crate::parser::Parser;

    fn parse(src: &str) -> Vec<TopLevel> {
        let tokens = crate::lexer::tokenize(src).expect("tokenize");
        let mut parser = Parser::new(tokens, src);
        parser.parse_program().expect("parse")
    }

    fn ranges(regions: &BTreeSet<AccessRegion>) -> Vec<(String, i64, u64, u64)> {
        regions
            .iter()
            .filter_map(|region| match region {
                AccessRegion::Range {
                    root,
                    base,
                    stride,
                    extent,
                } => Some((root.clone(), *base, *stride, *extent)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn static_loop_ranges_are_recorded_and_disjoint() {
        let items = parse(
            "let acc: Int[16];\n\
             async on thread 0 node w0 [true][true] { foreach r in 0..8 { acc[r] = 1; }; term; };\n\
             async on thread 1 node w1 [true][true] { foreach r in 8..16 { acc[r] = 2; }; term; };",
        );
        let analysis = analyze(&items);
        let w0 = &analysis.by_callable["w0"];
        let w1 = &analysis.by_callable["w1"];
        assert!(w0.complete && w1.complete);
        assert_eq!(ranges(&w0.writes), vec![("acc".into(), 0, 1, 8)]);
        assert_eq!(ranges(&w1.writes), vec![("acc".into(), 8, 1, 8)]);
        let a = w0.writes.iter().next().unwrap();
        let b = w1.writes.iter().next().unwrap();
        assert_eq!(a.overlap(b), None);
    }

    #[test]
    fn strided_lane_writes_do_not_overlap_when_residues_differ() {
        let items = parse(
            "let acc: Int[16];\n\
             async on thread 0 node w0 [true][true] { foreach r in 0..4 { acc[r * 4 + 0] = 1; }; term; };\n\
             async on thread 1 node w1 [true][true] { foreach r in 0..4 { acc[r * 4 + 1] = 2; }; term; };",
        );
        let analysis = analyze(&items);
        assert_eq!(
            ranges(&analysis.by_callable["w0"].writes),
            vec![("acc".into(), 0, 4, 4)]
        );
        assert_eq!(
            ranges(&analysis.by_callable["w1"].writes),
            vec![("acc".into(), 1, 4, 4)]
        );
        let a = analysis.by_callable["w0"].writes.iter().next().unwrap();
        let b = analysis.by_callable["w1"].writes.iter().next().unwrap();
        assert_eq!(a.overlap(b), None);
    }

    #[test]
    fn nested_loops_soundly_enclose_the_rectangular_domain() {
        let items = parse(
            "let acc: Int[16];\n\
             async on thread 0 node w0 [true][true] {\n\
                 foreach r in 0..4 { foreach c in 0..4 { acc[r * 4 + c] = 1; }; };\n\
                 term;\n\
             };",
        );
        let analysis = analyze(&items);
        assert_eq!(
            ranges(&analysis.by_callable["w0"].writes),
            vec![("acc".into(), 0, 1, 16)]
        );
    }

    #[test]
    fn constants_and_local_bindings_fold_into_the_range() {
        let items = parse(
            "const R: Int = 4;\n\
             let acc: Int[16];\n\
             async on thread 0 node w0 [true][true] {\n\
                 let base: Int = 8;\n\
                 foreach r in 0..R {\n\
                     let rr: Int = base + r;\n\
                     acc[rr] = 1;\n\
                 };\n\
                 term;\n\
             };",
        );
        let analysis = analyze(&items);
        assert_eq!(
            ranges(&analysis.by_callable["w0"].writes),
            vec![("acc".into(), 8, 1, 4)]
        );
    }

    #[test]
    fn pointer_arguments_propagate_offset_and_callee_loop_bounds() {
        let items = parse(
            "let acc: Int[16];\n\
             defn fill(p: Ptr<Int>, base: Int, n: Int) {\n\
                 foreach r in 0..n { p[base + r] = 1; };\n\
             };\n\
             async on thread 0 node w0 [true][true] { fill(&acc[0], 0, 8); term; };\n\
             async on thread 1 node w1 [true][true] { fill(&acc[8], 0, 8); term; };",
        );
        let analysis = analyze(&items);
        assert_eq!(
            ranges(&analysis.by_callable["w0"].writes),
            vec![("acc".into(), 0, 1, 8)]
        );
        assert_eq!(
            ranges(&analysis.by_callable["w1"].writes),
            vec![("acc".into(), 8, 1, 8)]
        );
    }

    #[test]
    fn repeated_calls_retain_distinct_roots_offsets_and_bounds() {
        let items = parse(
            "let a: Int[16]; let b: Int[16];
             defn fill(p: Ptr<Int>, n: Int) {
                 foreach i in 0..n { p[i] = 1; };
             };
             node run [true][true] {
                 fill(&a[0], 2); fill(&a[0], 2);
                 fill(&a[0], 4); fill(&a[8], 2); fill(&b[0], 2);
                 term;
             };",
        );
        let (effects, repeated) = root_effects(&items, "run");
        assert_eq!(repeated, 1);
        assert!(effects.complete);
        assert_eq!(
            ranges(&effects.writes),
            vec![
                ("a".into(), 0, 1, 2),
                ("a".into(), 0, 1, 4),
                ("a".into(), 8, 1, 2),
                ("b".into(), 0, 1, 2),
            ],
        );
    }

    #[test]
    fn repeated_incomplete_calls_keep_the_recursion_refusal() {
        let items = parse(
            "let a: Int[16];
             defn recurse() { a[0] = 1; recurse(); };
             node run [true][true] { recurse(); recurse(); term; };",
        );
        let (effects, repeated) = root_effects(&items, "run");
        assert_eq!(repeated, 1);
        assert_eq!(ranges(&effects.writes), vec![("a".into(), 0, 1, 1)]);
        assert!(!effects.complete);
    }

    fn prepared(items: &[TopLevel]) -> (Declarations<'_>, BTreeMap<DefId, PreparedBody>) {
        let mut ids = crate::hir::ids::IdSupply::default();
        let declarations = Declarations::new(items, &mut ids);
        let globals = global_bindings(items)
            .into_iter()
            .map(|(n, t)| (n.to_owned(), t.cloned()))
            .collect();
        let bodies = crate::analysis::pointer_safety::prepare_bodies(
            &declarations,
            &mut ids,
            &globals,
            true,
        );
        (declarations, bodies)
    }

    fn analyze(items: &[TopLevel]) -> RegionAnalysis {
        let (declarations, bodies) = prepared(items);
        super::analyze(items, &declarations, &bodies)
    }

    fn root_effects(items: &[TopLevel], root: &str) -> (RegionSink, usize) {
        let (declarations, bodies) = prepared(items);
        let globals = global_bindings(items)
            .into_iter()
            .map(|(n, t)| (n.to_owned(), t.cloned()))
            .collect();
        let callables = declarations
            .entries
            .iter()
            .map(|d| (d.name.to_owned(), &bodies[&d.id]))
            .collect();
        let analyzer = Analyzer {
            current: None,
            ambiguous: &BTreeSet::new(),
            callables: &callables,
            consts: &BTreeMap::new(),
            globals: &globals,
        };
        let run = analyzer.root(callables[root]);
        (run.sink, run.repeated_calls)
    }

    #[test]
    fn non_affine_index_is_unknown_and_never_proven_disjoint() {
        let items = parse(
            "let acc: Int[16];\n\
             let phase: Int = 0;\n\
             async on thread 0 node w0 [true][true] { acc[phase * phase] = 1; term; };",
        );
        let analysis = analyze(&items);
        let w0 = &analysis.by_callable["w0"];
        assert!(w0.writes.contains(&AccessRegion::Unknown("acc".into())));
        assert!(ranges(&w0.writes).is_empty());
    }

    #[test]
    fn minimum_coefficient_cannot_supply_a_representable_stride() {
        let domain = LoopDomain {
            lo: Affine::constant(0),
            hi: Affine::constant(0),
        };
        let loops = BTreeMap::from([(0, domain)]);
        let scaled = Affine::loop_var(0).scale(i128::MIN).unwrap();
        assert!(matches!(collapse(&scaled, &loops), Collapse::Unknown));
    }

    #[test]
    fn arithmetic_progression_intersection_reports_exact_overlap() {
        let a = AccessRegion::Range {
            root: "acc".into(),
            base: 0,
            stride: 1,
            extent: 8,
        };
        let b = AccessRegion::Range {
            root: "acc".into(),
            base: 4,
            stride: 1,
            extent: 8,
        };
        assert_eq!(
            a.overlap(&b),
            Some(AccessOverlap::Range {
                base: 4,
                stride: 1,
                extent: 4
            })
        );
        let even = AccessRegion::Range {
            root: "acc".into(),
            base: 0,
            stride: 2,
            extent: 8,
        };
        let odd = AccessRegion::Range {
            root: "acc".into(),
            base: 1,
            stride: 2,
            extent: 8,
        };
        assert_eq!(even.overlap(&odd), None);
        let thirds = AccessRegion::Range {
            root: "acc".into(),
            base: 0,
            stride: 3,
            extent: 8,
        };
        assert_eq!(
            even.overlap(&thirds),
            Some(AccessOverlap::Range {
                base: 0,
                stride: 6,
                extent: 3
            })
        );
        let negative = AccessRegion::Range {
            root: "acc".into(),
            base: -5,
            stride: 2,
            extent: 5,
        };
        let shifted = AccessRegion::Range {
            root: "acc".into(),
            base: -2,
            stride: 3,
            extent: 3,
        };
        assert_eq!(
            negative.overlap(&shifted),
            Some(AccessOverlap::Range {
                base: 1,
                stride: 6,
                extent: 1
            })
        );
    }
}
