// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//! AST -> typed HIR skeleton lowering. H0b lowers callable bodies
//! structurally; type resolution and normalization are H1.

use super::expr::{HirExpr, HirExprKind, HirLiteral, HirMatchArm};
use super::ids::{DefId, IdSupply, Span};
use super::pattern::{HirPattern, HirPatternKind};
use super::program::{
    HirBody, HirBoundary, HirCallable, HirCallableKind, HirCastDirection, HirCastEdge, HirContract,
    HirEnumVariant, HirField, HirForeign, HirFromSpec, HirGlobal, HirInit, HirOutput, HirParam,
    HirProgram, HirProtocol, HirProtocolOp, HirTypeDef, HirTypeDefKind, HirWatchdog,
    HirWatchdogOnFire, ThreadPin,
};
use super::stmt::{HirStmt, HirStmtKind, HirStmtMatchArm};
use crate::ast::{
    Annotation, Contract, Definition, Expr, FromSpec, MatchArm, OutputType, Pattern, Statement,
    StmtMatchArm, TopLevel, Transaction, Type,
};

pub fn lower_program(items: &[TopLevel]) -> HirProgram {
    lower_program_recording(items, None)
}

/// Pair HIR callables with the top-level item that produced them, scoped to
/// this AST revision. Member-producing items can have multiple callables.
pub(crate) fn lower_program_with_callable_origins(
    items: &[TopLevel],
) -> (HirProgram, Vec<std::ops::Range<usize>>) {
    let mut origins = Vec::with_capacity(items.len());
    let program = lower_program_recording(items, Some(&mut origins));
    (program, origins)
}

#[cfg(test)]
thread_local! {
    pub(crate) static PROGRAM_LOWERINGS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn lower_program_recording(
    items: &[TopLevel],
    mut origins: Option<&mut Vec<std::ops::Range<usize>>>,
) -> HirProgram {
    #[cfg(test)]
    PROGRAM_LOWERINGS.with(|count| count.set(count.get() + 1));
    let mut ids = IdSupply::default();
    let mut callables = Vec::new();
    let mut type_defs = Vec::new();
    let mut globals = Vec::new();
    let mut always_stateful = Vec::new();
    let mut foreign = Vec::new();
    let mut protocols = Vec::new();
    let mut constants = Vec::new();
    let mut const_exprs = Vec::new();
    let mut const_types = Vec::new();
    let mut inits = Vec::new();
    let mut protocol_binding_fns = Vec::new();
    let mut trigger_names = Vec::new();
    let mut trigger_bindings = Vec::new();
    let mut type_names = Vec::new();
    let mut static_struct_names = Vec::new();
    let mut trait_names = Vec::new();
    let mut cell_names = Vec::new();
    let mut trait_functions: Vec<(String, Vec<String>)> = Vec::new();
    let mut participations = Vec::new();
    let mut hold_laws = Vec::new();
    let mut data_tables = Vec::new();
    let mut budgets = Vec::new();
    let has_triggers;
    {
        let mut out = LowerOutputs {
            callables: &mut callables,
            types: &mut type_defs,
            globals: &mut globals,
            foreign: &mut foreign,
            protocols: &mut protocols,
            constants: &mut constants,
            const_exprs: &mut const_exprs,
            const_types: &mut const_types,
            inits: &mut inits,
            protocol_binding_fns: &mut protocol_binding_fns,
            trigger_names: &mut trigger_names,
            trigger_bindings: &mut trigger_bindings,
            type_names: &mut type_names,
            static_struct_names: &mut static_struct_names,
            trait_names: &mut trait_names,
            cell_names: &mut cell_names,
            trait_functions: &mut trait_functions,
            always_stateful: &mut always_stateful,
            participations: &mut participations,
            hold_laws: &mut hold_laws,
            data_tables: &mut data_tables,
            budgets: &mut budgets,
            has_triggers: false,
        };
        for (top_index, item) in items.iter().enumerate() {
            let ctx = ItemCtx {
                exported: false,
                export_symbol: None,
                top_index,
            };
            let start = out.callables.len();
            lower_item(item, ctx, &mut ids, &mut out);
            if let Some(origins) = origins.as_mut() {
                origins.push(start..out.callables.len());
            }
        }
        has_triggers = out.has_triggers;
    }
    HirProgram {
        callables,
        type_defs,
        globals,
        foreign,
        protocols,
        constants,
        const_exprs,
        const_types,
        inits,
        protocol_binding_fns,
        trigger_names,
        trigger_bindings,
        type_names,
        static_struct_names,
        trait_names,
        cell_names,
        trait_functions,
        always_stateful,
        participations,
        hold_laws,
        data_tables,
        budgets,
        has_triggers,
    }
}

struct LowerOutputs<'a> {
    callables: &'a mut Vec<HirCallable>,
    types: &'a mut Vec<HirTypeDef>,
    globals: &'a mut Vec<HirGlobal>,
    foreign: &'a mut Vec<HirForeign>,
    protocols: &'a mut Vec<HirProtocol>,
    constants: &'a mut Vec<String>,
    const_exprs: &'a mut Vec<(String, HirExpr)>,
    const_types: &'a mut Vec<(String, Type)>,
    inits: &'a mut Vec<HirInit>,
    protocol_binding_fns: &'a mut Vec<String>,
    trigger_names: &'a mut Vec<String>,
    trigger_bindings: &'a mut Vec<String>,
    type_names: &'a mut Vec<String>,
    static_struct_names: &'a mut Vec<String>,
    trait_names: &'a mut Vec<String>,
    cell_names: &'a mut Vec<String>,
    trait_functions: &'a mut Vec<(String, Vec<String>)>,
    always_stateful: &'a mut Vec<String>,
    participations: &'a mut Vec<super::program::HirParticipation>,
    hold_laws: &'a mut Vec<super::program::HirHoldLaw>,
    data_tables: &'a mut Vec<super::program::HirDataTable>,
    budgets: &'a mut Vec<super::program::HirBudget>,
    has_triggers: bool,
}

/// Cast-edge / cross-op bindings named by a protocol definition (emission
/// roots; mirrors the AST index).
/// Lower one `proto` into a `HirProtocol` **and** keep its binding-fn names for
/// the liveness consumer (2026-11-16, H1).
fn lower_protocol_item_full(pd: &crate::ast::top::ProtocolDef, out: &mut LowerOutputs<'_>) {
    let mut casts = Vec::new();
    for edge in &pd.cast_edges {
        let Some(binding) = &edge.binding else {
            continue;
        };
        let direction = match edge.direction {
            crate::ast::CastDirection::CastTo => HirCastDirection::To,
            crate::ast::CastDirection::CastFrom => HirCastDirection::From,
        };
        casts.push(HirCastEdge {
            direction,
            target_category: edge.target_category.clone(),
            target_variant: edge.target_variant.clone(),
            binding: binding.fn_name.clone(),
            // 2026-11-17 (S4): carry the authority marker (SPEC §8.7) so the
            // audit can tell a trusted lane from a derived one.
            trusted_axiom: edge.trusted_axiom,
        });
    }
    // 2026-11-17 (S4): op bindings were dropped here (`ops = Vec::new()`), so
    // the audit had to count every proto as unsupported. Lower them: the op
    // name + the binding fn from `impl_args` (the same fn the liveness walk
    // already extracts via `collect_binding_fns` below). Declarative ops
    // (no `impl_args`) carry an empty binding — they bind no runtime function.
    let ops: Vec<HirProtocolOp> = pd.cross_ops.iter().map(lower_protocol_op).collect();
    // 2026-11-18 (W3): lower the protocol-level contract. Reuses
    // `lower_contract` (the same fn `HirCallable` uses) so pre/post/
    // watchdog lower identically. A fresh IdSupply scoped to the contract's
    // expressions — protocols are not callables, so no def/node ids are
    // allocated here; the ids are internal to the HIR tree.
    let contract = pd.contract.as_ref().map(|c| {
        let mut ids = IdSupply::default();
        lower_contract(c, &mut ids)
    });
    out.protocols.push(HirProtocol {
        name: pd.name.clone(),
        category: pd.category.clone(),
        casts,
        ops,
        // 2026-11-18 (W3): the contract is now fully represented in HIR.
        // `has_unrepresentable_contract` is true only when the AST declares
        // a contract the lowering could not represent (currently impossible
        // — `lower_contract` handles every `Contract` shape the parser
        // produces).
        has_unrepresentable_contract: pd.contract.is_some() && contract.is_none(),
        contract,
    });
    lower_protocol_bindings(pd, out);
}

/// One op binding from a protocol definition. Declarative ops (no
/// `impl_args`) carry an empty binding — they bind no runtime function, so
/// there is no emission root to name.
fn lower_protocol_op(op: &crate::ast::OperatorDef) -> HirProtocolOp {
    HirProtocolOp {
        op: op.op.clone(),
        binding: op_binding_name(op).unwrap_or_default(),
        // 2026-11-17 (S4): carry the authority marker (SPEC §8.8) so the
        // audit can distinguish trusted from derived ops.
        trusted_axiom: op.trusted_axiom,
    }
}

/// The runtime binding fn named by an op's `impl_args` (`None` for declarative
/// ops, which bind no function). Mirrors `defn_liveness::collect_binding_fns`
/// (identifier / single-identifier-list / marker-list forms) but returns the
/// first fn name rather than appending to a shared set.
fn op_binding_name(op: &crate::ast::OperatorDef) -> Option<String> {
    use crate::ast::PropertyValue;
    let Some(pv) = &op.impl_args else {
        return None;
    };
    match pv {
        PropertyValue::Identifier(name) => Some(name.clone()),
        PropertyValue::List(items) => items.iter().find_map(|v| match v {
            PropertyValue::Identifier(name) => Some(name.clone()),
            _ => None,
        }),
        _ => None,
    }
}

fn lower_protocol_bindings(pd: &crate::ast::top::ProtocolDef, out: &mut LowerOutputs<'_>) {
    for edge in &pd.cast_edges {
        if let Some(b) = &edge.binding {
            out.protocol_binding_fns.push(b.fn_name.clone());
        }
    }
    for op in &pd.cross_ops {
        if let Some(pv) = &op.impl_args {
            crate::analysis::defn_liveness::collect_binding_fns(pv, out.protocol_binding_fns);
        }
    }
}

/// TypeDef members (owner-qualified) plus the type declaration itself.
fn lower_typedef_item(
    td: &crate::ast::TypeDef,
    ids: &mut IdSupply,
    out: &mut LowerOutputs<'_>,
    top_index: usize,
) {
    for member in &td.body.members {
        match member {
            TopLevel::Definition(d) => {
                let mut c = lower_definition(d, HirCallableKind::MemberDefn, false, None, ids);
                c.owner = Some(td.name.clone());
                out.callables.push(c);
            }
            TopLevel::Transaction(t) => {
                let mut c =
                    lower_transaction(t, HirCallableKind::MemberTransaction, false, None, ids);
                c.owner = Some(td.name.clone());
                out.callables.push(c);
            }
            _ => {}
        }
    }
    if let Some(decl) = lower_type_def(td, ids, top_index) {
        out.types.push(decl);
    }
}

/// Impl members: type-qualified (`Type::member`) keys used by needs_state.
/// `isr<mech> handler @ vector: name(params) [pre][post] { body }` — lowered
/// as a transaction-shaped callable so liveness walks its body edges; the
/// `is_isr` flag roots it (the AST roots the handler name directly).
fn lower_isr_handler(h: &crate::ast::top::IsrHandler, ids: &mut IdSupply) -> HirCallable {
    let contract = lower_contract(&h.contract, ids);
    let id = ids.def();
    let mut c = lower_callable(
        ids,
        CallableLowerSpec {
            id,
            name: &h.name,
            kind: HirCallableKind::IsrHandler,
            contract: Some(contract),
            is_reactive: false,
            is_async: false,
            parameters: &h.params,
            type_params: Vec::new(),
            variadic: false,
            result: None,
            output_list: Vec::new(),
            outputs: None,
            body: &h.body,
            span: Some(h.span),
            exported: false,
            export_symbol: None,
            modifiers: Vec::new(),
            thread_pin: None,
        },
    );
    c.is_isr = true;
    c
}

fn lower_impl_item(imp: &crate::ast::top::ImplDef, ids: &mut IdSupply, out: &mut LowerOutputs<'_>) {
    for f in &imp.functions {
        if f.body.is_empty() {
            continue;
        }
        let mut c = lower_definition(f, HirCallableKind::MemberDefn, false, None, ids);
        c.owner = Some(imp.target.clone());
        c.is_impl_fn = true;
        out.callables.push(c);
    }
}

/// Trait defaults are indexed by BARE name plus the requirement-slot table.
fn lower_trait_item(
    tr: &crate::ast::top::TraitDef,
    ids: &mut IdSupply,
    out: &mut LowerOutputs<'_>,
) {
    if !out.trait_functions.iter().any(|(n, _)| n == &tr.name) {
        out.trait_functions.push((
            tr.name.clone(),
            tr.functions.iter().map(|d| d.name.clone()).collect(),
        ));
    }
    for f in &tr.functions {
        if f.body.is_empty() {
            continue;
        }
        let mut c = lower_definition(f, HirCallableKind::MemberDefn, false, None, ids);
        c.owner = Some(tr.name.clone());
        c.trait_default = true;
        out.callables.push(c);
    }
}

/// Per-item lowering context: export wrapper state and the top-level item
/// position (the `declaration_order` source for type declarations).
#[derive(Clone, Default)]
struct ItemCtx {
    exported: bool,
    export_symbol: Option<String>,
    top_index: usize,
}

/// `sync<domains>`: lower the inner item and tag its callables with the
/// domains (effective_txns parity).
struct SyncGroupCtx<'a> {
    item: &'a TopLevel,
    domains: &'a [String],
    item_ctx: ItemCtx,
}

fn lower_sync_group(ctx: &SyncGroupCtx<'_>, ids: &mut IdSupply, out: &mut LowerOutputs<'_>) {
    let before = out.callables.len();
    lower_item(ctx.item, ctx.item_ctx.clone(), ids, out);
    for c in &mut out.callables[before..] {
        c.sync_domains = ctx.domains.to_vec();
    }
}

/// Top-level `let` → state-field leaf global (`exported` records the marker;
/// the storage classification refuses to call an exported symbol plain).
fn lower_global_statement(
    stmt: &crate::ast::Statement,
    ids: &mut IdSupply,
    out: &mut LowerOutputs<'_>,
) {
    let crate::ast::Statement::Let {
        name,
        names,
        ty,
        expr,
        modifiers,
        ..
    } = stmt
    else {
        return;
    };
    let declared_storage = modifiers.iter().find_map(|m| match m.name.as_str() {
        "state" => Some("state".to_string()),
        "plain" => Some("plain".to_string()),
        _ => None,
    });
    out.globals.push(HirGlobal {
        node: ids.node(),
        item: ids.item(),
        name: name.clone(),
        names: names.clone(),
        ty: ty.clone(),
        expr: expr.as_ref().map(|e| lower_expr(e, ids)),
        declared_storage,
        is_state_decl: false,
        modifiers: modifiers.iter().map(|m| m.name.clone()).collect(),
        annotations: modifiers
            .iter()
            .map(|m| (m.name.clone(), m.value.as_ref().map(|v| lower_expr(v, ids))))
            .collect(),
        span: None,
    });
}

/// Lower an exported top-level `let` into `globals` as a state declaration.
/// An exported let is host-visible storage and is never plain (the AST
/// `classify_plain_lets` 2026-11-17 refuses to call it plain, and
/// `export_abi::index_program` registers it in `state_fields` unconditionally).
/// Marking it `is_state_decl = true` in HIR makes the HIR plain walk skip it
/// (parity with the AST plain set) while the HIR `needs_state` walk — which
/// does not filter on `is_state_decl` — still counts it as a state field
/// (parity with the AST state set).
fn lower_global_statement_as_state_decl(
    stmt: &crate::ast::Statement,
    ids: &mut IdSupply,
    out: &mut LowerOutputs<'_>,
) {
    let crate::ast::Statement::Let {
        name,
        names,
        ty,
        expr,
        modifiers,
        ..
    } = stmt
    else {
        return;
    };
    let declared_storage = modifiers.iter().find_map(|m| match m.name.as_str() {
        "state" => Some("state".to_string()),
        "plain" => Some("plain".to_string()),
        _ => None,
    });
    out.globals.push(HirGlobal {
        node: ids.node(),
        item: ids.item(),
        name: name.clone(),
        names: names.clone(),
        ty: ty.clone(),
        expr: expr.as_ref().map(|e| lower_expr(e, ids)),
        declared_storage,
        is_state_decl: true,
        modifiers: modifiers.iter().map(|m| m.name.clone()).collect(),
        annotations: modifiers
            .iter()
            .map(|m| (m.name.clone(), m.value.as_ref().map(|v| lower_expr(v, ids))))
            .collect(),
        span: None,
    });
}

/// Top-level `const`: the name set, initializer, and declared type.
fn lower_constant_item(
    c: &crate::ast::top::Constant,
    ids: &mut IdSupply,
    out: &mut LowerOutputs<'_>,
) {
    out.constants.push(c.name.clone());
    out.const_exprs
        .push((c.name.clone(), lower_expr(&c.expr, ids)));
    out.const_types.push((c.name.clone(), c.ty.clone()));
}

/// Top-level `init` declaration.
fn lower_init_item(i: &crate::ast::top::InitDecl, ids: &mut IdSupply, out: &mut LowerOutputs<'_>) {
    out.inits.push(HirInit {
        name: i.name.clone(),
        bound: i.bound.clone(),
        value: i.value.as_ref().map(|e| lower_expr(e, ids)),
        body: lower_body(&i.body, ids),
    });
}

fn lower_item(item: &TopLevel, ctx: ItemCtx, ids: &mut IdSupply, out: &mut LowerOutputs<'_>) {
    let ItemCtx {
        exported,
        export_symbol,
        top_index,
    } = ctx;
    match item {
        TopLevel::Definition(d) => out.callables.push(lower_definition(
            d,
            HirCallableKind::Defn,
            exported,
            export_symbol,
            ids,
        )),
        TopLevel::Transaction(t) => out.callables.push(lower_transaction(
            t,
            HirCallableKind::Transaction,
            exported,
            export_symbol,
            ids,
        )),
        TopLevel::CompileTimeDefn(d) => out.callables.push(lower_definition(
            d,
            HirCallableKind::CompileTimeDefn,
            exported,
            export_symbol,
            ids,
        )),
        TopLevel::CompileTimeTxn(t) => out.callables.push(lower_transaction(
            t,
            HirCallableKind::CompileTimeTxn,
            exported,
            export_symbol,
            ids,
        )),
        TopLevel::Trigger(trg) => {
            out.has_triggers = true;
            if !out.trigger_names.contains(&trg.name) {
                out.trigger_names.push(trg.name.clone());
            }
        }
        TopLevel::Cell(c) => {
            out.cell_names.push(c.name.clone());
        }
        TopLevel::TriggerBinding { name, .. } => {
            if !out.trigger_bindings.contains(name) {
                out.trigger_bindings.push(name.clone());
            }
        }
        TopLevel::ProtocolDef(_) => lower_protocol_item(item, out),
        // 2026-11-05 (H3.4b): `export`/`sync<group>` wrap a callable that the
        // reactor still dispatches; HIR must contain the inner node.
        TopLevel::Export(_) | TopLevel::SyncGroup { .. } => {
            let wrapped = ItemCtx {
                exported,
                export_symbol,
                top_index,
            };
            lower_wrapped_item(item, wrapped, ids, out);
        }
        TopLevel::TypeDef(_) => lower_typedef_top(item, ids, out, top_index),
        // 2026-11-04 (H3.0): impl members are type-qualified (`Type::member`),
        // the keys the needs_state fixpoint and type_stateful_members use.
        TopLevel::Impl(imp) => lower_impl_item(imp, ids, out),
        // Trait defaults are indexed by BARE name (no type qualification), so a
        // default shared by stateful and stateless conformers stays one node.
        TopLevel::Trait(tr) => {
            out.trait_names.push(tr.name.clone());
            lower_trait_item(tr, ids, out)
        }
        TopLevel::IsrHandler(h) => out.callables.push(lower_isr_handler(h, ids)),
        // 2026-11-12 (electronics): participation facts and top-level static
        // laws are electrical inputs; both are inert for other analyses.
        TopLevel::Unpop(_) | TopLevel::ShortCircuit(_) => lower_electrical_item(item, ids, out),
        // 2026-11-12 (electronics full-surface port): data tables and
        // budgets lower through the electrical arm like the laws.
        TopLevel::Data(_) | TopLevel::Budget(_) => lower_electrical_item(item, ids, out),
        TopLevel::HoldLaw(_) if !exported => lower_electrical_item(item, ids, out),
        // 2026-11-04 (H3.0): top-level globals are the state-field leaf set
        // for needs_state/storage_class. `constant` items are deliberately
        // excluded (they lower to immutable loads, not %State).
        //
        // 2026-11-17: exported top-level lets ARE globals. They are
        // host-visible storage the AST-backed registration declares, and the
        // AST `needs_state` analysis counts them as state fields
        // (`export_abi::index_program` registers an exported `Statement::Let`
        // in `state_fields`, complementing the `classify_plain_lets` fix that
        // keeps them out of `plain`). HIR must agree on both sides or the
        // parity gate sees a dissenter; putting them in `globals` while
        // `compute_defn_needs_state` filters them by `!plain` gives the same
        // answer as the AST walk. (An earlier version kept them out of
        // `globals` because the AST side was still stateless at the time —
        // the AST fix and this change land together.)
        //
        // Exported lets lower as `is_state_decl = true` so the HIR plain walk
        // (`classify_plain_lets`) skips them — an exported let is host-visible
        // storage and is never plain (matching the AST `classify_plain_lets`
        // 2026-11-17). The HIR `needs_state` walk does NOT filter on
        // `is_state_decl`, so they are still counted as state fields there,
        // matching `export_abi::index_program` which registers an exported
        // `Statement::Let` in `state_fields` unconditionally. Bare lets keep
        // `is_state_decl = false`: a bare plain let is register-resident SSA
        // and must land in the HIR plain set, and `needs_state` excludes it
        // via the `!plain` filter — exactly the AST behaviour.
        TopLevel::Statement(stmt) => {
            if exported {
                lower_global_statement_as_state_decl(stmt, ids, out);
            } else {
                lower_global_item(item, ids, out);
            }
        }
        TopLevel::StateDecl(_) => lower_global_item(item, ids, out),
        TopLevel::ForeignBinding(_) => lower_foreign_item(item, out),
        TopLevel::Constant(c) => lower_constant_item(c, ids, out),
        TopLevel::Init(i) => lower_init_item(i, ids, out),
        TopLevel::AsmFn(a) => out.always_stateful.push(a.name.clone()),
        TopLevel::BadFn(b) => out.always_stateful.push(b.name.clone()),
        TopLevel::Enum(def) => out.types.push(lower_enum(def, ids, top_index)),
        TopLevel::Obj(def) => out.types.push(lower_object(def, ids, top_index)),
        TopLevel::StaticStruct(def) => {
            out.static_struct_names.push(def.name.clone());
            out.types.push(lower_struct(def, ids, top_index))
        }
        _ => {}
    }
}

fn binding_fns(def: &crate::ast::TypeDef) -> Vec<String> {
    let mut out = Vec::new();
    for op in &def.body.operators {
        if let Some(pv) = &op.impl_args {
            crate::analysis::defn_liveness::collect_binding_fns(pv, &mut out);
        }
    }
    out
}

fn lower_typedef_top(
    item: &TopLevel,
    ids: &mut IdSupply,
    out: &mut LowerOutputs<'_>,
    top_index: usize,
) {
    if let TopLevel::TypeDef(td) = item {
        out.type_names.push(td.name.clone());
        lower_typedef_item(td, ids, out, top_index);
    }
}

/// Lower one `frgn` into a `HirForeign` **and** its `HirBoundary`
/// (2026-11-16, H2).
fn lower_foreign_item(item: &TopLevel, out: &mut LowerOutputs<'_>) {
    if let TopLevel::ForeignBinding(fb) = item {
        let from = match &fb.from {
            FromSpec::Literal(p) => HirFromSpec::Literal(p.to_string_lossy().to_string()),
            FromSpec::CompilerRegistry(name) => HirFromSpec::Registry(name.clone()),
            FromSpec::Protocol(name) => HirFromSpec::Protocol(name.clone()),
            FromSpec::Linked(name) => HirFromSpec::Linked(name.clone()),
        };
        let boundary = HirBoundary {
            from,
            buffer_mode: fb.buffer_mode.clone(),
            precondition: fb.precondition.clone(),
            postcondition: fb.postcondition.clone(),
            error_type: Some(fb.error_type.clone()),
            error_fields: fb.error_fields.clone(),
            is_optional: fb.is_optional,
            is_fire_forget: fb.is_fire_forget,
            is_delivery: fb.is_delivery,
            is_variadic: fb.is_variadic,
        };
        out.foreign.push(HirForeign {
            name: fb
                .briev_name
                .clone()
                .unwrap_or_else(|| fb.foreign_name.clone()),
            link_symbol: fb.foreign_name.clone(),
            params: fb.inputs.clone(),
            param_ownership: fb.param_ownership.clone(),
            ret: fb.success_output.first().map(|(_, t)| t.clone()),
            boundary,
        });
    }
}

fn lower_protocol_item(item: &TopLevel, out: &mut LowerOutputs<'_>) {
    if let TopLevel::ProtocolDef(pd) = item {
        lower_protocol_item_full(pd, out);
    }
}

fn lower_wrapped_item(
    item: &TopLevel,
    ctx: ItemCtx,
    ids: &mut IdSupply,
    out: &mut LowerOutputs<'_>,
) {
    match item {
        TopLevel::Export(export) => {
            let symbol = export
                .export_name
                .clone()
                .or_else(|| item_name(&export.inner));
            let inner = ItemCtx {
                exported: true,
                export_symbol: symbol,
                top_index: ctx.top_index,
            };
            lower_item(&export.inner, inner, ids, out);
        }
        TopLevel::SyncGroup { item, domains } => {
            let sync = SyncGroupCtx {
                item,
                domains,
                item_ctx: ctx,
            };
            lower_sync_group(&sync, ids, out);
        }
        _ => {}
    }
}

fn lower_electrical_item(item: &TopLevel, ids: &mut IdSupply, out: &mut LowerOutputs<'_>) {
    match item {
        TopLevel::Unpop(d) => out.participations.push(super::program::HirParticipation {
            instance: d.instance.clone(),
            shortcircuit: false,
        }),
        TopLevel::ShortCircuit(d) => out.participations.push(super::program::HirParticipation {
            instance: d.instance.clone(),
            shortcircuit: true,
        }),
        TopLevel::HoldLaw(w) => out.hold_laws.push(lower_hold_law(w, ids)),
        // 2026-11-12 (electronics full-surface port): constant data tables and
        // source-pin budgets are electrical inputs like the laws above.
        TopLevel::Data(t) => out.data_tables.push(super::program::HirDataTable {
            name: t.name.clone(),
            dims: t.dims.clone(),
            cells: t.cells.clone(),
        }),
        TopLevel::Budget(b) => out.budgets.push(super::program::HirBudget {
            contract: lower_expr(&b.contract, ids),
        }),
        _ => {}
    }
}

fn lower_global_item(item: &TopLevel, ids: &mut IdSupply, out: &mut LowerOutputs<'_>) {
    match item {
        TopLevel::Statement(stmt) => lower_global_statement(stmt, ids, out),
        TopLevel::StateDecl(s) => out.globals.push(HirGlobal {
            node: ids.node(),
            item: ids.item(),
            name: s.name.clone(),
            names: vec![s.name.clone()],
            ty: Some(s.ty.clone()),
            expr: None,
            declared_storage: None,
            is_state_decl: true,
            modifiers: Vec::new(),
            annotations: Vec::new(),
            span: s.span,
        }),
        _ => {}
    }
}

fn lower_pins(def: &crate::ast::TypeDef) -> Vec<super::program::HirPinDecl> {
    def.body
        .pins
        .iter()
        .map(|p| super::program::HirPinDecl {
            name: p.name.clone(),
            number: p.number,
            class_ref: p.class_ref.clone(),
            unit: p.unit.clone(),
        })
        .collect()
}

fn lower_metadata(
    def: &crate::ast::TypeDef,
) -> std::collections::BTreeMap<String, crate::ast::PropertyValue> {
    def.body
        .metadata
        .iter()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect()
}

fn lower_type_hold_laws(
    def: &crate::ast::TypeDef,
    ids: &mut IdSupply,
) -> Vec<super::program::HirHoldLaw> {
    def.body
        .hold_laws
        .iter()
        .map(|law| lower_hold_law(law, ids))
        .collect()
}

/// 2026-11-12 (electronics full-surface port): named component modes with
/// their equation facts — the constitutive-law elaborator's per-mode input.
fn lower_mode_decls(
    def: &crate::ast::TypeDef,
    ids: &mut IdSupply,
) -> Vec<super::program::HirModeDecl> {
    def.body
        .modes
        .iter()
        .map(|mode| super::program::HirModeDecl {
            name: mode.name.clone(),
            facts: lower_body(&mode.facts, ids),
        })
        .collect()
}

fn lower_hold_law(
    law: &crate::ast::top::HoldLawDecl,
    ids: &mut IdSupply,
) -> super::program::HirHoldLaw {
    super::program::HirHoldLaw {
        span: law.span,
        guard: lower_expr(&law.guard, ids),
        facts: lower_body(&law.facts, ids),
    }
}

/// 2026-11-12 (destination-model port): the refinement parent's bare name.
/// The parser guarantees `Expr::Identifier` for parents (generic-arg and
/// hashword entries become traits/protocol), so a non-identifier expression
/// is impossible from source; the empty-string fallback keeps the `Some`
/// guard semantics for hand-built ASTs.
fn parent_name(def: &crate::ast::TypeDef) -> Option<String> {
    def.parent.as_ref().map(|expr| match expr.as_ref() {
        Expr::Identifier(name) => name.clone(),
        _ => String::new(),
    })
}

fn lower_type_def(
    def: &crate::ast::TypeDef,
    ids: &mut IdSupply,
    top_index: usize,
) -> Option<HirTypeDef> {
    // A body-less declaration is a boundary alias (`type CStr: String<C_String>`)
    // when it carries a protocol; otherwise it has no HIR shape. Component
    // types (`pin`/`hold`/mode clauses only) keep their declaration.
    let has_electrical_body = !def.body.pins.is_empty()
        || !def.body.hold_laws.is_empty()
        || !def.body.modes.is_empty()
        || !def.body.metadata.is_empty();
    // 2026-12-20: method-only declarations own callable bodies even
    // without fields. Keep their owner until registration uses owner IDs.
    if def.body.slots.is_empty() && !has_electrical_body && def.body.members.is_empty() {
        let protocol = def.protocol.clone()?;
        return Some(HirTypeDef {
            node: ids.node(),
            item: ids.item(),
            name: def.name.clone(),
            type_params: def.type_params.iter().map(|p| p.name.clone()).collect(),
            parent: parent_name(def),
            declaration_order: top_index,
            kind: HirTypeDefKind::Struct { fields: Vec::new() },
            protocol: Some(protocol),
            is_coll: def.coll,
            traits: def.traits.clone(),
            op_bindings: def
                .body
                .op_bindings
                .iter()
                .map(|b| b.name.clone())
                .collect(),
            has_user_operators: has_user_operators(def),
            binding_fns: binding_fns(def),
            pins: lower_pins(def),
            reference: def.body.reference.clone(),
            metadata: lower_metadata(def),
            hold_laws: lower_type_hold_laws(def, ids),
            modes: def.body.modes.iter().map(|m| m.name.clone()).collect(),
            mode_decls: lower_mode_decls(def, ids),
            span: def.span,
        });
    }
    // 2026-12-20: A metadata-only declaration has no variant evidence.
    // Keep this guard until enum identity comes directly from the declaration.
    if !def.body.slots.is_empty()
        && def
            .body
            .slots
            .iter()
            .all(|slot| slot.name.starts_with("__variant_"))
    {
        return Some(lower_enum_type_def(def, ids, top_index));
    }
    Some(HirTypeDef {
        node: ids.node(),
        item: ids.item(),
        name: def.name.clone(),
        type_params: def.type_params.iter().map(|p| p.name.clone()).collect(),
        parent: parent_name(def),
        declaration_order: top_index,
        kind: HirTypeDefKind::Struct {
            fields: def
                .body
                .slots
                .iter()
                .map(|slot| HirField {
                    name: slot.name.clone(),
                    ty: slot.ty.clone(),
                })
                .collect(),
        },
        protocol: def.protocol.clone(),
        is_coll: def.coll,
        traits: def.traits.clone(),
        op_bindings: def
            .body
            .op_bindings
            .iter()
            .map(|b| b.name.clone())
            .collect(),
        has_user_operators: has_user_operators(def),
        binding_fns: binding_fns(def),
        pins: lower_pins(def),
        reference: def.body.reference.clone(),
        metadata: lower_metadata(def),
        hold_laws: lower_type_hold_laws(def, ids),
        modes: def.body.modes.iter().map(|m| m.name.clone()).collect(),
        mode_decls: lower_mode_decls(def, ids),
        span: def.span,
    })
}

/// Mirrors `analysis::reclamation::walk::register_typedef`: an op binding is a
/// user operator when its expression is not a call to a known intrinsic.
fn has_user_operators(def: &crate::ast::TypeDef) -> bool {
    def.body.op_bindings.iter().any(|binding| {
        !matches!(&binding.expr, Expr::Call(name, _, _)
            if crate::intrinsic_signatures::get_intrinsic_signature(name).is_some())
    })
}

fn lower_enum_type_def(
    def: &crate::ast::TypeDef,
    ids: &mut IdSupply,
    top_index: usize,
) -> HirTypeDef {
    let variants = def
        .body
        .slots
        .iter()
        .map(|slot| {
            let name = slot.name.trim_start_matches("__variant_").to_string();
            match &slot.ty {
                Type::Void => HirEnumVariant::Unit(name),
                Type::Tuple(types) => HirEnumVariant::Tuple(name, types.clone()),
                ty => HirEnumVariant::Tuple(name, vec![ty.clone()]),
            }
        })
        .collect();
    HirTypeDef {
        node: ids.node(),
        item: ids.item(),
        name: def.name.clone(),
        type_params: def.type_params.iter().map(|p| p.name.clone()).collect(),
        parent: parent_name(def),
        declaration_order: top_index,
        kind: HirTypeDefKind::Enum { variants },
        protocol: def.protocol.clone(),
        is_coll: def.coll,
        traits: def.traits.clone(),
        op_bindings: def
            .body
            .op_bindings
            .iter()
            .map(|b| b.name.clone())
            .collect(),
        has_user_operators: has_user_operators(def),
        binding_fns: binding_fns(def),
        pins: lower_pins(def),
        reference: def.body.reference.clone(),
        metadata: lower_metadata(def),
        hold_laws: lower_type_hold_laws(def, ids),
        modes: def.body.modes.iter().map(|m| m.name.clone()).collect(),
        mode_decls: lower_mode_decls(def, ids),
        span: def.span,
    }
}

fn lower_enum(
    def: &crate::ast::EnumDefinition,
    ids: &mut IdSupply,
    top_index: usize,
) -> HirTypeDef {
    let variants = def
        .variants
        .iter()
        .map(|variant| match variant {
            crate::ast::EnumVariant::Unit(name) => HirEnumVariant::Unit(name.clone()),
            crate::ast::EnumVariant::Tuple(name, types) => {
                HirEnumVariant::Tuple(name.clone(), types.clone())
            }
            crate::ast::EnumVariant::Struct(name, fields) => HirEnumVariant::Struct(
                name.clone(),
                fields
                    .iter()
                    .map(|(name, ty)| HirField {
                        name: name.clone(),
                        ty: ty.clone(),
                    })
                    .collect(),
            ),
        })
        .collect();
    HirTypeDef {
        node: ids.node(),
        item: ids.item(),
        name: def.name.clone(),
        type_params: def.type_params.iter().map(|p| p.name.clone()).collect(),
        parent: None,
        declaration_order: top_index,
        kind: HirTypeDefKind::Enum { variants },
        protocol: None,
        is_coll: false,
        has_user_operators: false,
        traits: Vec::new(),
        op_bindings: Vec::new(),
        binding_fns: Vec::new(),
        pins: Vec::new(),
        reference: None,
        metadata: std::collections::BTreeMap::new(),
        hold_laws: Vec::new(),
        modes: Vec::new(),
        mode_decls: Vec::new(),
        span: def.span,
    }
}

fn lower_object(
    def: &crate::ast::StructDefinition,
    ids: &mut IdSupply,
    top_index: usize,
) -> HirTypeDef {
    HirTypeDef {
        node: ids.node(),
        item: ids.item(),
        name: def.name.clone(),
        type_params: def.type_params.clone(),
        parent: None,
        declaration_order: top_index,
        kind: HirTypeDefKind::Object {
            fields: def
                .fields
                .iter()
                .map(|field| HirField {
                    name: field.name.clone(),
                    ty: field.ty.clone(),
                })
                .collect(),
        },
        protocol: None,
        is_coll: false,
        has_user_operators: false,
        traits: Vec::new(),
        op_bindings: Vec::new(),
        binding_fns: Vec::new(),
        pins: Vec::new(),
        reference: None,
        metadata: std::collections::BTreeMap::new(),
        hold_laws: Vec::new(),
        modes: Vec::new(),
        mode_decls: Vec::new(),
        span: def.span,
    }
}

fn lower_struct(def: &crate::ast::StructDef, ids: &mut IdSupply, top_index: usize) -> HirTypeDef {
    HirTypeDef {
        node: ids.node(),
        item: ids.item(),
        name: def.name.clone(),
        type_params: def.type_params.iter().map(|p| p.name.clone()).collect(),
        parent: None,
        declaration_order: top_index,
        kind: HirTypeDefKind::Struct {
            fields: def
                .fields
                .iter()
                .map(|(name, ty)| HirField {
                    name: name.clone(),
                    ty: ty.clone(),
                })
                .collect(),
        },
        protocol: None,
        is_coll: false,
        has_user_operators: false,
        traits: Vec::new(),
        op_bindings: Vec::new(),
        binding_fns: Vec::new(),
        pins: Vec::new(),
        reference: None,
        metadata: def
            .metadata
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect(),
        hold_laws: Vec::new(),
        modes: Vec::new(),
        mode_decls: Vec::new(),
        span: def.span,
    }
}

pub(crate) fn lower_definition(
    d: &Definition,
    kind: HirCallableKind,
    exported: bool,
    export_symbol: Option<String>,
    ids: &mut IdSupply,
) -> HirCallable {
    let id = ids.def();
    lower_definition_with_id(d, kind, (exported, export_symbol), ids, id)
}

pub(crate) fn lower_definition_with_id(
    d: &Definition,
    kind: HirCallableKind,
    (exported, export_symbol): (bool, Option<String>),
    ids: &mut IdSupply,
    id: DefId,
) -> HirCallable {
    let contract = lower_contract(&d.contract, ids);
    lower_callable(
        ids,
        CallableLowerSpec {
            id,
            name: &d.name,
            kind,
            contract: Some(contract),
            is_reactive: false,
            is_async: false,
            parameters: &d.parameters,
            type_params: d.type_params.iter().map(|p| p.name.clone()).collect(),
            variadic: d.variadic_param.is_some(),
            result: result_type(d.output_type.as_ref(), &d.outputs),
            output_list: d.outputs.clone(),
            outputs: d.output_type.as_ref().map(lower_output),
            body: &d.body,
            span: d.span,
            exported,
            export_symbol,
            modifiers: d.modifiers.iter().map(|m| m.name.clone()).collect(),
            thread_pin: lower_thread_pin(&d.modifiers),
        },
    )
}

pub(crate) fn lower_transaction(
    t: &Transaction,
    kind: HirCallableKind,
    exported: bool,
    export_symbol: Option<String>,
    ids: &mut IdSupply,
) -> HirCallable {
    let id = ids.def();
    lower_transaction_with_id(t, kind, (exported, export_symbol), ids, id)
}

pub(crate) fn lower_transaction_with_id(
    t: &Transaction,
    kind: HirCallableKind,
    (exported, export_symbol): (bool, Option<String>),
    ids: &mut IdSupply,
    id: DefId,
) -> HirCallable {
    let contract = lower_contract(&t.contract, ids);
    lower_callable(
        ids,
        CallableLowerSpec {
            id,
            name: &t.name,
            kind,
            contract: Some(contract),
            is_reactive: t.is_reactive,
            is_async: t.is_async,
            parameters: &t.parameters,
            type_params: t.type_params.iter().map(|p| p.name.clone()).collect(),
            variadic: t.variadic_param.is_some(),
            result: result_type(t.output_type.as_ref(), &t.outputs),
            output_list: t.outputs.clone(),
            outputs: t.output_type.as_ref().map(lower_output),
            body: &t.body,
            span: t.span,
            exported,
            export_symbol,
            modifiers: t.modifiers.iter().map(|m| m.name.clone()).collect(),
            thread_pin: lower_thread_pin(&t.modifiers),
        },
    )
}

/// 2026-11-15 (thread-assignment plan): read the `on thread <N>` pin out of a
/// callable's annotation list. A `thread` annotation with no value is the
/// explicit-`any` form; an integer value is a pin. A negative index or a
/// non-integer payload cannot be produced by the parser, so it degrades to
/// `None` (no pin) rather than inventing one.
fn lower_thread_pin(modifiers: &[Annotation]) -> Option<ThreadPin> {
    let annotation = modifiers.iter().find(|m| m.name == "thread")?;
    match &annotation.value {
        None => Some(ThreadPin::Any),
        Some(Expr::Decimal(n)) if *n >= 0 && *n <= u32::MAX as i64 => {
            Some(ThreadPin::Index(*n as u32))
        }
        Some(_) => None,
    }
}

struct CallableLowerSpec<'a> {
    id: DefId,
    name: &'a str,
    kind: HirCallableKind,
    contract: Option<HirContract>,
    is_reactive: bool,
    is_async: bool,
    parameters: &'a [(String, Type)],
    type_params: Vec<String>,
    variadic: bool,
    result: Option<Type>,
    output_list: Vec<Type>,
    outputs: Option<HirOutput>,
    body: &'a [Statement],
    span: Option<Span>,
    exported: bool,
    export_symbol: Option<String>,
    modifiers: Vec<String>,
    thread_pin: Option<ThreadPin>,
}

fn lower_output(o: &OutputType) -> HirOutput {
    match o {
        OutputType::Single(t) => HirOutput::Single(t.clone()),
        OutputType::Union(v) => HirOutput::Union(v.iter().map(lower_output).collect()),
        OutputType::Tuple(v) => HirOutput::Tuple(v.iter().map(lower_output).collect()),
        OutputType::Array(inner) => HirOutput::Array(Box::new(lower_output(inner))),
        OutputType::Named(n, inner) => HirOutput::Named(n.clone(), Box::new(lower_output(inner))),
    }
}

fn lower_contract(c: &Contract, ids: &mut IdSupply) -> HirContract {
    let pre = lower_expr(&c.pre_condition, ids);
    let post = lower_expr(&c.post_condition, ids);
    let watchdog = c.watchdog.as_ref().map(|w| {
        let condition = lower_expr(&w.condition, ids);
        let fallback = w.fallback.as_deref().map(|e| lower_expr(e, ids));
        HirWatchdog {
            condition,
            fallback,
            on_fire: w.on_fire.as_ref().map(|f| HirWatchdogOnFire {
                handler: f.handler.clone(),
                arg: f.arg.clone(),
            }),
            is_required: w.is_required,
        }
    });
    HirContract {
        pre,
        post,
        watchdog,
    }
}

fn lower_callable(ids: &mut IdSupply, spec: CallableLowerSpec<'_>) -> HirCallable {
    let body_node = ids.node();
    let statements = lower_body(spec.body, ids);
    HirCallable {
        id: spec.id,
        item: ids.item(),
        node: ids.node(),
        name: spec.name.to_string(),
        kind: spec.kind,
        contract: spec.contract,
        is_reactive: spec.is_reactive,
        is_async: spec.is_async,
        owner: None,
        trait_default: false,
        params: spec
            .parameters
            .iter()
            .map(|(name, ty)| HirParam {
                name: name.clone(),
                ty: ty.clone(),
            })
            .collect(),
        type_params: spec.type_params,
        variadic: spec.variadic,
        is_impl_fn: false,
        is_isr: false,
        sync_domains: Vec::new(),
        modifiers: spec.modifiers,
        thread_pin: spec.thread_pin,
        result: spec.result,
        output_list: spec.output_list,
        outputs: spec.outputs,
        exported: spec.exported,
        export_symbol: spec.export_symbol,
        body: HirBody {
            node: body_node,
            span: spec.span,
            statements,
        },
        span: spec.span,
    }
}

/// Lower a standalone statement list (defer bodies registered from the AST
/// path). Fresh ids; deterministic order.
pub fn lower_body_statements(body: &[Statement]) -> Vec<HirStmt> {
    let mut ids = IdSupply::default();
    lower_body(body, &mut ids)
}

fn lower_body(body: &[Statement], ids: &mut IdSupply) -> Vec<HirStmt> {
    body.iter()
        .map(|statement| lower_stmt(statement, ids))
        .collect()
}

fn lower_stmt(statement: &Statement, ids: &mut IdSupply) -> HirStmt {
    let kind = match statement {
        Statement::Let {
            name,
            names,
            ty,
            expr,
            modifiers,
            ..
        } => HirStmtKind::Let {
            name: name.clone(),
            names: names.clone(),
            ty: ty.clone(),
            expr: expr.as_ref().map(|expr| lower_expr(expr, ids)),
            modifiers: modifiers.clone(),
        },
        Statement::Assign(target, value) => {
            HirStmtKind::Assign(lower_expr(target, ids), lower_expr(value, ids))
        }
        Statement::ArrowAssign {
            target,
            value,
            consume,
        } => HirStmtKind::ArrowAssign {
            target: target.as_ref().map(|target| lower_expr(target, ids)),
            value: lower_expr(value, ids),
            consume: *consume,
        },
        Statement::Term(expr) => HirStmtKind::Term(expr.as_ref().map(|expr| lower_expr(expr, ids))),
        Statement::Tail(expr) => HirStmtKind::Tail(lower_expr(expr, ids)),
        Statement::Check(expr) => HirStmtKind::Check(lower_expr(expr, ids)),
        Statement::Expression(expr) => HirStmtKind::Expression(lower_expr(expr, ids)),
        Statement::Guarded(cond, body) => {
            HirStmtKind::Guarded(lower_expr(cond, ids), lower_body(body, ids))
        }
        Statement::Block(body) => HirStmtKind::Block(lower_body(body, ids)),
        Statement::Foreach {
            item,
            list,
            body,
            modifiers,
            ..
        } => HirStmtKind::Foreach {
            item: item.clone(),
            list: lower_expr(list, ids),
            body: lower_body(body, ids),
            modifiers: modifiers.iter().map(|m| m.name.clone()).collect(),
        },
        Statement::Match { expr, arms } => HirStmtKind::Match {
            expr: lower_expr(expr, ids),
            arms: arms
                .iter()
                .map(|arm| lower_stmt_match_arm(arm, ids))
                .collect(),
        },
        Statement::Break => HirStmtKind::Break,
        Statement::Trap => HirStmtKind::Trap,
        Statement::Halt => HirStmtKind::Halt,
        Statement::Yield => HirStmtKind::Yield,
        Statement::EndProgram(expr) => {
            HirStmtKind::EndProgram(expr.as_ref().map(|expr| lower_expr(expr, ids)))
        }
        Statement::Gate(expr) => HirStmtKind::Gate(lower_expr(expr, ids)),
        // 2026-12-09 (W6): `wait <e>;` — a timing gate.
        Statement::Wait(expr) => HirStmtKind::Wait(lower_expr(expr, ids)),
        Statement::Rollback(expr) => {
            HirStmtKind::Rollback(expr.as_ref().map(|expr| lower_expr(expr, ids)))
        }
        Statement::FreeHint(name) => HirStmtKind::FreeHint(name.clone()),
        Statement::KeepHint(name) => HirStmtKind::KeepHint(name.clone()),
        Statement::SyncBlock(body) => HirStmtKind::SyncBlock(lower_body(body, ids)),
        Statement::Defer(body) => HirStmtKind::Defer(lower_body(body, ids)),
        Statement::Mutex(body) => HirStmtKind::Mutex(lower_body(body, ids)),
        Statement::Open(left, right) => {
            HirStmtKind::Open(lower_expr(left, ids), lower_expr(right, ids))
        }
        Statement::TrgBinding { name, instance } => HirStmtKind::TrgBinding {
            name: name.clone(),
            instance: lower_expr(instance, ids),
        },
        Statement::MetadataAssignment(name, value) => {
            HirStmtKind::MetadataAssignment(name.clone(), value.clone())
        }
        Statement::InlineAsm {
            asm_string,
            clobbers,
            span,
        } => HirStmtKind::InlineAsm {
            asm_string: asm_string.clone(),
            clobbers: clobbers.clone(),
            span: *span,
        },
        // 2026-11-15 (HIR-fidelity): inline `$defn` statements now carry the
        // defn name into HIR (previously `Other("inline-defn")`). The full
        // `Definition` is not stored (no `PartialEq`); `to_ast` falls back.
        Statement::InlineDefn(def) => HirStmtKind::InlineDefn(def.name.clone()),
        other => HirStmtKind::Other(stmt_tag(other)),
    };
    HirStmt {
        id: ids.node(),
        span: None,
        kind,
    }
}

fn lower_stmt_match_arm(arm: &StmtMatchArm, ids: &mut IdSupply) -> HirStmtMatchArm {
    HirStmtMatchArm {
        patterns: arm
            .patterns
            .iter()
            .map(|pat| lower_pattern(pat, ids))
            .collect(),
        body: lower_body(&arm.body, ids),
    }
}

/// Lower one standalone expression (closure bodies registered from the AST
/// path). Fresh ids; deterministic order.
pub fn lower_standalone_expr(expr: &Expr) -> HirExpr {
    let mut ids = IdSupply::default();
    lower_expr(expr, &mut ids)
}

fn lower_expr(expr: &Expr, ids: &mut IdSupply) -> HirExpr {
    let (ty, kind) = match expr {
        Expr::Quoted(bytes) => (
            Some(Type::Custom("String".into())),
            HirExprKind::Literal(HirLiteral::Bytes(bytes.clone())),
        ),
        Expr::Decimal(value) => (
            Some(Type::int()),
            HirExprKind::Literal(HirLiteral::Int(*value)),
        ),
        Expr::Char(value) => (
            Some(Type::Custom("Char".into())),
            HirExprKind::Literal(HirLiteral::Char(*value)),
        ),
        Expr::TaggedLiteral(value, tag) => (
            Some(Type::int()),
            HirExprKind::Literal(HirLiteral::TaggedInt(*value, tag.clone())),
        ),
        Expr::TaggedQuotedLiteral(bytes, tag) => (
            Some(Type::Custom("String".into())),
            HirExprKind::Literal(HirLiteral::TaggedBytes(bytes.clone(), tag.clone())),
        ),
        Expr::Bool(value) => (
            Some(Type::Custom("Bool".into())),
            HirExprKind::Literal(HirLiteral::Bool(*value)),
        ),
        Expr::Float(value) => (
            Some(Type::float()),
            HirExprKind::Literal(HirLiteral::Float(*value)),
        ),
        Expr::BeginProgram => (
            Some(Type::Custom("Bool".into())),
            HirExprKind::Literal(HirLiteral::BeginProgram),
        ),
        Expr::Identifier(name) => (None, HirExprKind::Identifier(name.clone())),
        Expr::Call(callee, args, analysis_id) => (
            None,
            HirExprKind::Call {
                callee: callee.clone(),
                args: args.iter().map(|arg| lower_expr(arg, ids)).collect(),
                analysis_id: *analysis_id,
            },
        ),
        Expr::BinaryOp(op, left, right) => (
            None,
            HirExprKind::Binary {
                op: *op,
                left: Box::new(lower_expr(left, ids)),
                right: Box::new(lower_expr(right, ids)),
            },
        ),
        Expr::UnaryOp(op, inner) => (
            None,
            HirExprKind::Unary {
                op: *op,
                inner: Box::new(lower_expr(inner, ids)),
            },
        ),
        Expr::Field(receiver, name) => (
            None,
            HirExprKind::Field {
                receiver: Box::new(lower_expr(receiver, ids)),
                name: name.clone(),
            },
        ),
        Expr::Cast(inner, to) => (
            Some(to.clone()),
            HirExprKind::Cast {
                inner: Box::new(lower_expr(inner, ids)),
                to: to.clone(),
                via: None,
            },
        ),
        Expr::Tuple(items) => (
            None,
            HirExprKind::Tuple(items.iter().map(|item| lower_expr(item, ids)).collect()),
        ),
        Expr::List(items) => (
            None,
            HirExprKind::List(items.iter().map(|item| lower_expr(item, ids)).collect()),
        ),
        Expr::StructLiteral {
            type_name,
            fields,
            specs,
            ..
        } => (
            None,
            HirExprKind::StructLiteral {
                type_name: type_name.clone(),
                fields: fields
                    .iter()
                    .map(|(name, value)| (name.clone(), lower_expr(value, ids)))
                    .collect(),
                specs: specs
                    .iter()
                    .map(|(name, value)| (name.clone(), lower_expr(value, ids)))
                    .collect(),
            },
        ),
        Expr::Match(scrutinee, arms) => (
            None,
            HirExprKind::Match {
                scrutinee: Box::new(lower_expr(scrutinee, ids)),
                arms: arms
                    .iter()
                    .map(|arm| lower_expr_match_arm(arm, ids))
                    .collect(),
            },
        ),
        Expr::Block(body) => (None, HirExprKind::Block(lower_body(body, ids))),
        other => return lower_special_expr(other, ids),
    };
    HirExpr {
        id: ids.expression(expr),
        span: None,
        ty,
        kind,
    }
}

fn lower_special_expr(expr: &Expr, ids: &mut IdSupply) -> HirExpr {
    let (ty, kind) = match expr {
        Expr::MethodCall(receiver, name, args, analysis_id) => (
            None,
            HirExprKind::MethodCall {
                receiver: Box::new(lower_expr(receiver, ids)),
                name: name.clone(),
                args: args.iter().map(|arg| lower_expr(arg, ids)).collect(),
                analysis_id: *analysis_id,
            },
        ),
        Expr::Reflect(receiver, name, kind) => (
            None,
            HirExprKind::Reflect {
                receiver: Box::new(lower_expr(receiver, ids)),
                name: name.clone(),
                kind: *kind,
            },
        ),
        Expr::Index(array, index) => (
            None,
            HirExprKind::Index(
                Box::new(lower_expr(array, ids)),
                Box::new(lower_expr(index, ids)),
            ),
        ),
        // 2026-11-12 (electronics full-surface port): the `[*]` wildcard
        // selector. Only ever an index; the electronics analysis expands it.
        Expr::Wildcard => (None, HirExprKind::Wildcard),
        Expr::Slice {
            array,
            start,
            end,
            stride,
        } => (
            None,
            HirExprKind::Slice {
                array: Box::new(lower_expr(array, ids)),
                start: start.as_ref().map(|expr| Box::new(lower_expr(expr, ids))),
                end: end.as_ref().map(|expr| Box::new(lower_expr(expr, ids))),
                stride: stride.as_ref().map(|expr| Box::new(lower_expr(expr, ids))),
            },
        ),
        Expr::Range {
            start,
            end,
            inclusive,
        } => (
            None,
            HirExprKind::Range {
                start: Box::new(lower_expr(start, ids)),
                end: Box::new(lower_expr(end, ids)),
                inclusive: *inclusive,
            },
        ),
        Expr::Spawn {
            type_name,
            args,
            storage,
        } => (
            None,
            HirExprKind::Spawn {
                type_name: type_name.clone(),
                args: args.iter().map(|arg| lower_expr(arg, ids)).collect(),
                storage: *storage,
            },
        ),
        Expr::If(condition, then_branch, else_branch) => (
            None,
            HirExprKind::If {
                condition: Box::new(lower_expr(condition, ids)),
                then_branch: Box::new(lower_expr(then_branch, ids)),
                else_branch: else_branch
                    .as_ref()
                    .map(|expr| Box::new(lower_expr(expr, ids))),
            },
        ),
        Expr::Lambda(params, body) => (
            None,
            HirExprKind::Lambda {
                params: params.clone(),
                body: Box::new(lower_expr(body, ids)),
            },
        ),
        Expr::IsType(inner, ty) => (
            None,
            HirExprKind::IsType {
                inner: Box::new(lower_expr(inner, ids)),
                ty: ty.clone(),
            },
        ),
        Expr::Deref(inner) => (None, HirExprKind::Deref(Box::new(lower_expr(inner, ids)))),
        Expr::AddrOf(inner) => (None, HirExprKind::AddrOf(Box::new(lower_expr(inner, ids)))),
        Expr::Consume(inner) => (None, HirExprKind::Consume(Box::new(lower_expr(inner, ids)))),
        Expr::Await(inner) => (None, HirExprKind::Await(Box::new(lower_expr(inner, ids)))),
        // 2026-11-15 (HIR-fidelity): `within` scope expressions lower losslessly.
        Expr::Within(lhs, rhs) => (
            None,
            HirExprKind::Within(
                Box::new(lower_expr(lhs, ids)),
                Box::new(lower_expr(rhs, ids)),
            ),
        ),
        // 2026-11-15 (HIR-fidelity): compile-time existence checks lower losslessly.
        Expr::Exists(name) => (Some(Type::bool_()), HirExprKind::Exists(name.clone())),
        // 2026-11-15 (HIR-fidelity): formatting annotations lower losslessly.
        Expr::FormattingAnnotation(f) => (None, HirExprKind::FormattingAnnotation(f.clone())),
        Expr::UnitLiteral { value, unit } => (
            Some(Type::float()),
            HirExprKind::UnitLiteral {
                value: *value,
                unit: unit.clone(),
            },
        ),
        Expr::PluginIntercept {
            name,
            args,
            type_args,
            receiver,
        } => (
            None,
            HirExprKind::PluginIntercept {
                name: name.clone(),
                args: args.iter().map(|a| lower_expr(a, ids)).collect(),
                type_args: type_args.clone(),
                receiver: receiver.as_ref().map(|r| Box::new(lower_expr(r, ids))),
            },
        ),
        other => (None, HirExprKind::Other(expr_tag(other))),
    };
    HirExpr {
        id: ids.expression(expr),
        span: None,
        ty,
        kind,
    }
}

fn lower_expr_match_arm(arm: &MatchArm, ids: &mut IdSupply) -> HirMatchArm {
    HirMatchArm {
        pattern: lower_pattern(&arm.pattern, ids),
        guard: arm.guard.as_ref().map(|g| lower_expr(g, ids)),
        body: lower_expr(&arm.body, ids),
    }
}

fn lower_pattern(pattern: &Pattern, ids: &mut IdSupply) -> HirPattern {
    let kind = match pattern {
        Pattern::Wildcard => HirPatternKind::Wildcard,
        Pattern::Literal(expr) => HirPatternKind::Literal(lower_expr(expr, ids)),
        Pattern::Binding(name) => HirPatternKind::Binding(name.clone()),
        Pattern::TypedBinding(name, ty) => {
            HirPatternKind::TypedBinding(name.clone(), ty.as_ref().clone())
        }
        Pattern::EnumVariant(name, pats) => HirPatternKind::EnumVariant(
            name.clone(),
            pats.iter().map(|pat| lower_pattern(pat, ids)).collect(),
        ),
        Pattern::Tuple(pats) => {
            HirPatternKind::Tuple(pats.iter().map(|pat| lower_pattern(pat, ids)).collect())
        }
        Pattern::Range(start, end) => {
            HirPatternKind::Range(lower_expr(start, ids), lower_expr(end, ids))
        }
        Pattern::RangeInclusive(start, end) => {
            HirPatternKind::RangeInclusive(lower_expr(start, ids), lower_expr(end, ids))
        }
        Pattern::Multi(pats) => {
            HirPatternKind::Multi(pats.iter().map(|pat| lower_pattern(pat, ids)).collect())
        }
    };
    HirPattern {
        id: ids.node(),
        kind,
    }
}

fn result_type(output: Option<&OutputType>, outputs: &[Type]) -> Option<Type> {
    output
        .and_then(|output| output.all_types().into_iter().next())
        .or_else(|| outputs.first().cloned())
}

fn item_name(item: &TopLevel) -> Option<String> {
    match item {
        TopLevel::Definition(d) => Some(d.name.clone()),
        TopLevel::Transaction(t) => Some(t.name.clone()),
        TopLevel::CompileTimeDefn(d) => Some(d.name.clone()),
        TopLevel::CompileTimeTxn(t) => Some(t.name.clone()),
        _ => None,
    }
}

fn stmt_tag(statement: &Statement) -> &'static str {
    match statement {
        Statement::InlineDefn(_) => "inline-defn",
        _ => "other-statement",
    }
}

fn expr_tag(expr: &Expr) -> &'static str {
    match expr {
        Expr::Within(..) => "within",
        Expr::DerivationBlock(..) => "derivation",
        Expr::FormattingAnnotation(..) => "formatting-annotation",
        Expr::Exists(..) => "exists",
        _ => "other-expression",
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HirLowerIssue {
    pub tag: &'static str,
    pub count: usize,
}

/// Checked lowering for consumers: every `Other(tag)` is a frontend
/// normalization gap. Corpus audits may use unchecked lowering to measure it.
pub fn lower_program_checked(items: &[TopLevel]) -> Result<HirProgram, Vec<HirLowerIssue>> {
    let program = lower_program(items);
    let issues = frontend_issues(&program);
    if issues.is_empty() {
        Ok(program)
    } else {
        Err(issues)
    }
}

/// 2026-12-29: keep the original lowering and its time together while
/// read-only diagnostics run. A consumer can borrow the structural program
/// or consume it for verification, never substitute a different body.
pub(crate) struct StructuralProgram {
    program: HirProgram,
    lower_us: Option<u128>,
}

impl StructuralProgram {
    pub(crate) fn new(items: &[TopLevel]) -> Self {
        Self::record(items, None)
    }

    fn record(items: &[TopLevel], origins: Option<&mut Vec<std::ops::Range<usize>>>) -> Self {
        let timings =
            std::env::var_os("BRIEV_PHASE_TIMINGS").as_deref() == Some(std::ffi::OsStr::new("1"));
        let start = timings.then(std::time::Instant::now);
        let program = lower_program_recording(items, origins);
        Self {
            program,
            lower_us: start.map(|t| t.elapsed().as_micros()),
        }
    }

    pub(crate) fn program(&self) -> &HirProgram {
        &self.program
    }

    pub(crate) fn checked(
        self,
        universe: &crate::type_universe::TypeUniverse,
        phase: &'static str,
    ) -> Result<HirProgram, String> {
        self.checked_with(universe, phase, |program, graph| {
            super::typing::annotate_types(program, universe, graph);
        })
    }

    pub(super) fn checked_with(
        self,
        universe: &crate::type_universe::TypeUniverse,
        phase: &'static str,
        annotate: impl FnOnce(&mut HirProgram, &crate::casting::graph::CastingGraph),
    ) -> Result<HirProgram, String> {
        let Self {
            mut program,
            lower_us,
        } = self;
        let mut started = lower_us.map(|_| std::time::Instant::now());
        let mut lap = || {
            started.as_mut().map_or(0, |previous| {
                let now = std::time::Instant::now();
                let elapsed = now.duration_since(*previous);
                *previous = now;
                elapsed.as_micros()
            })
        };
        let issues = frontend_issues(&program);
        if !issues.is_empty() {
            let rendered = issues
                .into_iter()
                .map(|issue| format!("{} x{}", issue.tag, issue.count))
                .collect::<Vec<_>>()
                .join(", ");
            return Err(format!("unresolved HIR frontend nodes: {rendered}"));
        }
        let lower_us = lower_us.unwrap_or_default() + lap();
        let graph = crate::casting::graph::CastingGraph::new();
        annotate(&mut program, &graph);
        let annotate_us = lap();
        super::verify::verify(&program)
            .map_err(|error| format!("HIR verification failed: {error}"))?;
        let verify_us = lap();
        super::verify::verify_typed(&program, universe, &graph)
            .map_err(|error| format!("typed HIR verification failed: {error}"))?;
        let verify_typed_us = lap();
        if started.is_some() {
            eprintln!(
                "hir_timings {phase}_lower={lower_us}us {phase}_annotate={annotate_us}us {phase}_verify={verify_us}us {phase}_verify_typed={verify_typed_us}us"
            );
        }
        Ok(program)
    }
}

/// Checked lowering that also records each callable's top-level AST origin.
pub(crate) fn lower_checked_with_origins(
    items: &[TopLevel],
    universe: &crate::type_universe::TypeUniverse,
) -> Result<(HirProgram, Vec<std::ops::Range<usize>>), String> {
    let mut origins = Vec::with_capacity(items.len());
    let program =
        StructuralProgram::record(items, Some(&mut origins)).checked(universe, "proof")?;
    Ok((program, origins))
}

/// Build the checked semantic HIR for one typed AST revision.
///
/// The shared checked constructor used by proof and emission
/// rejects unresolved frontend nodes, annotates expression types and cast
/// paths, and verifies both the structural and typed invariants. A caller must
/// rebuild rather than reuse the result after mutating the AST or universe.
pub fn lower_checked_typed(
    items: &[TopLevel],
    universe: &crate::type_universe::TypeUniverse,
) -> Result<HirProgram, String> {
    StructuralProgram::new(items).checked(universe, "final")
}

/// Report unresolved forms on an existing frontend HIR revision.
pub fn frontend_issues(program: &HirProgram) -> Vec<HirLowerIssue> {
    let counts = super::stats::unsupported_counts(program);
    let mut issues: Vec<HirLowerIssue> = counts
        .expression_tags
        .into_iter()
        .map(|(tag, count)| HirLowerIssue { tag, count })
        .chain(
            counts
                .statement_tags
                .into_iter()
                .map(|(tag, count)| HirLowerIssue { tag, count }),
        )
        .collect();
    // 2026-11-05 (H4): PluginIntercept is a fully-represented HIR node now
    // (no longer an `Other` gap), but it is still FRONTEND-ONLY syntax —
    // plugin stages must expand it before any checked consumer (the backend
    // panics on an intercept reaching codegen). Checked lowering therefore
    // rejects it explicitly; unchecked lowering carries the full surface.
    let intercepts = count_plugin_intercepts(program);
    if intercepts > 0 {
        issues.push(HirLowerIssue {
            tag: "plugin-intercept",
            count: intercepts,
        });
    }
    issues.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.tag.cmp(b.tag)));
    issues
}

fn count_plugin_intercepts(program: &HirProgram) -> usize {
    let mut count = 0usize;
    for c in &program.callables {
        count += callable_intercepts(c);
    }
    for g in &program.globals {
        if g.expr.as_ref().is_some_and(is_intercept) {
            count += 1;
        }
    }
    count
}

/// Body + contract intercept count for one callable.
fn callable_intercepts(c: &HirCallable) -> usize {
    use crate::hir::expr_walk::walk_stmts;
    let mut count = 0usize;
    walk_stmts(&c.body.statements, &mut |e| {
        if is_intercept(e) {
            count += 1;
        }
    });
    if let Some(ct) = &c.contract {
        if is_intercept(&ct.pre) {
            count += 1;
        }
        if is_intercept(&ct.post) {
            count += 1;
        }
    }
    count
}

fn is_intercept(e: &crate::hir::expr::HirExpr) -> bool {
    matches!(
        e.kind,
        crate::hir::expr::HirExprKind::PluginIntercept { .. }
    )
}

#[cfg(test)]
mod protocol_lowering_tests {
    use super::*;

    #[test]
    fn callable_origins_distinguish_same_named_source_items() {
        let source = "let flag: Bool = false;
                      defn writer() { flag = true; }
                      export defn writer() { flag = false; }";
        let tokens = crate::lexer::tokenize(source).expect("tokenize");
        let items = crate::parser::Parser::new(tokens, source)
            .parse_program()
            .expect("parse");
        let (program, origins) = lower_program_with_callable_origins(&items);
        assert_eq!(program, lower_program(&items));
        assert_eq!(origins, vec![0..0, 0..1, 1..2]);
        assert_eq!(program.callables[0].name, program.callables[1].name);
        for (callable, expected) in program.callables.iter().zip([true, false]) {
            assert!(matches!(
                callable.body.statements.as_slice(),
                [HirStmt { kind: HirStmtKind::Assign(_, rhs), .. }]
                    if rhs.kind == HirExprKind::Literal(HirLiteral::Bool(expected))
            ));
        }
    }

    /// Parse and lower a program with one `proto`.
    fn lower(src: &str) -> crate::hir::HirProgram {
        let tokens = crate::lexer::tokenize(src).expect("tokenize");
        let mut p = crate::parser::Parser::new(tokens, src);
        let items = p.parse_program().expect("parse");
        lower_program(&items)
    }

    /// 2026-11-16 (H1): a `proto` must survive lowering *with its structure* — the
    /// loss that made the FFI contract unreachable from HIR (BUGS.md).
    #[test]
    fn proto_lowers_with_direction_and_binding() {
        let program = lower(
            "proto C_String: String {\n    axiom CastTo(String<UTF8>) = cstr_to_briev(#Lh);\n    axiom CastFrom(String<UTF8>) = str_to_c(#Lh);\n};\n",
        );
        assert_eq!(
            program.protocols.len(),
            1,
            "one proto must lower to one node"
        );
        let proto = &program.protocols[0];
        assert_eq!(proto.name, "C_String");
        assert_eq!(proto.category, "String");
        assert_eq!(proto.casts.len(), 2, "both axioms must be kept");
        let to = proto
            .casts
            .iter()
            .find(|c| c.direction == HirCastDirection::To)
            .expect("CastTo lane");
        assert_eq!(to.binding, "cstr_to_briev");
        assert_eq!(to.target_category, "String");
        let from = proto
            .casts
            .iter()
            .find(|c| c.direction == HirCastDirection::From)
            .expect("CastFrom lane");
        assert_eq!(from.binding, "str_to_c");
        assert!(
            program
                .protocol_binding_fns
                .contains(&"str_to_c".to_string())
        );
    }
}

#[cfg(test)]
mod boundary_lowering_tests {
    use super::*;

    /// Parse and lower a program with one `frgn`.
    ///
    /// NOTE (H2 scope, 2026-11-16): the frgn parser accepts **no** clause
    /// surface — `buffer:`, `precondition`/`postcondition` on a frgn, and
    /// `errors:` are AST fields whose only population site is the constructor
    /// defaults. H2 mirrors what the AST *can* carry; the clause surface is
    /// separate parser work (queued in the handoff plan) and must not be
    /// invented here, or HIR would model facts no source can produce.
    fn lower(src: &str) -> crate::hir::HirProgram {
        let tokens = crate::lexer::tokenize(src).expect("tokenize");
        let mut p = crate::parser::Parser::new(tokens, src);
        let items = p.parse_program().expect("parse");
        lower_program(&items)
    }

    /// The literal-path `from` is the shape the C adapter's `types_module`
    /// lane uses; it must survive to HIR.
    #[test]
    fn frgn_literal_from_survives() {
        let program = lower(
            "frgn stbi_image_free(data: Int) -> Void from \"std/c/stb_image/stb_image.c\";\n",
        );
        assert_eq!(program.foreign.len(), 1, "one frgn must lower to one node");
        let boundary = &program.foreign[0].boundary;
        assert!(
            matches!(
                &boundary.from,
                HirFromSpec::Literal(p) if p == "std/c/stb_image/stb_image.c"
            ),
            "literal from must survive lowering"
        );
        // The defaults the parser assigns must travel too — HIR reflects the
        // AST, it does not decide for it.
        assert_eq!(boundary.error_type.as_deref(), Some("Error"));
        assert!(boundary.precondition.is_none() && boundary.postcondition.is_none());
    }

    /// `#Link` is the lane the FFI contract rides on; its name must survive.
    #[test]
    fn frgn_linked_from_link_survives() {
        let program = lower("frgn c_strlen(s: CStr) -> Int from #Link<libc>;");
        assert_eq!(program.foreign.len(), 1);
        assert!(
            matches!(&program.foreign[0].boundary.from, HirFromSpec::Linked(l) if l == "libc"),
            "#Link<libc> must lower to HirFromSpec::Linked(\"libc\")"
        );
    }

    /// The flags default to off in the parser and must travel as off.
    #[test]
    fn frgn_flags_default_off() {
        let program = lower("frgn plain(x: Int) -> Int from #Link<libc>;");
        let b = &program.foreign[0].boundary;
        assert!(!b.is_optional && !b.is_fire_forget && !b.is_delivery && !b.is_variadic);
    }
}
