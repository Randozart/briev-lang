// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
use super::{
    LlvmBackend,
    emit_stmt::{ForeachBody, emit_foreach_statement},
};
use crate::ast::{Expr, Statement, Transaction};
use std::fmt::Write;

impl LlvmBackend {
    pub(super) fn emit_overwrite_loop(
        &mut self,
        out: &mut String,
        txn: &Transaction,
        index: usize,
    ) -> bool {
        if self.ctx.overwrite_loops.is_empty() || self.ctx.int_bits != 64 || index == 0 {
            return false;
        }
        let loop_stmt @ Statement::Foreach {
            item,
            list,
            body,
            modifiers,
            ..
        } = &txn.body[index]
        else {
            return false;
        };
        let Some(p) = self.ctx.overwrite_loops.get(&(txn.name.clone(), index)) else {
            return false;
        };
        if p.statement != txn.body[index]
            || p.declaration != txn.body[index - 1]
            || !self.has_publication_slot(p)
        {
            return false;
        }
        let value = self.emit_expr(out, &Expr::Identifier(p.receiver.clone()), "  ");
        let address = self.fun.gen_reg();
        self.inttoptr_word(out, "  ", &address, &value.name);
        let mod_names: Vec<String> = modifiers.iter().map(|m| m.name.clone()).collect();
        emit_foreach_statement(
            self,
            out,
            "  ",
            super::emit_stmt::ForeachMeta {
                item,
                list,
                stmt: loop_stmt,
                modifiers: &mod_names,
            },
            ForeachBody::Overwrite(body, address),
        );
        true
    }
    fn has_publication_slot(
        &self,
        output: &crate::analysis::reclamation::overwrite_loop::Output,
    ) -> bool {
        if !self.ctx.obj_types.contains(&output.ty)
            || self.ctx.packed_structs.contains(&output.ty)
            || self.ctx.unions.contains(&output.ty)
            || self
                .atomic_field_ordering(&output.ty, &output.field)
                .is_some()
        {
            return false;
        }
        let Some([(field, ty)]) = self.get_struct_fields(&output.ty) else {
            return false;
        };
        field == &output.field
            && self.value_slot_llvm_type(ty) == "ptr"
            && self.field_storage_size(ty) >= self.ctx.pointer_bytes()
            && self.get_local(&output.receiver).is_some()
    }
}

// Markers are consumed only in a proven process frame. If the enclosing
// runtime gate is disabled they are ordinary LLVM comments.
pub(super) fn boundary(out: &mut String, line: &str) {
    let Some(rest) = line.trim().strip_prefix("; briev.overwrite.") else {
        return;
    };
    let kept = "%briev.kept.frame";
    let batch = "%briev.batch.frame";
    if rest == "storage" {
        for frame in [kept, batch] {
            writeln!(out, "  {frame} = alloca {{ ptr, ptr, ptr }}, align 8").ok();
        }
        return;
    }
    let mut parts = rest.split_ascii_whitespace();
    let (Some(op), Some(id)) = (parts.next(), parts.next()) else {
        return;
    };
    match (op, parts.next()) {
        ("start", None) => {
            writeln!(out, "  call void @__briev_region_enter(ptr {kept})").ok();
        }
        ("enter", None) => {
            writeln!(out, "  call void @__briev_region_enter(ptr {batch})").ok();
        }
        ("advance", Some(addr)) => {
            writeln!(out,"  %briev.after.{id} = load ptr, ptr {addr}, align 1\n  call void @__briev_region_replace(ptr {kept}, ptr {batch}, ptr %briev.after.{id})").ok();
        }
        ("finish", None) => {
            writeln!(out, "  call void @__briev_region_commit(ptr {kept})").ok();
        }
        _ => {}
    }
}
