//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//
//! Pointer/slice safety for #274.
//!
//! The typechecker names a pointer's pointee; it does not by itself know where
//! that storage lives. This pass closes the two escape holes that matter for
//! caller-visible mutation:
//!
//! 1. A pointer/slice to a stack local must never be returned or stored into
//!    state — both would outlive the frame that owns the storage.
//! 2. Two mutable aliases to the same root cannot both be used without a
//!    disjointness proof. We treat constant element accesses as the proof;
//!    dynamic or unknown-offset accesses are refused conservatively.
//!
//! The pass is intentionally structural: it tracks the declared place root
//! (local/global/parameter/heap), never a specific type name or algorithm.

use crate::analysis::resource_effects::analyze_base_resource_effects;
use crate::ast::{Expr, Statement, TopLevel, Type};
use crate::errors::TypeError;
use std::collections::{BTreeSet, HashMap, HashSet};

#[derive(Debug, Clone, PartialEq, Eq)]
enum PlaceRoot {
    Local(String),
    Global(String),
    Param(usize),
    Heap(usize),
    /// A pointer re-materialized from an address-holding integer variable.
    /// The name preserves alias identity (`q = p`) without pretending the
    /// numeric storage is itself a pointer.
    External(String),
    Unknown,
}

#[derive(Debug, Clone)]
struct AliasInfo {
    root: PlaceRoot,
    /// Constant offset from the root, when every step is a literal. `None`
    /// means the offset is dynamic and cannot prove disjointness.
    offset: Option<i64>,
    mutable: bool,
    /// Locals this alias may have referred to at some assignment site. The
    /// flow-insensitive union keeps an escape visible even when a later
    /// assignment moves the variable back to global storage.
    may_local: BTreeSet<String>,
    /// Parameter indices this alias may derive from. Storing such a pointer in
    /// state is rejected because the caller's storage lifetime is unknown.
    may_param: BTreeSet<usize>,
}

/// Full program check invoked by the typechecker after body checking.
pub fn check(items: &[TopLevel]) -> Vec<TypeError> {
    let global_types = top_level_globals(items);
    let resources = analyze_base_resource_effects(items, &HashSet::new());
    let callables = callables(items);
    let return_carriers: HashMap<String, bool> = callables
        .iter()
        .map(|c| (c.name.clone(), c.returns_may_carry_pointer))
        .collect();
    let mut errors = Vec::new();
    for callable in &callables {
        errors.extend(check_body(
            &callable.params,
            callable.body,
            &global_types,
            &resources,
            &return_carriers,
        ));
    }
    errors
}

struct Callable<'a> {
    name: String,
    params: Vec<(String, Type)>,
    body: &'a [Statement],
    returns_may_carry_pointer: bool,
}

fn type_may_carry_pointer(ty: &Type) -> bool {
    match ty {
        Type::Void | Type::Bits(_) | Type::Width(_) | Type::Number(_) | Type::IndexIn(_, _) => {
            false
        }
        Type::Constrained(inner, _) => type_may_carry_pointer(inner),
        Type::Custom(name) => !matches!(
            name.as_str(),
            "Int"
                | "UInt"
                | "Int8"
                | "Int16"
                | "Int32"
                | "Int64"
                | "Int128"
                | "UInt8"
                | "UInt16"
                | "UInt32"
                | "UInt64"
                | "UInt128"
                | "Float"
                | "Float16"
                | "Float32"
                | "Float64"
                | "Half"
                | "Double"
                | "Bool"
                | "Char"
                | "Byte"
                | "Size"
        ),
        _ => true,
    }
}

fn outputs_may_carry_pointer(
    outputs: &[Type],
    output_type: &Option<crate::ast::OutputType>,
) -> bool {
    if !outputs.is_empty() {
        return outputs.iter().any(type_may_carry_pointer);
    }
    output_type
        .as_ref()
        .is_some_and(|out| out.all_types().iter().any(type_may_carry_pointer))
}

fn call_may_carry_pointer(name: &str, return_carriers: &HashMap<String, bool>) -> bool {
    if let Some(value) = return_carriers.get(name) {
        return *value;
    }
    let Some(sig) = crate::intrinsic_signatures::get_intrinsic_signature(name) else {
        // An external/imported call may retain its pointer argument; keep the
        // escape check conservative when no local summary exists.
        return true;
    };
    match sig.return_kind {
        crate::intrinsic_signatures::ReturnKind::Native(_)
        | crate::intrinsic_signatures::ReturnKind::Never => false,
        crate::intrinsic_signatures::ReturnKind::Exact(ty) => type_may_carry_pointer(&ty),
        crate::intrinsic_signatures::ReturnKind::FirstArgument
        | crate::intrinsic_signatures::ReturnKind::Inferred => true,
    }
}

fn callables(items: &[TopLevel]) -> Vec<Callable<'_>> {
    let mut out = Vec::new();
    for item in items {
        push_item_callables(item, &mut out);
    }
    out
}

fn push_item_callables<'a>(item: &'a TopLevel, out: &mut Vec<Callable<'a>>) {
    match item {
        TopLevel::Definition(d) => out.push(Callable {
            name: d.name.clone(),
            params: d.parameters.clone(),
            body: &d.body,
            returns_may_carry_pointer: outputs_may_carry_pointer(&d.outputs, &d.output_type),
        }),
        TopLevel::Transaction(t) => out.push(Callable {
            name: t.name.clone(),
            params: t.parameters.clone(),
            body: &t.body,
            returns_may_carry_pointer: outputs_may_carry_pointer(&t.outputs, &t.output_type),
        }),
        TopLevel::SyncGroup { item, .. } => {
            out.extend(callables(std::slice::from_ref(item.as_ref())));
        }
        TopLevel::Cell(cell) => {
            for t in &cell.transactions {
                out.push(Callable {
                    name: t.name.clone(),
                    params: t.parameters.clone(),
                    body: &t.body,
                    returns_may_carry_pointer: outputs_may_carry_pointer(
                        &t.outputs,
                        &t.output_type,
                    ),
                });
            }
            for d in &cell.definitions {
                out.push(Callable {
                    name: d.name.clone(),
                    params: d.parameters.clone(),
                    body: &d.body,
                    returns_may_carry_pointer: outputs_may_carry_pointer(
                        &d.outputs,
                        &d.output_type,
                    ),
                });
            }
        }
        _ => {}
    }
}

fn top_level_globals(items: &[TopLevel]) -> HashMap<String, Option<Type>> {
    items
        .iter()
        .filter_map(|item| match item {
            TopLevel::Statement(stmt) => match stmt.as_ref() {
                Statement::Let { name, ty, .. } => Some((name.clone(), ty.clone())),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

fn is_pointer_type(ty: &Type) -> bool {
    matches!(ty, Type::Ptr(_) | Type::PtrConst(_) | Type::Slice { .. })
}

fn is_mutable_pointer_type(ty: &Type) -> bool {
    matches!(ty, Type::Ptr(_) | Type::Slice { .. })
}

fn integer_literal(expr: &Expr) -> Option<i64> {
    match expr {
        Expr::Decimal(n) | Expr::TaggedLiteral(n, _) => Some(*n),
        _ => None,
    }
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

fn collect_local_names(stmts: &[Statement], out: &mut HashSet<String>) {
    for stmt in stmts {
        match stmt {
            Statement::Let { name, names, .. } => {
                out.insert(name.clone());
                out.extend(names.iter().cloned());
            }
            Statement::Guarded(_, body)
            | Statement::Block(body)
            | Statement::SyncBlock(body)
            | Statement::Defer(body)
            | Statement::Mutex(body) => collect_local_names(body, out),
            Statement::Foreach { item, body, .. } => {
                out.insert(item.clone());
                collect_local_names(body, out);
            }
            _ => {}
        }
    }
}

fn global_has_pointer_type(global_types: &HashMap<String, Option<Type>>, name: &str) -> bool {
    global_types
        .get(name)
        .and_then(|ty| ty.as_ref())
        .is_some_and(is_pointer_type)
}

fn root_of_place(
    expr: &Expr,
    aliases: &HashMap<String, AliasInfo>,
    locals: &HashSet<String>,
    global_types: &HashMap<String, Option<Type>>,
) -> PlaceRoot {
    match expr {
        Expr::Identifier(name) if locals.contains(name) => PlaceRoot::Local(name.clone()),
        Expr::Identifier(name) if global_types.contains_key(name) => {
            PlaceRoot::Global(name.clone())
        }
        Expr::Index(base, _) | Expr::Field(base, _) => {
            if let Expr::Identifier(name) = base.as_ref() {
                if let Some(alias) = aliases.get(name) {
                    return alias.root.clone();
                }
            }
            root_of_place(base, aliases, locals, global_types)
        }
        Expr::Deref(inner) => root_of_expr(inner, aliases, locals, global_types),
        _ => PlaceRoot::Unknown,
    }
}

fn root_of_expr(
    expr: &Expr,
    aliases: &HashMap<String, AliasInfo>,
    locals: &HashSet<String>,
    global_types: &HashMap<String, Option<Type>>,
) -> PlaceRoot {
    match expr {
        Expr::AddrOf(inner) => root_of_place(inner, aliases, locals, global_types),
        Expr::Identifier(name) => aliases
            .get(name)
            .map(|a| a.root.clone())
            .unwrap_or_else(|| {
                if global_has_pointer_type(global_types, name) {
                    PlaceRoot::External(name.clone())
                } else {
                    PlaceRoot::Unknown
                }
            }),
        Expr::Cast(inner, ty) => {
            if is_heap_allocation_expr(inner) {
                PlaceRoot::Heap(usize::MAX)
            } else if is_pointer_type(ty) {
                match inner.as_ref() {
                    Expr::Identifier(name) => aliases
                        .get(name)
                        .map(|alias| alias.root.clone())
                        .unwrap_or_else(|| PlaceRoot::External(name.clone())),
                    _ => root_of_expr(inner, aliases, locals, global_types),
                }
            } else {
                root_of_expr(inner, aliases, locals, global_types)
            }
        }
        Expr::Deref(inner) => root_of_expr(inner, aliases, locals, global_types),
        Expr::Call(name, _, _) if heap_allocation_call(name) => PlaceRoot::Heap(usize::MAX),
        Expr::Call(_, _, _) => PlaceRoot::Unknown,
        Expr::Field(base, _) if expr_is_pointer_like(base, aliases, global_types) => {
            root_of_expr(base, aliases, locals, global_types)
        }
        _ => PlaceRoot::Unknown,
    }
}

/// Root + constant offset for a pointer-producing expression.
fn root_and_offset(
    expr: &Expr,
    aliases: &HashMap<String, AliasInfo>,
    locals: &HashSet<String>,
    global_types: &HashMap<String, Option<Type>>,
) -> (PlaceRoot, Option<i64>) {
    match expr {
        Expr::AddrOf(inner) => addr_of_root_and_offset(inner, aliases, locals, global_types),
        Expr::Identifier(name) => alias_root_and_offset(name, aliases),
        Expr::Cast(inner, _) => cast_root_and_offset(inner, aliases, locals, global_types),
        Expr::Deref(inner) => root_and_offset(inner, aliases, locals, global_types),
        _ => (root_of_expr(expr, aliases, locals, global_types), None),
    }
}

fn alias_root_and_offset(
    name: &str,
    aliases: &HashMap<String, AliasInfo>,
) -> (PlaceRoot, Option<i64>) {
    aliases
        .get(name)
        .map(|alias| (alias.root.clone(), alias.offset))
        .unwrap_or((PlaceRoot::Unknown, None))
}

fn named_place_root(
    name: &str,
    locals: &HashSet<String>,
    global_types: &HashMap<String, Option<Type>>,
) -> PlaceRoot {
    if locals.contains(name) {
        PlaceRoot::Local(name.to_string())
    } else if global_types.contains_key(name) {
        PlaceRoot::Global(name.to_string())
    } else {
        PlaceRoot::Unknown
    }
}

fn addr_of_root_and_offset(
    inner: &Expr,
    aliases: &HashMap<String, AliasInfo>,
    locals: &HashSet<String>,
    global_types: &HashMap<String, Option<Type>>,
) -> (PlaceRoot, Option<i64>) {
    match inner {
        Expr::Identifier(name) => (named_place_root(name, locals, global_types), Some(0)),
        Expr::Index(base, index) => {
            let (root, base_offset) = match base.as_ref() {
                Expr::Identifier(name) => aliases
                    .get(name)
                    .map(|alias| (alias.root.clone(), alias.offset))
                    .unwrap_or_else(|| {
                        (root_of_place(base, aliases, locals, global_types), Some(0))
                    }),
                _ => (root_of_place(base, aliases, locals, global_types), Some(0)),
            };
            let offset = base_offset.and_then(|b| b.checked_add(integer_literal(index)?));
            (root, offset)
        }
        _ => (root_of_place(inner, aliases, locals, global_types), None),
    }
}

fn cast_root_and_offset(
    inner: &Expr,
    aliases: &HashMap<String, AliasInfo>,
    locals: &HashSet<String>,
    global_types: &HashMap<String, Option<Type>>,
) -> (PlaceRoot, Option<i64>) {
    if is_heap_allocation_expr(inner) {
        return (PlaceRoot::Heap(usize::MAX), Some(0));
    }
    if let Expr::Identifier(name) = inner {
        return aliases
            .get(name)
            .map(|alias| (alias.root.clone(), alias.offset))
            .unwrap_or((PlaceRoot::External(name.clone()), Some(0)));
    }
    root_and_offset(inner, aliases, locals, global_types)
}

fn expr_is_pointer_like(
    expr: &Expr,
    aliases: &HashMap<String, AliasInfo>,
    global_types: &HashMap<String, Option<Type>>,
) -> bool {
    match expr {
        Expr::AddrOf(_) => true,
        Expr::Cast(inner, ty) => {
            is_pointer_type(ty) || expr_is_pointer_like(inner, aliases, global_types)
        }
        Expr::Identifier(name) => {
            aliases.contains_key(name) || global_has_pointer_type(global_types, name)
        }
        // Calls, fields, indexing and dereference may produce a pointer
        // (including `Slice::data` and `let q = p[0]` for Ptr<Ptr<T>>). The
        // typechecker provides the precise type; treating them as potentially
        // pointer-shaped here only adds conservative root tracking.
        Expr::Call(_, _, _) | Expr::Field(_, _) | Expr::Index(_, _) | Expr::Deref(_) => true,
        _ => false,
    }
}

fn alias_from_expr(
    expr: &Expr,
    ty: Option<&Type>,
    aliases: &HashMap<String, AliasInfo>,
    locals: &HashSet<String>,
    global_types: &HashMap<String, Option<Type>>,
) -> Option<AliasInfo> {
    let declared_pointer = ty.is_some_and(is_pointer_type);
    if !declared_pointer && !expr_is_pointer_like(expr, aliases, global_types) {
        return None;
    }
    let source_mutable = match expr {
        Expr::Identifier(name) => aliases.get(name).map_or(true, |a| a.mutable),
        _ => true,
    };
    let mutable = ty.map(is_mutable_pointer_type).unwrap_or(source_mutable);
    let (root, offset) = root_and_offset(expr, aliases, locals, global_types);
    let mut may_local = BTreeSet::new();
    if let PlaceRoot::Local(name) = &root {
        may_local.insert(name.clone());
    }
    collect_local_alias_sources(expr, aliases, &mut may_local);
    let mut may_param = BTreeSet::new();
    if let PlaceRoot::Param(index) = &root {
        may_param.insert(*index);
    }
    collect_param_alias_sources(expr, aliases, &mut may_param);
    Some(AliasInfo {
        root,
        offset,
        mutable,
        may_local,
        may_param,
    })
}

fn collect_local_alias_sources(
    expr: &Expr,
    aliases: &HashMap<String, AliasInfo>,
    out: &mut BTreeSet<String>,
) {
    match expr {
        Expr::Identifier(name) => {
            if let Some(alias) = aliases.get(name) {
                out.extend(alias.may_local.iter().cloned());
            }
        }
        Expr::Cast(inner, _) | Expr::Deref(inner) => {
            collect_local_alias_sources(inner, aliases, out);
        }
        _ => {}
    }
}

fn collect_param_alias_sources(
    expr: &Expr,
    aliases: &HashMap<String, AliasInfo>,
    out: &mut BTreeSet<usize>,
) {
    match expr {
        Expr::Identifier(name) => {
            if let Some(alias) = aliases.get(name) {
                out.extend(alias.may_param.iter().copied());
            }
        }
        Expr::Cast(inner, _) | Expr::Deref(inner) => {
            collect_param_alias_sources(inner, aliases, out);
        }
        _ => {}
    }
}

fn collect_aliases(
    stmts: &[Statement],
    params: &[(String, Type)],
    locals: &HashSet<String>,
    global_types: &HashMap<String, Option<Type>>,
) -> HashMap<String, AliasInfo> {
    let mut aliases: HashMap<String, AliasInfo> = params
        .iter()
        .enumerate()
        .filter(|(_, (_, ty))| is_pointer_type(ty))
        .map(|(i, (name, ty))| {
            (
                name.clone(),
                AliasInfo {
                    root: PlaceRoot::Param(i),
                    offset: None,
                    mutable: is_mutable_pointer_type(ty),
                    may_local: BTreeSet::new(),
                    may_param: [i].into_iter().collect(),
                },
            )
        })
        .collect();
    let mut next_heap = 0;
    collect_aliases_in_stmts(stmts, &mut aliases, locals, global_types, &mut next_heap);
    aliases
}

fn heap_override(expr: &Expr, next_heap: &mut usize) -> Option<PlaceRoot> {
    if !is_heap_allocation_expr(expr) {
        return None;
    }
    let id = *next_heap;
    *next_heap += 1;
    Some(PlaceRoot::Heap(id))
}

fn merge_alias(existing: AliasInfo, new: AliasInfo) -> AliasInfo {
    let root = if existing.root == new.root {
        existing.root
    } else {
        PlaceRoot::Unknown
    };
    let offset = if existing.offset == new.offset {
        existing.offset
    } else {
        None
    };
    AliasInfo {
        root,
        offset,
        mutable: existing.mutable || new.mutable,
        may_local: existing.may_local.union(&new.may_local).cloned().collect(),
        may_param: existing.may_param.union(&new.may_param).copied().collect(),
    }
}

fn collect_aliases_in_stmts(
    stmts: &[Statement],
    aliases: &mut HashMap<String, AliasInfo>,
    locals: &HashSet<String>,
    global_types: &HashMap<String, Option<Type>>,
    next_heap: &mut usize,
) {
    for stmt in stmts {
        match stmt {
            Statement::Let {
                name,
                ty,
                expr: Some(expr),
                ..
            } => {
                if let Some(mut alias) =
                    alias_from_expr(expr, ty.as_ref(), aliases, locals, global_types)
                {
                    if let Some(root) = heap_override(expr, next_heap) {
                        alias.root = root;
                        alias.offset = Some(0);
                    }
                    aliases.insert(name.clone(), alias);
                }
            }
            Statement::Assign(Expr::Identifier(name), rhs) => {
                if let Some(mut alias) = alias_from_expr(rhs, None, aliases, locals, global_types) {
                    if let Some(root) = heap_override(rhs, next_heap) {
                        alias.root = root;
                        alias.offset = Some(0);
                    }
                    let merged = match aliases.get(name).cloned() {
                        Some(old) => merge_alias(old, alias),
                        None => alias,
                    };
                    aliases.insert(name.clone(), merged);
                }
            }
            Statement::Guarded(_, body)
            | Statement::Block(body)
            | Statement::SyncBlock(body)
            | Statement::Defer(body)
            | Statement::Mutex(body) => {
                collect_aliases_in_stmts(body, aliases, locals, global_types, next_heap);
            }
            Statement::Foreach { body, .. } => {
                collect_aliases_in_stmts(body, aliases, locals, global_types, next_heap);
            }
            _ => {}
        }
    }
}

fn lhs_is_global(lhs: &Expr, alias: AliasCtx<'_>) -> bool {
    let locals = alias.locals;
    let outer = |name: &String| {
        !locals.contains(name) && matches!(alias.bindings.key(name), OriginKey::Outer(_))
    };
    match lhs {
        Expr::Identifier(name) => outer(name),
        Expr::Index(base, _) | Expr::Field(base, _) => {
            matches!(base.as_ref(), Expr::Identifier(name) if outer(name))
        }
        _ => false,
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Taint {
    locals: BTreeSet<String>,
    params: BTreeSet<usize>,
}

impl Taint {
    fn merge(&mut self, other: Taint) {
        self.locals.extend(other.locals);
        self.params.extend(other.params);
    }

    fn is_empty(&self) -> bool {
        self.locals.is_empty() && self.params.is_empty()
    }
}

#[derive(Clone, Copy)]
struct AliasCtx<'a> {
    bindings: &'a ArmBindings,
    aliases: &'a HashMap<String, AliasInfo>,
    locals: &'a HashSet<String>,
    global_types: &'a HashMap<String, Option<Type>>,
}

// 2026-12-28: the early AST has no HIR declaration IDs. Keep occurrence
// identity local to this immutable body. Keys are never dereferenced or
// persisted. Replace this index when the checker consumes resolved HIR.
#[derive(Default)]
struct ArmBindings {
    occurrences: HashMap<*const String, usize>,
    next: usize,
}

impl ArmBindings {
    fn declare(&mut self, name: &String) -> usize {
        self.next += 1;
        self.occurrences.insert(std::ptr::from_ref(name), self.next);
        self.next
    }

    fn key(&self, name: &String) -> OriginKey {
        match self.occurrences.get(&std::ptr::from_ref(name)) {
            Some(id) => OriginKey::Scoped(*id),
            None => OriginKey::Outer(name.clone()),
        }
    }

    fn record(&mut self, expr: &Expr, scope: &HashMap<String, usize>) {
        let Expr::Identifier(name) = expr else { return };
        if let Some(id) = scope.get(name) {
            self.occurrences.insert(std::ptr::from_ref(name), *id);
        }
    }

    fn index_block(&mut self, body: &[Statement], item: Option<&String>) {
        let mut scope = HashMap::new();
        if let Some(item) = item {
            scope.insert(item.clone(), self.declare(item));
        }
        for stmt in body {
            // Resolve the initializer before introducing the new declaration.
            if !scope.is_empty() {
                crate::ast::visit::walk_stmts(std::slice::from_ref(stmt), &mut |e| {
                    self.record(e, &scope)
                });
            }
            // Inner declarations supersede the outer occurrence mapping
            // only in their own bodies. The loop bound keeps its old binding.
            match stmt {
                Statement::Let { name, names, .. } => {
                    let bound = if names.len() <= 1 {
                        std::slice::from_ref(name)
                    } else {
                        names.as_slice()
                    };
                    bound.iter().for_each(|n| {
                        scope.insert(n.clone(), self.declare(n));
                    });
                }
                Statement::Guarded(_, inner)
                | Statement::Block(inner)
                | Statement::SyncBlock(inner)
                | Statement::Mutex(inner)
                | Statement::Defer(inner) => self.index_block(inner, None),
                Statement::Foreach { item, body, .. } => self.index_block(body, Some(item)),
                _ => {}
            }
        }
    }

    fn index_arm(&mut self, arm: &crate::ast::MatchArm) {
        use crate::ast::visit::walk_expr;
        let mut scope = HashMap::new();
        super::tail_carrier::collect_pattern_bindings(&arm.pattern, &mut |name| {
            let id = *scope
                .entry(name.clone())
                .or_insert_with(|| self.declare(name));
            self.occurrences.insert(std::ptr::from_ref(name), id);
        });
        if scope.is_empty() {
            return;
        }
        if let Some(guard) = &arm.guard {
            walk_expr(guard, &mut |e| self.record(e, &scope));
        }
        walk_expr(&arm.body, &mut |e| self.record(e, &scope));
    }

    fn index(&mut self, expr: &Expr) {
        match expr {
            Expr::Match(_, arms) => arms.iter().for_each(|arm| self.index_arm(arm)),
            Expr::Block(body) => self.index_block(body, None),
            _ => {}
        }
    }
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
enum OriginKey {
    Outer(String),
    Scoped(usize),
}

struct TaintCtx<'a> {
    alias: AliasCtx<'a>,
    taints: &'a HashMap<OriginKey, Taint>,
    return_carriers: &'a HashMap<String, bool>,
}

fn check_escapes(
    params: &[(String, Type)],
    body: &[Statement],
    ctx: &TaintCtx<'_>,
) -> Vec<TypeError> {
    let mut errors = Vec::new();
    // Lower only if a suspected local return actually needs a proof.
    let closed =
        std::cell::LazyCell::new(|| crate::hir::fact_layer::closed_scalar_borrows(params, body));
    check_escape_stmts(body, ctx, &mut errors, Some(&|| *closed));
    crate::ast::visit::walk_stmts(body, &mut |expr| {
        if let Expr::Block(block) = expr {
            check_escape_stmts(block, ctx, &mut errors, None);
        }
    });
    errors
}

fn check_escape_stmts(
    stmts: &[Statement],
    ctx: &TaintCtx<'_>,
    errors: &mut Vec<TypeError>,
    scalar_proof: Option<&dyn Fn() -> bool>,
) {
    for stmt in stmts {
        match stmt {
            Statement::Term(Some(expr)) | Statement::Tail(expr) => {
                errors.extend(return_escape(expr, ctx, scalar_proof));
            }
            Statement::Assign(lhs, rhs) if lhs_is_global(lhs, ctx.alias) => {
                let taint = expr_taint(rhs, ctx);
                if let Some(name) = taint.locals.first() {
                    errors.push(dangling_state_error(name));
                } else if let Some(index) = taint.params.first() {
                    errors.push(escaped_param_error(*index));
                }
            }
            Statement::Guarded(_, body)
            | Statement::Block(body)
            | Statement::SyncBlock(body)
            | Statement::Defer(body)
            | Statement::Mutex(body) => check_escape_stmts(body, ctx, errors, None),
            Statement::Foreach { body, .. } => check_escape_stmts(body, ctx, errors, None),
            _ => {}
        }
    }
}

fn return_escape(
    expr: &Expr,
    ctx: &TaintCtx<'_>,
    scalar_proof: Option<&dyn Fn() -> bool>,
) -> Option<TypeError> {
    let taint = expr_taint(expr, ctx);
    let name = taint.locals.first()?;
    // 2026-12-28: scalar loads can inherit address taint. Only a complete
    // body proof can discharge a return. Nested returns and state stores
    // keep the conservative checks until their control flow is proven.
    if scalar_proof.is_some_and(|prove| prove()) {
        return None;
    }
    Some(dangling_return_error(name))
}

fn dangling_return_error(name: &str) -> TypeError {
    TypeError::InvalidOperation {
        operation: format!(
            "dangling pointer error: return a pointer or slice to local '{}'",
            name
        ),
        type_name: "storage dies when this frame returns; pass caller-owned storage as a Ptr/Slice parameter instead".into(),
    }
}

fn dangling_state_error(name: &str) -> TypeError {
    TypeError::InvalidOperation {
        operation: format!(
            "dangling pointer error: store a pointer or slice to local '{}' in state",
            name
        ),
        type_name:
            "the local dies when this frame ends; pass the storage by reference or copy the value"
                .into(),
    }
}

fn escaped_param_error(index: usize) -> TypeError {
    TypeError::InvalidOperation {
        operation: format!(
            "cannot store pointer parameter {} in state: its storage lifetime is unknown",
            index + 1
        ),
        type_name: "the caller may have passed local storage; store a global address or an owned allocation instead".into(),
    }
}

fn expr_taint(expr: &Expr, ctx: &TaintCtx<'_>) -> Taint {
    match expr {
        Expr::Identifier(name) => identifier_taint(name, ctx),
        Expr::AddrOf(inner) => addr_taint(inner, ctx),
        Expr::Cast(inner, _)
        | Expr::Deref(inner)
        | Expr::UnaryOp(_, inner)
        | Expr::Field(inner, _)
        | Expr::Index(inner, _) => expr_taint(inner, ctx),
        Expr::BinaryOp(_, lhs, rhs) => {
            let mut out = expr_taint(lhs, ctx);
            out.merge(expr_taint(rhs, ctx));
            out
        }
        // 2026-12-28: the selector controls the arm, while only its
        // bound values and the arm result can carry addresses out.
        Expr::Match(_, arms) => merge_expr_taints(arms.iter().map(|arm| arm.body.as_ref()), ctx),
        Expr::Block(body) => match body.last() {
            Some(Statement::Expression(value) | Statement::Tail(value)) => expr_taint(value, ctx),
            _ => Taint::default(),
        },
        Expr::Tuple(items) | Expr::List(items) => merge_expr_taints(items.iter(), ctx),
        Expr::StructLiteral { fields, .. } => {
            merge_expr_taints(fields.iter().map(|(_, value)| value), ctx)
        }
        Expr::Call(callee, args, _) | Expr::MethodCall(_, callee, args, _)
            if call_may_carry_pointer(callee, ctx.return_carriers) =>
        {
            merge_expr_taints(args.iter(), ctx)
        }
        Expr::Spawn { args, .. } => merge_expr_taints(args.iter(), ctx),
        _ => Taint::default(),
    }
}

fn identifier_taint(name: &String, ctx: &TaintCtx<'_>) -> Taint {
    let mut out = Taint::default();
    let key = ctx.alias.bindings.key(name);
    if let Some(taint) = ctx.taints.get(&key) {
        out.merge(taint.clone());
    }
    if matches!(key, OriginKey::Scoped(_)) {
        return out;
    }
    if let Some(alias) = ctx.alias.aliases.get(name) {
        out.locals.extend(alias.may_local.iter().cloned());
        out.params.extend(alias.may_param.iter().copied());
    }
    out
}

fn addr_taint(inner: &Expr, ctx: &TaintCtx<'_>) -> Taint {
    let mut out = Taint::default();
    let mut place = inner;
    while let Expr::Field(base, _) | Expr::Index(base, _) = place {
        place = base;
    }
    if let Expr::Identifier(name) = place {
        if matches!(ctx.alias.bindings.key(name), OriginKey::Scoped(_)) {
            out.locals.insert(name.clone());
            return out;
        }
    }
    match root_of_place(
        inner,
        ctx.alias.aliases,
        ctx.alias.locals,
        ctx.alias.global_types,
    ) {
        PlaceRoot::Local(name) => {
            out.locals.insert(name);
        }
        PlaceRoot::Param(index) => {
            out.params.insert(index);
        }
        PlaceRoot::Global(_) | PlaceRoot::Heap(_) | PlaceRoot::External(_) | PlaceRoot::Unknown => {
        }
    }
    out
}

fn merge_expr_taints<'a>(exprs: impl Iterator<Item = &'a Expr>, ctx: &TaintCtx<'_>) -> Taint {
    let mut out = Taint::default();
    for expr in exprs {
        out.merge(expr_taint(expr, ctx));
    }
    out
}

/// Local/parameter-derived pointers inside aggregate values (`Holder { p: &x }`,
/// tuples, lists, calls returning aggregates). The fixed point follows copies
/// and field writes so the wrapper escapes at the same boundary as a bare
/// pointer.
fn collect_taints(
    stmts: &[Statement],
    alias: AliasCtx<'_>,
    return_carriers: &HashMap<String, bool>,
) -> HashMap<OriginKey, Taint> {
    // Match bindings inherit the scrutinee's possible origins. Follow
    // them in the same fixed point as assignments and aggregate copies.
    let mut taints: HashMap<OriginKey, Taint> = HashMap::new();
    loop {
        let before = taints.clone();
        collect_taint_stmts(stmts, alias, return_carriers, &mut taints);
        collect_arm_taints(stmts, alias, return_carriers, &mut taints);
        if taints == before {
            return taints;
        }
    }
}

fn collect_arm_taints(
    stmts: &[Statement],
    alias: AliasCtx<'_>,
    return_carriers: &HashMap<String, bool>,
    taints: &mut HashMap<OriginKey, Taint>,
) {
    crate::ast::visit::walk_stmts(stmts, &mut |expr| match expr {
        Expr::Block(body) => collect_taint_stmts(body, alias, return_carriers, taints),
        Expr::Match(selector, arms) => {
            let origin = expr_taint(
                selector,
                &TaintCtx {
                    alias,
                    taints,
                    return_carriers,
                },
            );
            for arm in arms {
                super::tail_carrier::collect_pattern_bindings(&arm.pattern, &mut |name| {
                    merge_taint_map(taints, alias.bindings.key(name), origin.clone());
                });
            }
        }
        _ => {}
    });
}

fn merge_taint_map(taints: &mut HashMap<OriginKey, Taint>, key: OriginKey, taint: Taint) {
    if taint.is_empty() {
        return;
    }
    taints.entry(key).or_default().merge(taint);
}

fn collect_taint_stmts(
    stmts: &[Statement],
    alias: AliasCtx<'_>,
    return_carriers: &HashMap<String, bool>,
    taints: &mut HashMap<OriginKey, Taint>,
) {
    for stmt in stmts {
        match stmt {
            Statement::Let {
                name,
                names,
                expr: Some(expr),
                ..
            } => {
                let taint = {
                    let ctx = TaintCtx {
                        alias,
                        taints,
                        return_carriers,
                    };
                    expr_taint(expr, &ctx)
                };
                if names.len() > 1 {
                    names.iter().for_each(|n| {
                        merge_taint_map(taints, alias.bindings.key(n), taint.clone())
                    });
                } else {
                    merge_taint_map(taints, alias.bindings.key(name), taint);
                }
            }
            Statement::Assign(lhs, rhs) => {
                let taint = {
                    let ctx = TaintCtx {
                        alias,
                        taints,
                        return_carriers,
                    };
                    expr_taint(rhs, &ctx)
                };
                if taint.is_empty() {
                    continue;
                }
                match lhs {
                    Expr::Identifier(name) => {
                        merge_taint_map(taints, alias.bindings.key(name), taint)
                    }
                    Expr::Field(base, _) | Expr::Index(base, _) => {
                        if let Expr::Identifier(name) = base.as_ref() {
                            merge_taint_map(taints, alias.bindings.key(name), taint);
                        }
                    }
                    _ => {}
                }
            }
            Statement::Guarded(_, body)
            | Statement::Block(body)
            | Statement::SyncBlock(body)
            | Statement::Defer(body)
            | Statement::Mutex(body) => {
                collect_taint_stmts(body, alias, return_carriers, taints);
            }
            Statement::Foreach {
                item, list, body, ..
            } => {
                if let key @ OriginKey::Scoped(_) = alias.bindings.key(item) {
                    let origins = expr_taint(
                        list,
                        &TaintCtx {
                            alias,
                            taints,
                            return_carriers,
                        },
                    );
                    merge_taint_map(taints, key, origins);
                }
                collect_taint_stmts(body, alias, return_carriers, taints);
            }
            _ => {}
        }
    }
}

/// Write offsets observed through one pointer alias. `None` in the set means a
/// dynamic index whose overlap cannot be excluded.
fn alias_write_offsets(
    body: &[Statement],
    aliases: &HashMap<String, AliasInfo>,
) -> HashMap<String, BTreeSet<Option<i64>>> {
    let mut writes: HashMap<String, BTreeSet<Option<i64>>> = HashMap::new();
    crate::ast::visit::walk_assign_pairs(body, &mut |lhs, _| {
        let access = match lhs {
            Expr::Index(base, index) => match base.as_ref() {
                Expr::Identifier(name) if aliases.contains_key(name) => {
                    let offset = aliases[name]
                        .offset
                        .and_then(|b| b.checked_add(integer_literal(index)?));
                    Some((name.clone(), offset))
                }
                _ => None,
            },
            Expr::Deref(ptr) => match ptr.as_ref() {
                Expr::Identifier(name) if aliases.contains_key(name) => {
                    Some((name.clone(), aliases[name].offset))
                }
                _ => None,
            },
            _ => None,
        };
        if let Some((name, offset)) = access {
            writes.entry(name).or_default().insert(offset);
        }
    });
    writes
}

fn same_root(a: &PlaceRoot, b: &PlaceRoot) -> bool {
    match (a, b) {
        (PlaceRoot::Local(x), PlaceRoot::Local(y))
        | (PlaceRoot::Global(x), PlaceRoot::Global(y)) => x == y,
        (PlaceRoot::Param(x), PlaceRoot::Param(y)) => x == y,
        (PlaceRoot::Heap(x), PlaceRoot::Heap(y)) => x == y,
        (PlaceRoot::External(x), PlaceRoot::External(y)) => x == y,
        // Two fully unresolved roots are conservatively treated as the same
        // possible storage; distinct named roots are separate evidence.
        (PlaceRoot::Unknown, PlaceRoot::Unknown) => true,
        _ => false,
    }
}

fn check_overlapping_aliases(
    body: &[Statement],
    aliases: &HashMap<String, AliasInfo>,
) -> Vec<TypeError> {
    let writes = alias_write_offsets(body, aliases);
    let mut names: Vec<&String> = writes.keys().collect();
    names.sort();
    let names = names.as_slice();
    (0..names.len())
        .flat_map(|i| ((i + 1)..names.len()).map(move |j| (names[i], names[j])))
        .filter_map(|(a, b)| overlapping_alias_error(a, b, aliases, &writes))
        .collect()
}

fn overlapping_alias_error(
    a: &str,
    b: &str,
    aliases: &HashMap<String, AliasInfo>,
    writes: &HashMap<String, BTreeSet<Option<i64>>>,
) -> Option<TypeError> {
    let (a_info, b_info) = (aliases.get(a)?, aliases.get(b)?);
    if !a_info.mutable || !b_info.mutable || !same_root(&a_info.root, &b_info.root) {
        return None;
    }
    let unknown =
        matches!(a_info.root, PlaceRoot::Unknown) || matches!(b_info.root, PlaceRoot::Unknown);
    if !unknown && !writes_overlap(&writes[a], &writes[b]) {
        return None;
    }
    Some(TypeError::InvalidOperation {
        operation: format!(
            "mutable pointer aliases '{}' and '{}' overlap or may overlap on '{}'",
            a,
            b,
            place_root_label(&a_info.root)
        ),
        type_name: "cannot prove the writes disjoint; use one pointer per region or constant non-overlapping indices".into(),
    })
}

fn place_root_label(root: &PlaceRoot) -> String {
    match root {
        PlaceRoot::Local(name) | PlaceRoot::Global(name) => name.clone(),
        _ => "<unknown>".into(),
    }
}

fn writes_overlap(a: &BTreeSet<Option<i64>>, b: &BTreeSet<Option<i64>>) -> bool {
    if a.contains(&None) || b.contains(&None) {
        return true;
    }
    a.iter().any(|offset| b.contains(offset))
}

fn check_call_aliases(
    body: &[Statement],
    aliases: &HashMap<String, AliasInfo>,
    locals: &HashSet<String>,
    global_types: &HashMap<String, Option<Type>>,
    resources: &crate::analysis::resource_effects::ResourceMap,
) -> Vec<TypeError> {
    let mut errors = Vec::new();
    crate::ast::visit::walk_stmts(body, &mut |expr| {
        let Expr::Call(callee, args, _) = expr else {
            return;
        };
        let written: Vec<usize> = resources.param_writes(callee).into_iter().collect();
        let written = written.as_slice();
        let overlap = (0..written.len())
            .flat_map(|i| ((i + 1)..written.len()).map(move |j| (written[i], written[j])))
            .find_map(|(i, j)| {
                let (a, b) = (args.get(i)?, args.get(j)?);
                let (ra, _) = root_and_offset(a, aliases, locals, global_types);
                let (rb, _) = root_and_offset(b, aliases, locals, global_types);
                same_root(&ra, &rb).then(|| ra)
            });
        if let Some(root) = overlap {
            errors.push(TypeError::InvalidOperation {
                operation: format!(
                    "call to '{}' passes multiple mutable pointers into '{}' that overlap or may overlap",
                    callee,
                    place_root_label(&root)
                ),
                type_name: "the callee writes both parameters; pass disjoint regions or one pointer".into(),
            });
        }
    });
    errors
}

fn check_body(
    params: &[(String, Type)],
    body: &[Statement],
    global_types: &HashMap<String, Option<Type>>,
    resources: &crate::analysis::resource_effects::ResourceMap,
    return_carriers: &HashMap<String, bool>,
) -> Vec<TypeError> {
    let mut bindings = ArmBindings::default();
    let mut locals: HashSet<String> = params.iter().map(|(n, _)| n.clone()).collect();
    collect_local_names(body, &mut locals);
    // Expression blocks carry their own statements. The AST walker visits
    // each nested block once, including blocks inside returned match arms.
    crate::ast::visit::walk_stmts(body, &mut |expr| bindings.index(expr));
    let aliases = collect_aliases(body, params, &locals, global_types);
    let alias_ctx = AliasCtx {
        bindings: &bindings,
        aliases: &aliases,
        locals: &locals,
        global_types,
    };
    let taints = collect_taints(body, alias_ctx, return_carriers);
    let taint_ctx = TaintCtx {
        alias: alias_ctx,
        taints: &taints,
        return_carriers,
    };
    let mut errors = Vec::new();
    errors.extend(check_escapes(params, body, &taint_ctx));
    errors.extend(check_overlapping_aliases(body, &aliases));
    errors.extend(check_call_aliases(
        body,
        &aliases,
        &locals,
        global_types,
        resources,
    ));
    errors
}
