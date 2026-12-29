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

mod overlap;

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
    params: &[(String, Type)],
    body: &[Statement],
    global_types: &HashMap<String, Option<Type>>,
    resources: &crate::analysis::resource_effects::ResourceMap,
    return_carriers: &HashMap<String, bool>,
) -> Vec<TypeError> {
    // 2026-12-29: let all three early checks borrow the same declarations.
    // Replace this standalone owner once the checker supplies a checked callable.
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
    let body = crate::hir::lower_body_statements(body);
    let uses = crate::hir::fact_layer::body_bindings(params, &body);
    let mut errors = Vec::new();
    if escape {
        errors.extend(escapes::check(params, &body, &uses, return_carriers));
    }
    errors.extend(overlap::check(
        params,
        &body,
        &uses,
        global_types,
        resources,
    ));
    errors
}
