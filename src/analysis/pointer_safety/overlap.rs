//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//
//! Mutable pointer writes and call arguments on one immutable HIR body.
//! 2026-12-29: retain each possible root across rebindings. Collapsing a join
//! to an unrelated "unknown" lost real overlaps. Retire this union when
//! versioned memory regions cover all continuing paths.

use super::{is_mutable_pointer_type, is_pointer_type};
use crate::analysis::resource_effects::{Edge, PointerRoot, ResourceEffects};

use crate::ast::Type;
use crate::errors::TypeError;
use crate::hir::expr::{HirExpr, HirExprKind as E, HirLiteral};
use crate::hir::ids::NodeId;
use crate::hir::pattern::{HirPattern, HirPatternKind};
use crate::hir::stmt::{HirStmt, HirStmtKind as S};
use crate::hir::{HirValueKey as Key, fact_layer, walk};
use std::collections::{BTreeMap, BTreeSet, HashMap};

type Bindings = BTreeMap<NodeId, Key>;
type Offset = Option<i64>;
type Roots = BTreeMap<Root, Offset>;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Root {
    Local(Key),
    Global(String),
    Param(usize),
    Heap(NodeId),
    // A cast can re-materialize a pointer from an address-holding integer.
    // The integer slot and the address it carries are distinct storage.
    External(Key),
    ExternalGlobal(String),
    Unknown,
}

fn integer_literal(expr: &HirExpr) -> Offset {
    match &expr.kind {
        E::Literal(HirLiteral::Int(n) | HirLiteral::TaggedInt(n, _)) => Some(*n),
        _ => None,
    }
}

fn shift(mut roots: Roots, delta: Offset) -> Roots {
    for base in roots.values_mut() {
        *base = base.and_then(|n| n.checked_add(delta?));
    }
    roots
}

fn join(roots: &mut Roots, other: Roots) -> bool {
    use std::collections::btree_map::Entry;
    let mut changed = false;
    for (root, offset) in other {
        match roots.entry(root) {
            Entry::Vacant(slot) => {
                slot.insert(offset);
                changed = true;
            }
            Entry::Occupied(mut slot) if slot.get().is_some() && *slot.get() != offset => {
                slot.insert(None);
                changed = true;
            }
            _ => {}
        }
    }
    changed
}

#[derive(Default)]
struct Alias {
    roots: Roots,
    mutable: bool,
}

struct Analysis<'a> {
    calls: &'a super::Calls,
    uses: &'a Bindings,
    globals: &'a HashMap<String, Option<Type>>,
    aliases: BTreeMap<Key, Alias>,
    names: BTreeMap<Key, String>,
    writes: BTreeMap<Key, BTreeSet<Offset>>,
    changed: bool,
}

impl Analysis<'_> {
    fn alias(&self, expr: &HirExpr) -> Option<&Alias> {
        self.aliases.get(self.uses.get(&expr.id)?)
    }

    fn storage(&self, expr: &HirExpr, name: &str) -> Root {
        if let Some(key) = self.uses.get(&expr.id) {
            return Root::Local(key.clone());
        }
        if self.globals.contains_key(name) {
            return Root::Global(name.into());
        }
        Root::Unknown
    }

    fn address(&self, place: &HirExpr) -> Roots {
        match &place.kind {
            E::Identifier(name) => Roots::from([(self.storage(place, name), Some(0))]),
            E::Index(base, index) => shift(self.project(base), integer_literal(index)),
            E::Field { receiver, .. } => shift(self.project(receiver), None),
            E::Deref(inner) => self.value(inner),
            _ => Roots::from([(Root::Unknown, None)]),
        }
    }

    // 2026-12-29: resolve each place after alias convergence. A field
    // containing a pointer is not evidence that the pointee lives in the
    // enclosing object. Keep such projections opaque until typed field
    // provenance is available.
    fn record_write(&self, target: &HirExpr, direct: &mut ResourceEffects) {
        use crate::analysis::resource_effects::add_pointer_access;
        // 2026-12-29: preparing scalar-only bodies also reaches raw
        // pre-check inputs. A binding write never dereferences its value.
        // Undeclared names are diagnosed by the checker.
        if let E::Identifier(name) = &target.kind {
            if let Root::Global(name) = self.storage(target, name) {
                direct.writes.insert(name);
            }
            return;
        }
        let mut place = target;
        while let E::Field { receiver, .. } = &place.kind {
            place = receiver;
        }
        if let E::Index(base, _) = &place.kind
            && matches!(base.kind, E::Field { .. } | E::Index(..))
        {
            for root in self.value(base).into_keys() {
                add_pointer_access(pointer_root(root), direct, true);
            }
        }
        for root in self.address(target).into_keys() {
            add_pointer_access(pointer_root(root), direct, true);
        }
    }

    fn project(&self, base: &HirExpr) -> Roots {
        if let Some(alias) = self.alias(base) {
            return alias.roots.clone();
        }
        match &base.kind {
            E::Identifier(name) if self.global_pointer(base, name) => self.value(base),
            E::Identifier(_) => self.address(base),
            E::Field { .. } | E::Index(..) => shift(self.address(base), None),
            _ => self.value(base),
        }
    }

    fn global_pointer(&self, expr: &HirExpr, name: &str) -> bool {
        !self.uses.contains_key(&expr.id)
            && self
                .globals
                .get(name)
                .and_then(Option::as_ref)
                .is_some_and(is_pointer_type)
    }

    fn cast(&self, inner: &HirExpr) -> Roots {
        if let E::Identifier(name) = &inner.kind {
            if self.alias(inner).is_none() {
                let root = self
                    .uses
                    .get(&inner.id)
                    .cloned()
                    .map(Root::External)
                    .unwrap_or_else(|| Root::ExternalGlobal(name.clone()));
                return Roots::from([(root, None)]);
            }
        }
        // Element indices cannot establish byte disjointness across casts.
        shift(self.value(inner), None)
    }

    fn value(&self, expr: &HirExpr) -> Roots {
        match &expr.kind {
            E::AddrOf(inner) => self.address(inner),
            E::Block(body) => match body.last().map(|stmt| &stmt.kind) {
                Some(S::Tail(value) | S::Expression(value)) => self.value(value),
                _ => Roots::from([(Root::Unknown, None)]),
            },
            E::If {
                then_branch,
                else_branch: Some(other),
                ..
            } => self.alternatives([then_branch.as_ref(), other.as_ref()].into_iter()),
            E::Match { arms, .. } => self.alternatives(arms.iter().map(|arm| &arm.body)),
            E::Identifier(name) if self.global_pointer(expr, name) => {
                Roots::from([(Root::ExternalGlobal(name.clone()), None)])
            }
            E::Identifier(_) => self
                .alias(expr)
                .map(|a| a.roots.clone())
                .unwrap_or_else(|| Roots::from([(Root::Unknown, None)])),
            E::Cast { inner, .. } => self.cast(inner),
            E::Deref(inner) => shift(self.value(inner), None),
            E::Slice { array, .. } => shift(self.project(array), None),
            E::Field { receiver, .. } if self.alias(receiver).is_some() => {
                shift(self.value(receiver), None)
            }
            E::Call { callee, .. }
                if crate::analysis::resource_effects::heap_allocation_call(callee) =>
            {
                Roots::from([(Root::Heap(expr.id), Some(0))])
            }
            E::Call { .. } | E::MethodCall { .. }
                if self.calls.get(&expr.id).is_some_and(|c| c.fresh) =>
            {
                Roots::from([(Root::Heap(expr.id), None)])
            }
            _ => Roots::from([(Root::Unknown, None)]),
        }
    }

    fn alternatives<'a>(&self, values: impl Iterator<Item = &'a HirExpr>) -> Roots {
        let mut roots = Roots::new();
        for value in values {
            join(&mut roots, self.value(value));
        }
        roots
    }

    // Calls, fields and loads may carry pointers even without a type annotation.
    fn pointer_like(&self, expr: &HirExpr) -> bool {
        match &expr.kind {
            E::Cast { inner, to, .. } => is_pointer_type(to) || self.pointer_like(inner),
            E::Identifier(name) => self.alias(expr).is_some() || self.global_pointer(expr, name),
            E::Block(body) => match body.last().map(|stmt| &stmt.kind) {
                Some(S::Tail(value) | S::Expression(value)) => self.pointer_like(value),
                _ => false,
            },
            E::If {
                then_branch,
                else_branch,
                ..
            } => {
                self.pointer_like(then_branch)
                    || else_branch.as_deref().is_some_and(|v| self.pointer_like(v))
            }
            E::Match { arms, .. } => arms.iter().any(|arm| self.pointer_like(&arm.body)),
            E::AddrOf(_)
            | E::Call { .. }
            | E::MethodCall { .. }
            | E::Field { .. }
            | E::Index(..)
            | E::Slice { .. }
            | E::Deref(_) => true,
            _ => false,
        }
    }

    fn bind(&mut self, key: Key, ty: Option<&Type>, expr: &HirExpr) {
        // An explicit integer type does not erase the origin of a cast address.
        let carried =
            matches!(expr.kind, E::Identifier(_) | E::Cast { .. }) && self.pointer_like(expr);
        if !carried && !ty.map_or_else(|| self.pointer_like(expr), is_pointer_type) {
            return;
        }
        let mutable = ty
            .map(is_mutable_pointer_type)
            .unwrap_or_else(|| self.alias(expr).is_none_or(|a| a.mutable));
        let roots = self.value(expr);
        let alias = self.aliases.entry(key).or_default();
        self.changed |= join(&mut alias.roots, roots) || (mutable && !alias.mutable);
        alias.mutable |= mutable;
    }

    fn assignment(&mut self, target: &HirExpr, rhs: &HirExpr) {
        if let E::Identifier(_) = &target.kind {
            if let Some(key) = self.uses.get(&target.id) {
                self.bind(key.clone(), None, rhs);
            }
            return;
        }
        let mut lhs = target;
        while let E::Field { receiver, .. } = &lhs.kind {
            lhs = receiver;
        }
        let (base, offset) = match &lhs.kind {
            E::Index(base, index) => (base, integer_literal(index)),
            E::Deref(base) => (base, Some(0)),
            _ => return,
        };
        if let Some(key) = self.uses.get(&base.id) {
            self.writes.entry(key.clone()).or_default().insert(offset);
        }
    }

    fn scan(&mut self, body: &[HirStmt]) {
        for stmt in body {
            match &stmt.kind {
                S::Let {
                    name,
                    names,
                    ty,
                    expr,
                    ..
                } => self.declare(
                    stmt.id,
                    if names.is_empty() {
                        std::slice::from_ref(name)
                    } else {
                        names
                    },
                    ty.as_ref(),
                    expr.as_ref(),
                ),
                S::Assign(lhs, rhs)
                | S::ArrowAssign {
                    target: Some(lhs),
                    value: rhs,
                    ..
                } => self.assignment(lhs, rhs),
                S::Guarded(_, inner)
                | S::Block(inner)
                | S::SyncBlock(inner)
                | S::Defer(inner)
                | S::Mutex(inner)
                | S::Foreach { body: inner, .. } => self.scan(inner),
                S::Match { expr, arms } => arms.iter().for_each(|arm| {
                    arm.patterns.iter().for_each(|p| self.pattern(p, expr));
                    self.scan(&arm.body);
                }),
                _ => {}
            }
        }
    }

    fn pattern(&mut self, pattern: &HirPattern, source: &HirExpr) {
        walk::walk_pattern(pattern, &mut |p| {
            let (name, ty) = match &p.kind {
                HirPatternKind::Binding(name) => (name, None),
                HirPatternKind::TypedBinding(name, ty) => (name, Some(ty)),
                _ => return,
            };
            let key = Key::PatternBinding {
                pattern: p.id,
                binding: 0,
            };
            self.names
                .entry(key.clone())
                .or_insert_with(|| name.clone());
            self.bind(key, ty, source);
        });
    }

    fn declare(
        &mut self,
        statement: NodeId,
        names: &[String],
        ty: Option<&Type>,
        expr: Option<&HirExpr>,
    ) {
        for (binding, name) in names.iter().enumerate() {
            let key = Key::Let {
                statement,
                binding: binding as u32,
            };
            self.names
                .entry(key.clone())
                .or_insert_with(|| name.clone());
            if let Some(value) = expr {
                self.bind(key, ty, value);
            }
        }
    }

    fn label<'a>(&'a self, root: &'a Root) -> &'a str {
        match root {
            Root::Local(key) => self.names.get(key).map_or("<local>", String::as_str),
            Root::Global(name) => name,
            _ => "<unknown>",
        }
    }

    fn accesses(&self) -> impl Iterator<Item = (&Key, &Root, BTreeSet<Offset>)> {
        self.writes.iter().flat_map(|(key, indices)| {
            self.aliases
                .get(key)
                .filter(|a| a.mutable)
                .into_iter()
                .flat_map(|alias| &alias.roots)
                .map(move |(root, base)| {
                    let offsets = indices
                        .iter()
                        .map(|index| base.and_then(|n| n.checked_add((*index)?)))
                        .collect();
                    (key, root, offsets)
                })
        })
    }

    fn write_errors(&self) -> Vec<TypeError> {
        let mut errors = Vec::new();
        let mut seen: Vec<(&Key, &Root, BTreeSet<Offset>)> = Vec::new();
        let mut reported = BTreeSet::new();
        for (key, root, offsets) in self.accesses() {
            errors.extend(
                seen.iter()
                    .filter(|(other, _, _)| *other != key)
                    .filter(|(_, prior, writes)| {
                        matches!(root, Root::Unknown)
                            || matches!(prior, Root::Unknown)
                            || (*prior == root && writes_overlap(&offsets, writes))
                    })
                    .filter(|(other, _, _)| reported.insert((*other, key)))
                    .map(|(other, _, _)| self.write_error(other, key, root)),
            );
            seen.push((key, root, offsets));
        }
        errors
    }

    fn write_error(&self, a: &Key, b: &Key, root: &Root) -> TypeError {
        let name = |key| self.names.get(key).map_or("<binding>", String::as_str);
        TypeError::InvalidOperation {
            operation: format!("mutable pointer aliases '{}' and '{}' overlap or may overlap on '{}'", name(a),name(b), self.label(root)),
            type_name: "cannot prove the writes disjoint; use one pointer per region or constant non-overlapping indices".into(),
        }
    }

    fn call_error(
        &self,
        callee: &str,
        args: &[HirExpr],
        written: &BTreeSet<usize>,
    ) -> Option<TypeError> {
        if written.len() < 2 {
            return None;
        }
        let mut seen = BTreeSet::new();
        for arg in written.iter().filter_map(|&i| args.get(i)) {
            let roots = self.value(arg);
            if let Some(root) = roots.keys().find(|r| {
                seen.contains(*r)
                    || seen.contains(&Root::Unknown)
                    || (!seen.is_empty() && matches!(r, Root::Unknown))
            }) {
                return Some(TypeError::InvalidOperation {
                    operation: format!(
                        "call to '{}' passes multiple mutable pointers into '{}' that overlap or may overlap",
                        callee,
                        self.label(root)
                    ),
                    type_name:
                        "the callee writes both parameters; pass disjoint regions or one pointer"
                            .into(),
                });
            }
            seen.extend(roots.into_keys());
        }
        None
    }
}

fn writes_overlap(a: &BTreeSet<Offset>, b: &BTreeSet<Offset>) -> bool {
    a.contains(&None) || b.contains(&None) || !a.is_disjoint(b)
}

fn analyze<'a>(
    callable: &crate::hir::HirCallable,
    uses: &'a Bindings,
    globals: &'a HashMap<String, Option<Type>>,
    calls: &'a super::Calls,
) -> Analysis<'a> {
    let body = &callable.body.statements;
    let mut analysis = Analysis {
        calls,
        uses,
        globals,
        aliases: BTreeMap::new(),
        names: BTreeMap::new(),
        writes: BTreeMap::new(),
        changed: false,
    };
    for (index, param) in callable.params.iter().enumerate() {
        let (name, ty) = (&param.name, &param.ty);
        let key = fact_layer::body_parameter(callable, index);
        analysis.names.insert(key.clone(), name.clone());
        if is_pointer_type(ty) {
            analysis.aliases.insert(
                key,
                Alias {
                    roots: Roots::from([(Root::Param(index), None)]),
                    mutable: is_mutable_pointer_type(ty),
                },
            );
        }
    }
    // A copy in a loop can precede a later rebinding. Each site adds a finite
    // root or widens its one exact offset to unknown, so cycles converge.
    loop {
        analysis.changed = false;
        analysis.scan(body);
        walk::walk_body(body, &mut |expr| match &expr.kind {
            E::Block(block) => analysis.scan(block),
            E::Match { scrutinee, arms } => arms
                .iter()
                .for_each(|arm| analysis.pattern(&arm.pattern, scrutinee)),
            _ => {}
        });
        if !analysis.changed {
            break;
        }
    }
    analysis
}

pub(super) fn check(
    callable: &crate::hir::HirCallable,
    uses: &Bindings,
    globals: &HashMap<String, Option<Type>>,
    calls: &super::Calls,
) -> Vec<TypeError> {
    let body = &callable.body.statements;
    let analysis = analyze(callable, uses, globals, calls);
    let mut errors = analysis.write_errors();
    walk::walk_body(body, &mut |expr| {
        let (name, args) = match &expr.kind {
            E::Call { callee, args, .. } => (callee, args),
            E::MethodCall { name, args, .. } => (name, args),
            _ => return,
        };
        errors.extend(analysis.call_error(name, args, &calls[&expr.id].writes));
    });
    errors
}

impl Analysis<'_> {
    fn edge<'a>(
        &self,
        callee: &super::CallableInfo<'_>,
        args: impl Iterator<Item = &'a HirExpr>,
    ) -> Edge {
        let mut actuals = Vec::new();
        for (i, arg) in args.enumerate() {
            let formal = callee.formal(i);
            if !callee
                .params
                .get(formal)
                .is_some_and(|(_, ty)| is_pointer_type(ty))
            {
                continue;
            }
            actuals.extend(
                self.value(arg)
                    .into_keys()
                    .map(|root| (formal, pointer_root(root))),
            );
        }
        Edge {
            callee: callee.id,
            actuals,
        }
    }
}

fn pointer_root(root: Root) -> PointerRoot {
    match root {
        Root::Global(name) => PointerRoot::Global(name),
        Root::Param(i) => PointerRoot::Param(i),
        Root::Local(_) => PointerRoot::Local,
        Root::Heap(_) => PointerRoot::Heap,
        _ => PointerRoot::Opaque,
    }
}

fn indirect_accesses(
    analysis: &Analysis<'_>,
    args: &[HirExpr],
    params: &[Type],
    direct: &mut ResourceEffects,
) {
    direct.observable = true;
    for (arg, ty) in args
        .iter()
        .zip(params)
        .filter(|(_, ty)| is_pointer_type(ty))
    {
        record_accesses(analysis.value(arg), is_mutable_pointer_type(ty), direct);
    }
}

fn record_accesses(roots: Roots, mutable: bool, direct: &mut ResourceEffects) {
    use crate::analysis::resource_effects::add_pointer_access;
    for root in roots.into_keys().map(pointer_root) {
        add_pointer_access(root.clone(), direct, false);
        if mutable {
            add_pointer_access(root, direct, true);
        }
    }
}

/// Project HIR alias roots through the same declaration keys as the
/// overlap check. Name-based AST roots alone lose shadowed parameters.
pub(in crate::analysis) fn collect_edges(
    body: &super::PreparedBody,
    declarations: &super::Declarations<'_>,
    globals: &HashMap<String, Option<Type>>,
    direct: &mut ResourceEffects,
) -> Vec<Edge> {
    let callable = &body.callable;
    let calls = super::Calls::new();
    let analysis = analyze(callable, &body.bindings.uses, globals, &calls);
    let mut edges = Vec::new();
    walk::walk_body(&callable.body.statements, &mut |expr| {
        if body.bindings.write_targets.contains(&expr.id) {
            analysis.record_write(expr, direct);
        }
        let (receiver, args) = match &expr.kind {
            E::Call { args, .. } => (None, args),
            E::MethodCall { receiver, args, .. } => (Some(receiver.as_ref()), args),
            // 2026-12-29: use the converged set, including both sides
            // of a conditional rebind. A single AST root loses both reads.
            E::Index(base, _) => return record_accesses(analysis.project(base), false, direct),
            E::Deref(pointer) => return record_accesses(analysis.value(pointer), false, direct),
            _ => return,
        };
        let site = &body.sites[&expr.id];
        if let Some(params) = &site.indirect {
            indirect_accesses(&analysis, args, params, direct);
        }
        for target in &site.targets {
            let actuals = receiver
                .filter(|_| target.offset == 1)
                .into_iter()
                .chain(args);
            edges.push(analysis.edge(declarations.get(target.id), actuals));
        }
    });
    edges
}
