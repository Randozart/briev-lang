// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//! Opt-in native reactor tracing and stall diagnostics (#278).
//!
//! Default builds emit none of this: the declarations, C-string globals, and
//! per-node/tick calls are emitted only when `ReactorTraceConfig::active()`.
//! The runtime lives in a separately compiled C unit so default link inputs and
//! the default tick loop stay byte-for-byte unchanged.

use crate::ast::{Expr, Transaction, Type};
use crate::backend::llvm::LlvmBackend;
use std::collections::HashSet;
use std::fmt::Write;

/// Fixed-width C ABI word for `briev_reactor_trace_*` on every target.
pub(crate) type TraceWord = i64; // briev_reactor_trace C ABI: fixed 64-bit word
/// LLVM spelling of the same fixed-width C ABI word.
const TRACE_LLVM_WORD: &str = "i64"; // briev_reactor_trace C ABI: fixed 64-bit word

const TRACE_KIND_SIGNED: TraceWord = 0;
const TRACE_KIND_UNSIGNED: TraceWord = 1;
const TRACE_KIND_BOOL: TraceWord = 2;
const TRACE_KIND_F32: TraceWord = 3;
const TRACE_KIND_F64: TraceWord = 4;
const TRACE_KIND_PTR: TraceWord = 5;
const TRACE_KIND_UNAVAILABLE: TraceWord = 6;

impl LlvmBackend {
    pub(crate) fn reactor_trace_active(&self) -> bool {
        self.ctx.reactor_trace.active()
    }

    /// Emit the trace runtime declarations only for opted-in builds.
    pub(crate) fn emit_trace_runtime_declares(&self, out: &mut String) {
        if !self.reactor_trace_active() {
            return;
        }
        writeln!(
            out,
            "declare void @briev_reactor_trace_init(i64, i64, i64, i64)"
        )
        .ok();
        writeln!(out, "declare void @briev_reactor_trace_tick()").ok();
        writeln!(
            out,
            "declare void @briev_reactor_trace_begin(i64, ptr, i64, i64)"
        )
        .ok();
        writeln!(
            out,
            "declare void @briev_reactor_trace_value(ptr, i64, i64)"
        )
        .ok();
        writeln!(out, "declare void @briev_reactor_trace_end()").ok();
        writeln!(out, "declare void @briev_reactor_trace_tick_end()").ok();
    }

    /// Initialise runtime state once, at the head of the emitted main.
    pub(crate) fn emit_trace_init(&self, out: &mut String) {
        if !self.reactor_trace_active() {
            return;
        }
        let trace_enabled = TraceWord::from(self.ctx.reactor_trace.enabled);
        let stall_ms = self
            .ctx
            .reactor_trace
            .stall_ms
            .map_or(0 as TraceWord, |ms| {
                TraceWord::try_from(ms).unwrap_or(TraceWord::MAX)
            });
        let abort = TraceWord::from(self.ctx.reactor_trace.stall_abort);
        writeln!(
            out,
            "  call void @briev_reactor_trace_init(i64 {}, i64 {}, i64 {}, i64 {})",
            self.ctx.reactor_trace_node_count, trace_enabled, stall_ms, abort
        )
        .ok();
    }

    pub(crate) fn emit_trace_tick_begin(&self, out: &mut String) {
        if self.reactor_trace_active() {
            writeln!(out, "  call void @briev_reactor_trace_tick()").ok();
        }
    }

    pub(crate) fn emit_trace_tick_end(&self, out: &mut String) {
        if self.reactor_trace_active() {
            writeln!(out, "  call void @briev_reactor_trace_tick_end()").ok();
        }
    }

    /// Emit one node's trace record at its dispatch decision point.
    ///
    /// `fire_i1` is an i1 SSA register, or `None` for an always-firing node.
    /// Operands are snapshotted by direct scalar state loads; tracing never
    /// re-evaluates a Briev expression and therefore cannot re-run side effects.
    pub(crate) fn emit_trace_node(
        &mut self,
        out: &mut String,
        indent: &str,
        fire_i1: Option<&str>,
        txn: &Transaction,
    ) {
        if !self.reactor_trace_active() {
            return;
        }
        let Some(node_id) = self.ctx.reactor_trace_node_ids.get(&txn.name).copied() else {
            return;
        };
        let node_ptr = self.intern_trace_cstring(&txn.name);
        let worker = self.ctx.thread_plan.effective_worker_of(&txn.name);
        let fire = match fire_i1 {
            Some(reg) => {
                let fire = self.fun.gen_reg();
                writeln!(out, "{indent}{fire} = zext i1 {reg} to {TRACE_LLVM_WORD}").ok();
                fire
            }
            None => "1".to_string(),
        };
        writeln!(
            out,
            "{indent}call void @briev_reactor_trace_begin(i64 {node_id}, ptr {node_ptr}, i64 {fire}, i64 {worker})"
        )
        .ok();

        let (contract_ids, body_ids) = trace_identifier_groups(txn);
        let mut seen: HashSet<String> = HashSet::new();
        for id in contract_ids {
            if !seen.insert(id.clone()) {
                continue;
            }
            self.emit_trace_operand(out, indent, &id, true);
        }
        for id in body_ids {
            if !seen.insert(id.clone()) {
                continue;
            }
            // Body locals are implementation noise; only trace scalar state
            // and constants that can be read without re-evaluating code.
            self.emit_trace_operand(out, indent, &id, false);
        }
        writeln!(out, "{indent}call void @briev_reactor_trace_end()").ok();
    }

    fn intern_trace_cstring(&mut self, value: &str) -> String {
        let index = match self
            .ctx
            .reactor_trace_strings
            .iter()
            .position(|existing| existing == value)
        {
            Some(index) => index,
            None => {
                self.ctx.reactor_trace_strings.push(value.to_string());
                self.ctx.reactor_trace_strings.len() - 1
            }
        };
        format!("@briev.rtrace.str.{index}")
    }

    fn emit_trace_operand(
        &mut self,
        out: &mut String,
        indent: &str,
        name: &str,
        allow_unavailable: bool,
    ) -> bool {
        if let Some((kind, value)) = self.emit_trace_operand_value(out, indent, name) {
            let ptr = self.intern_trace_cstring(name);
            writeln!(
                out,
                "{indent}call void @briev_reactor_trace_value(ptr {ptr}, i64 {kind}, i64 {value})"
            )
            .ok();
            return true;
        }
        if !allow_unavailable {
            return false;
        }
        let ptr = self.intern_trace_cstring(name);
        writeln!(
            out,
            "{indent}call void @briev_reactor_trace_value(ptr {ptr}, i64 {TRACE_KIND_UNAVAILABLE}, i64 0)"
        )
        .ok();
        true
    }

    /// Load one operand as `(kind, i64-bits)`. Returns `None` for aggregates,
    /// unknown locals, and other values that cannot be formatted safely.
    fn emit_trace_operand_value(
        &mut self,
        out: &mut String,
        indent: &str,
        name: &str,
    ) -> Option<(TraceWord, String)> {
        if let Some(&idx) = self.ctx.field_index_map.get(name) {
            return self.emit_trace_field_load(out, indent, idx);
        }
        let constant = self
            .ctx
            .constants
            .get(name)
            .map(|(ty, expr)| (ty.clone(), expr.clone()));
        if let Some(&value) = self.ctx.const_values.get(name) {
            let kind = constant
                .as_ref()
                .map_or(TRACE_KIND_SIGNED, |(ty, _)| self.trace_int_kind(ty));
            let reg = self.fun.gen_reg();
            writeln!(out, "{indent}{reg} = add {TRACE_LLVM_WORD} 0, {value}").ok();
            return Some((kind, reg));
        }
        let (ty, expr) = constant?;
        match expr {
            Expr::Decimal(value) => {
                let kind = self.trace_int_kind(&ty);
                let reg = self.fun.gen_reg();
                writeln!(out, "{indent}{reg} = add {TRACE_LLVM_WORD} 0, {value}").ok();
                Some((kind, reg))
            }
            Expr::Bool(value) => {
                let reg = self.fun.gen_reg();
                writeln!(
                    out,
                    "{indent}{reg} = add {TRACE_LLVM_WORD} 0, {}",
                    TraceWord::from(value)
                )
                .ok();
                Some((TRACE_KIND_BOOL, reg))
            }
            Expr::Float(value) => {
                let reg = self.fun.gen_reg();
                let width = self.float_category_bits(&ty).unwrap_or(64);
                let (kind, bits) = if width <= 32 {
                    (TRACE_KIND_F32, u64::from((value as f32).to_bits()))
                } else {
                    (TRACE_KIND_F64, value.to_bits())
                };
                writeln!(out, "{indent}{reg} = add {TRACE_LLVM_WORD} 0, {bits}").ok();
                Some((kind, reg))
            }
            _ => None,
        }
    }

    fn emit_trace_field_load(
        &mut self,
        out: &mut String,
        indent: &str,
        idx: usize,
    ) -> Option<(TraceWord, String)> {
        let llvm_ty = self.ctx.field_types.get(idx)?.clone();
        let briev_ty = self
            .ctx
            .field_briev_types
            .get(idx)
            .cloned()
            .unwrap_or_else(Type::int);
        if !trace_scalar_type(&llvm_ty) {
            return None;
        }
        let kind = self.trace_field_kind(&briev_ty, &llvm_ty);
        let gep = self.fun.gen_reg();
        writeln!(
            out,
            "{indent}{gep} = getelementptr inbounds %State, ptr %state, i32 0, i32 {idx}"
        )
        .ok();
        self.emit_trace_field_value(
            out,
            indent,
            TraceFieldValue {
                gep: &gep,
                llvm_ty: &llvm_ty,
                kind,
            },
        )
    }

    fn emit_trace_field_value(
        &mut self,
        out: &mut String,
        indent: &str,
        field: TraceFieldValue<'_>,
    ) -> Option<(TraceWord, String)> {
        match field.llvm_ty {
            "ptr" | "i8*" => Some(self.emit_trace_ptr_load(out, indent, field.gep)),
            "float" | "double" => {
                Some(self.emit_trace_float_load(out, indent, field.gep, field.llvm_ty))
            }
            _ => self.emit_trace_int_load(
                out,
                indent,
                TraceIntLoad {
                    gep: field.gep,
                    llvm_ty: field.llvm_ty,
                    kind: field.kind,
                },
            ),
        }
    }

    fn trace_field_kind(&self, briev_ty: &Type, llvm_ty: &str) -> TraceWord {
        if self.is_protocol_member(briev_ty, "Bool") {
            return TRACE_KIND_BOOL;
        }
        let is_ptr = matches!(briev_ty, Type::Ptr(_) | Type::PtrConst(_))
            || llvm_ty == "ptr"
            || llvm_ty.ends_with('*');
        if is_ptr {
            return TRACE_KIND_PTR;
        }
        if self.is_protocol_member(briev_ty, "UInt") {
            return TRACE_KIND_UNSIGNED;
        }
        TRACE_KIND_SIGNED
    }

    fn emit_trace_ptr_load(
        &mut self,
        out: &mut String,
        indent: &str,
        gep: &str,
    ) -> (TraceWord, String) {
        let loaded = self.fun.gen_reg();
        let value = self.fun.gen_reg();
        writeln!(out, "{indent}{loaded} = load ptr, ptr {gep}, align 8").ok();
        writeln!(
            out,
            "{indent}{value} = ptrtoint ptr {loaded} to {TRACE_LLVM_WORD}"
        )
        .ok();
        (TRACE_KIND_PTR, value)
    }

    fn emit_trace_float_load(
        &mut self,
        out: &mut String,
        indent: &str,
        gep: &str,
        llvm_ty: &str,
    ) -> (TraceWord, String) {
        let loaded = self.fun.gen_reg();
        let value = self.fun.gen_reg();
        if llvm_ty == "float" {
            let bits32 = self.fun.gen_reg();
            writeln!(out, "{indent}{loaded} = load float, ptr {gep}, align 4").ok();
            writeln!(out, "{indent}{bits32} = bitcast float {loaded} to i32").ok();
            writeln!(
                out,
                "{indent}{value} = zext i32 {bits32} to {TRACE_LLVM_WORD}"
            )
            .ok();
            return (TRACE_KIND_F32, value);
        }
        writeln!(out, "{indent}{loaded} = load double, ptr {gep}, align 8").ok();
        writeln!(
            out,
            "{indent}{value} = bitcast double {loaded} to {TRACE_LLVM_WORD}"
        )
        .ok();
        (TRACE_KIND_F64, value)
    }

    fn emit_trace_int_load(
        &mut self,
        out: &mut String,
        indent: &str,
        spec: TraceIntLoad<'_>,
    ) -> Option<(TraceWord, String)> {
        let TraceIntLoad { gep, llvm_ty, kind } = spec;
        let loaded = self.fun.gen_reg();
        let value = self.fun.gen_reg();
        let extend = if kind == TRACE_KIND_UNSIGNED {
            "zext"
        } else {
            "sext"
        };
        match llvm_ty {
            "i1" => {
                writeln!(out, "{indent}{loaded} = load i1, ptr {gep}, align 1").ok();
                writeln!(
                    out,
                    "{indent}{value} = zext i1 {loaded} to {TRACE_LLVM_WORD}"
                )
                .ok();
                let kind = if kind == TRACE_KIND_UNSIGNED {
                    TRACE_KIND_UNSIGNED
                } else {
                    TRACE_KIND_BOOL
                };
                Some((kind, value))
            }
            "i8" if kind == TRACE_KIND_BOOL => {
                writeln!(out, "{indent}{loaded} = load i8, ptr {gep}, align 1").ok();
                writeln!(
                    out,
                    "{indent}{value} = zext i8 {loaded} to {TRACE_LLVM_WORD}"
                )
                .ok();
                Some((kind, value))
            }
            "i8" => {
                writeln!(out, "{indent}{loaded} = load i8, ptr {gep}, align 1").ok();
                writeln!(
                    out,
                    "{indent}{value} = {extend} i8 {loaded} to {TRACE_LLVM_WORD}"
                )
                .ok();
                Some((kind, value))
            }
            "i16" | "i32" => {
                let align = if llvm_ty == "i16" { 2 } else { 4 };
                writeln!(
                    out,
                    "{indent}{loaded} = load {llvm_ty}, ptr {gep}, align {align}"
                )
                .ok();
                writeln!(
                    out,
                    "{indent}{value} = {extend} {llvm_ty} {loaded} to {TRACE_LLVM_WORD}"
                )
                .ok();
                Some((kind, value))
            }
            _ if llvm_ty == TRACE_LLVM_WORD => {
                writeln!(
                    out,
                    "{indent}{value} = load {TRACE_LLVM_WORD}, ptr {gep}, align 8"
                )
                .ok();
                Some((kind, value))
            }
            _ => None,
        }
    }

    /// Signed vs unsigned presentation for scalar integer constants/fields.
    /// The runtime formats kind 1 with `%llu` and kind 0 with `%lld`.
    fn trace_int_kind(&self, ty: &Type) -> TraceWord {
        if self.is_protocol_member(ty, "Bool") {
            TRACE_KIND_BOOL
        } else if self.is_protocol_member(ty, "UInt") {
            TRACE_KIND_UNSIGNED
        } else {
            TRACE_KIND_SIGNED
        }
    }
}

struct TraceIntLoad<'a> {
    gep: &'a str,
    llvm_ty: &'a str,
    kind: TraceWord,
}

struct TraceFieldValue<'a> {
    gep: &'a str,
    llvm_ty: &'a str,
    kind: TraceWord,
}

fn trace_scalar_type(llvm_ty: &str) -> bool {
    matches!(
        llvm_ty,
        "ptr" | "i8*" | "float" | "double" | "i1" | "i8" | "i16" | "i32"
    ) || llvm_ty == TRACE_LLVM_WORD
}

/// Identifiers relevant to a node, in deterministic source order.
///
/// Contract identifiers come first (always reported, even when untraceable).
/// Body identifiers follow and are filtered to scalar state/constant values at
/// emission time. This includes the completion-counter and sibling-guard
/// operands that motivated #278 even though they live in the body rather than
/// directly in the contract.
fn trace_identifier_groups(txn: &Transaction) -> (Vec<String>, Vec<String>) {
    let mut contract = Vec::new();
    collect_expr_names(&txn.contract.pre_condition, &mut contract);
    collect_expr_names(&txn.contract.post_condition, &mut contract);

    let mut body = Vec::new();
    crate::ast::visit::walk_stmts(&txn.body, &mut |expr| {
        if let Expr::Identifier(name) = expr {
            body.push(name.clone());
        }
    });
    (contract, body)
}

fn collect_expr_names(expr: &Expr, out: &mut Vec<String>) {
    crate::ast::visit::walk_expr(expr, &mut |node| {
        if let Expr::Identifier(name) = node {
            out.push(name.clone());
        }
    });
}
