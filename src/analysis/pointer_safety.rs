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

use crate::analysis::resource_effects::{
    ResourceEffects, declaration_effects,
    declarations::{CallableInfo, Declarations, Source, Target},
    global_bindings, pointer_like_type as is_pointer_type,
};
use crate::ast::{Expr, TopLevel, Type};
use crate::errors::TypeError;
use crate::hir::{
    HirCallable,
    expr::HirExprKind as E,
    fact_layer::BodyBindings,
    ids::{CheckedCalls, DefId, Dispatch, IdSupply, NodeId},
};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

mod function_values;
pub(super) mod overlap;
type Edits = Vec<(usize, Vec<crate::ast::Statement>)>;

/// Full program check invoked by the typechecker after body checking.
pub fn check(items: &[TopLevel]) -> Vec<TypeError> {
    check_revision(items, CheckedCalls::default(), None)
}

/// Return None only after applying a checked edit. The caller must
/// typecheck the new revision before consuming any dispatch evidence.
pub(crate) fn check_selected(
    items: &mut [TopLevel],
    checked: CheckedCalls,
    allow_edits: bool,
) -> Option<Vec<TypeError>> {
    let mut edits = Vec::new();
    let errors = check_revision(items, checked, allow_edits.then_some(&mut edits));
    if edits.is_empty() {
        return Some(errors);
    }
    function_values::apply(items, edits);
    None
}

fn check_revision(
    items: &[TopLevel],
    checked: CheckedCalls,
    edits: Option<&mut Edits>,
) -> Vec<TypeError> {
    let globals = global_bindings(items)
        .into_iter()
        .map(|(name, ty)| (name.to_owned(), ty.cloned()))
        .collect();
    // One supply for this pre-guard revision. Reserve declaration identities
    // even for skipped bodies. Never reuse them after a Typed edit.
    let mut ids = IdSupply::checked(checked);
    let declarations = Declarations::new(items, &mut ids);
    let mut bodies = prepare_bodies(&declarations, &mut ids, &globals, false);
    if let Some(edits) = edits {
        edits.extend(bodies.values_mut().filter_map(|b| b.rewrite.take()));
        if !edits.is_empty() {
            return Vec::new();
        }
    }
    let effects = declaration_effects(&declarations, &globals, &HashSet::new(), &bodies);
    let fresh = bodies
        .iter()
        .filter(|(_, body)| returns_fresh(&body.callable, &body.bindings))
        .map(|(id, _)| *id)
        .collect();
    let summaries = Summaries {
        fresh,
        declarations,
        effects,
        globals,
    };
    let mut errors = Vec::new();
    for PreparedBody {
        callable,
        bindings,
        escape,
        sites,
        ..
    } in bodies.into_values()
    {
        let calls = sites
            .into_iter()
            .map(|(node, site)| (node, summaries.instantiate(site)))
            .collect();
        if escape {
            errors.extend(escapes::check(&callable, &bindings.uses, &calls));
        }
        errors.extend(overlap::check(
            &callable,
            &bindings.uses,
            &summaries.globals,
            &calls,
        ));
    }
    errors
}

struct Summaries<'a> {
    fresh: BTreeSet<DefId>,
    declarations: Declarations<'a>,
    effects: BTreeMap<DefId, ResourceEffects>,
    globals: HashMap<String, Option<Type>>,
}

#[derive(Default)]
struct CallEffects {
    carries: bool,
    fresh: bool,
    writes: BTreeSet<usize>,
}
type Calls = BTreeMap<NodeId, CallEffects>;

#[derive(Default)]
struct Site {
    indirect: Option<Vec<Type>>,
    targets: Vec<Target>,
    arity: usize,
    unknown: bool,
}

fn callback<'a>(
    id: NodeId,
    callee: &str,
    bindings: &'a BodyBindings,
    globals: &'a HashMap<String, Option<Type>>,
    ids: &'a IdSupply,
) -> Option<&'a [Type]> {
    if let Some(Dispatch::Indirect(params)) = ids.dispatch(id) {
        return Some(params);
    }
    if let Some(Some(key)) = bindings.shadowed.get(&id) {
        return bindings.functions.get(key).map(Vec::as_slice);
    }
    match globals.get(callee)?.as_ref()? {
        Type::Function(params, _) => Some(params),
        _ => None,
    }
}

fn call_sites(
    ids: &IdSupply,
    callable: &HirCallable,
    bindings: &BodyBindings,
    declarations: &Declarations<'_>,
    globals: &HashMap<String, Option<Type>>,
) -> BTreeMap<NodeId, Site> {
    let mut sites = BTreeMap::new();
    crate::hir::walk::walk_body(&callable.body.statements, &mut |expr| {
        let site = match &expr.kind {
            E::Call { callee, args, .. } => {
                let indirect = callback(expr.id, callee, bindings, globals, ids);
                let shadowed = indirect.is_some()
                    || bindings.shadowed.contains_key(&expr.id)
                    || globals.contains_key(callee);
                let targets = if shadowed {
                    Vec::new()
                } else {
                    declarations.direct(callable.id, callee, args.len())
                };
                Site {
                    unknown: shadowed || (targets.is_empty() && opaque_return(callee)),
                    targets,
                    arity: args.len(),
                    indirect: indirect.map(<[Type]>::to_vec),
                }
            }
            E::MethodCall {
                receiver,
                name,
                args,
                ..
            } => {
                let selected = match ids.dispatch(expr.id) {
                    Some(Dispatch::Member {
                        owner,
                        params,
                        offset,
                    }) => declarations.selected_member(name, owner, params, *offset),
                    _ => None,
                };
                let owner = bindings.receiver_owner(receiver, globals);
                let unknown = selected.is_none() && owner.is_none();
                let targets = selected
                    .map(|target| vec![target])
                    .unwrap_or_else(|| declarations.method(callable.id, owner, name, args.len()));
                let unknown = unknown || targets.is_empty();
                Site {
                    targets,
                    arity: args.len(),
                    unknown,
                    indirect: None,
                }
            }
            _ => return,
        };
        sites.insert(expr.id, site);
    });
    sites
}

impl Summaries<'_> {
    fn instantiate(&self, site: Site) -> CallEffects {
        let Site {
            targets,
            arity,
            unknown,
            indirect,
        } = site;
        let mut result = CallEffects {
            carries: unknown,
            fresh: !unknown
                && !targets.is_empty()
                && targets.iter().all(|t| self.fresh.contains(&t.id)),
            writes: indirect
                .into_iter()
                .flatten()
                .enumerate()
                .filter_map(|(i, ty)| is_mutable_pointer_type(&ty).then_some(i))
                .collect(),
        };
        for target in targets {
            let d = self.declarations.get(target.id);
            result.carries |= match d.source {
                Source::Definition(d) => outputs_may_carry_pointer(&d.outputs, &d.output_type),
                Source::Transaction(t) => outputs_may_carry_pointer(&t.outputs, &t.output_type),
            };
            let writes = &self.effects[&target.id].param_writes;
            result
                .writes
                .extend((0..arity).filter(|i| writes.contains(&d.formal(i + target.offset))));
        }
        result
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

fn opaque_return(name: &str) -> bool {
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

pub(super) struct PreparedBody {
    pub callable: HirCallable,
    pub bindings: BodyBindings,
    escape: bool,
    rewrite: Option<(usize, Vec<crate::ast::Statement>)>,
    sites: BTreeMap<NodeId, Site>,
}

impl PreparedBody {
    pub(super) fn direct_target(&self, site: NodeId) -> Option<DefId> {
        let call = self.sites.get(&site)?;
        match call.targets.as_slice() {
            [target] if !call.unknown && call.indirect.is_none() && target.offset == 0 => {
                Some(target.id)
            }
            _ => None,
        }
    }
}

pub(super) fn prepare_bodies(
    declarations: &Declarations<'_>,
    ids: &mut IdSupply,
    globals: &HashMap<String, Option<Type>>,
    regions: bool,
) -> BTreeMap<DefId, PreparedBody> {
    declarations
        .entries
        .iter()
        .filter_map(|source| {
            Some((
                source.id,
                prepare_body(
                    source,
                    ids,
                    declarations,
                    globals,
                    regions && !source.member,
                )?,
            ))
        })
        .collect()
}

fn prepare_body(
    source: &CallableInfo<'_>,
    ids: &mut IdSupply,
    declarations: &Declarations<'_>,
    globals: &HashMap<String, Option<Type>>,
    regions: bool,
) -> Option<PreparedBody> {
    let (params, body) = (source.params, source.body);
    let mut escape = params.iter().any(|(_, ty)| is_pointer_type(ty));
    let mut overlap = params
        .iter()
        .any(|(_, ty)| matches!(ty, Type::Function(..)));
    let mut allocates = false;
    crate::ast::visit::walk_stmts(body, &mut |expr| match expr {
        Expr::Identifier(name) if globals.contains_key(name) || declarations.has_name(name) => {
            overlap = true
        }
        Expr::AddrOf(_) => escape = true,
        Expr::Call(name, ..) if matches!(name.as_str(), "Malloc#" | "Calloc#") => allocates = true,
        Expr::Block(_) => overlap = true,
        Expr::Call(name, _, _) if !name.ends_with('#') => {
            overlap |= declarations.has_pointer_inputs(name)
                || globals.contains_key(name)
                || !declarations.has_name(name)
        }
        Expr::MethodCall(..) => overlap = true,
        _ => {}
    });
    crate::ast::visit::walk_assign_pairs(body, &mut |lhs, _| {
        overlap |= !matches!(lhs, Expr::Identifier(_));
    });
    if !regions && !escape && !overlap && !allocates {
        return None;
    }
    let mut callable = source.lower(ids);
    let mut bindings = crate::hir::fact_layer::body_bindings(&callable);
    let aliases = function_values::Aliases::discover(&callable, &mut bindings, declarations);
    let rewrite = aliases
        .rewrite(source, &mut callable, &bindings, declarations)
        .map(|body| (source.item_index, body));
    if rewrite.is_some() {
        bindings = crate::hir::fact_layer::body_bindings(&callable);
    }
    let sites = call_sites(ids, &callable, &bindings, declarations, globals);
    Some(PreparedBody {
        rewrite,
        sites,
        callable,
        bindings,
        escape,
    })
}

/// 2026-12-29: a newly allocated buffer remains fresh across element
/// initialization. Reject rebinding, earlier exits, hidden blocks and calls
/// until the general ownership proof can account for them.
fn returns_fresh(callable: &HirCallable, bindings: &BodyBindings) -> bool {
    use crate::hir::{HirValueKey as Key, stmt::HirStmtKind as S};
    if !matches!(callable.result, Some(Type::Ptr(_))) {
        return false;
    }
    let Some((last, prefix)) = callable.body.statements.split_last() else {
        return false;
    };
    let (S::Term(Some(value)) | S::Tail(value)) = &last.kind else {
        return false;
    };
    if prefix.is_empty() {
        return fresh_allocation(value);
    }
    let Some(Key::Let {
        statement,
        binding: 0,
    }) = bindings.uses.get(&value.id)
    else {
        return false;
    };
    let Some((first, rest)) = prefix.split_first() else {
        return false;
    };
    let S::Let {
        expr: Some(init),
        names,
        modifiers,
        ..
    } = &first.kind
    else {
        return false;
    };
    first.id == *statement
        && names.len() <= 1
        && modifiers.is_empty()
        && fresh_allocation(init)
        && initialization_only(rest, *statement, bindings)
}

fn fresh_allocation(expr: &crate::hir::expr::HirExpr) -> bool {
    match &expr.kind {
        E::Cast {
            inner,
            to: Type::Ptr(_),
            ..
        } => fresh_allocation(inner),
        E::Call { callee, args, .. } => {
            matches!(callee.as_str(), "Malloc#" | "Calloc#") && args.iter().all(simple_value)
        }
        _ => false,
    }
}

fn simple_value(expr: &crate::hir::expr::HirExpr) -> bool {
    let mut simple = true;
    crate::hir::walk::walk_expr(expr, &mut |e| {
        simple &= matches!(
            e.kind,
            E::Literal(_) | E::Identifier(_) | E::Binary { .. } | E::Unary { .. } | E::Range { .. }
        );
    });
    simple
}

fn initialization_only(
    body: &[crate::hir::stmt::HirStmt],
    decl: NodeId,
    bindings: &BodyBindings,
) -> bool {
    use crate::hir::{HirValueKey as Key, stmt::HirStmtKind as S};
    body.iter().all(|stmt| match &stmt.kind {
        S::Foreach { list, body, .. } => {
            simple_value(list) && initialization_only(body, decl, bindings)
        }
        S::Assign(lhs, rhs) => {
            let E::Index(base, index) = &lhs.kind else {
                return false;
            };
            bindings.uses.get(&base.id)
                == Some(&Key::Let {
                    statement: decl,
                    binding: 0,
                })
                && simple_value(index)
                && simple_value(rhs)
        }
        _ => false,
    })
}
