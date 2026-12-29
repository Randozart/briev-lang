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
use crate::hir::{HirCallable, HirCallableKind, ids::IdSupply, lower};
use std::collections::{BTreeSet, HashMap, HashSet};

mod overlap;

/// Full program check invoked by the typechecker after body checking.
pub fn check(items: &[TopLevel]) -> Vec<TypeError> {
    let global_types = top_level_globals(items);
    let resources = analyze_base_resource_effects(items, &HashSet::new());
    let callables = callables(items);
    let mut carriers = Carriers::new();
    for callable in &callables {
        let (name, summary) = callable.summary();
        carriers.entry(name).or_default().push(summary);
    }
    // One supply for this pre-guard revision. Never reuse its IDs after a
    // Typed edit or guard elimination. Skip lowering bodies with no obligations.
    let mut ids = IdSupply::default();
    let mut errors = Vec::new();
    for callable in &callables {
        errors.extend(check_body(
            callable,
            &mut ids,
            &global_types,
            &resources,
            &carriers,
        ));
    }
    errors
}

// Keep all candidates until call resolution supplies a unique declaration.
// Returning the last declaration's summary can erase a local address.
type Carriers<'a> = HashMap<&'a str, Vec<ReturnSummary>>;

struct ReturnSummary {
    arity: usize,
    variadic: bool,
    may_carry_pointer: bool,
}

enum Callable<'a> {
    Definition(&'a crate::ast::Definition),
    Transaction(&'a crate::ast::Transaction),
}

impl Callable<'_> {
    fn inputs(&self) -> (&[(String, Type)], &[Statement]) {
        match self {
            Self::Definition(d) => (&d.parameters, &d.body),
            Self::Transaction(t) => (&t.parameters, &t.body),
        }
    }

    fn summary(&self) -> (&str, ReturnSummary) {
        let (name, outputs, result, variadic) = match self {
            Self::Definition(d) => (
                &d.name,
                &d.outputs,
                &d.output_type,
                d.variadic_param.is_some(),
            ),
            Self::Transaction(t) => (
                &t.name,
                &t.outputs,
                &t.output_type,
                t.variadic_param.is_some(),
            ),
        };
        (
            name,
            ReturnSummary {
                arity: self.inputs().0.len(),
                variadic,
                may_carry_pointer: outputs_may_carry_pointer(outputs, result),
            },
        )
    }

    fn lower(&self, ids: &mut IdSupply) -> HirCallable {
        match self {
            Self::Definition(d) => {
                lower::lower_definition(d, HirCallableKind::Defn, false, None, ids)
            }
            Self::Transaction(t) => {
                lower::lower_transaction(t, HirCallableKind::Transaction, false, None, ids)
            }
        }
    }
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

fn call_may_carry_pointer(name: &str, arity: usize, carriers: &Carriers<'_>) -> bool {
    if let Some(candidates) = carriers.get(name) {
        let mut matches = candidates
            .iter()
            .filter(|c| c.arity == arity || c.variadic)
            .peekable();
        // A missing arity is an unresolved call, never a scalar proof.
        return matches.peek().is_none() || matches.any(|c| c.may_carry_pointer);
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
        TopLevel::Definition(d) => out.push(Callable::Definition(d)),
        TopLevel::Transaction(t) => out.push(Callable::Transaction(t)),
        TopLevel::SyncGroup { item, .. } => push_item_callables(item, out),
        TopLevel::Export(export) => push_item_callables(&export.inner, out),
        TopLevel::Cell(cell) => {
            out.extend(cell.transactions.iter().map(Callable::Transaction));
            out.extend(cell.definitions.iter().map(Callable::Definition));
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

mod escapes;

fn check_body(
    source: &Callable<'_>,
    ids: &mut IdSupply,
    global_types: &HashMap<String, Option<Type>>,
    resources: &crate::analysis::resource_effects::ResourceMap,
    return_carriers: &Carriers<'_>,
) -> Vec<TypeError> {
    let (params, body) = source.inputs();
    let mut escape = params.iter().any(|(_, ty)| is_pointer_type(ty));
    let mut overlap = false;
    crate::ast::visit::walk_stmts(body, &mut |expr| match expr {
        Expr::AddrOf(_) => escape = true,
        Expr::Block(_) => overlap = true,
        Expr::Call(name, args, _) if args.len() > 1 => {
            overlap |= resources.param_writes(name).len() > 1;
        }
        _ => {}
    });
    crate::ast::visit::walk_assign_pairs(body, &mut |lhs, _| {
        overlap |= !matches!(lhs, Expr::Identifier(_));
    });
    if !escape && !overlap {
        return Vec::new();
    }
    let callable = source.lower(ids);
    let uses = crate::hir::fact_layer::body_bindings(&callable);
    let mut errors = Vec::new();
    if escape {
        errors.extend(escapes::check(&callable, &uses, return_carriers));
    }
    errors.extend(overlap::check(&callable, &uses, global_types, resources));
    errors
}
