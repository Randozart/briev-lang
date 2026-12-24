//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//

use super::{LlvmBackend, TypedRegister};
use crate::ast::{BinaryOpKind, Expr, Statement, Type};
use std::collections::HashMap;
use std::fmt::Write;

#[derive(Clone, Copy)]
struct LogicalInputs<'a> {
    left: &'a Expr,
    right: &'a Expr,
    exit: bool,
}

struct LogicalScope {
    pointers: HashMap<String, String>,
    fields: HashMap<usize, (String, String)>,
    values: HashMap<String, String>,
}

impl LlvmBackend {
    fn logical_scope(&self) -> LogicalScope {
        LogicalScope {
            pointers: self.fun.canonical_ptrs.clone(),
            fields: self.fun.state_ptr_cache.clone(),
            values: self.fun.last_val_temps.clone(),
        }
    }

    fn merge_logical_scope(&mut self, before: LogicalScope) {
        // 2026-10-22: RHS-only registers do not dominate the skipped edge.
        // Keep only unchanged incoming caches; invalidations stay invalidated.
        self.fun
            .canonical_ptrs
            .retain(|key, value| before.pointers.get(key) == Some(value));
        self.fun
            .state_ptr_cache
            .retain(|key, value| before.fields.get(key) == Some(value));
        self.fun
            .last_val_temps
            .retain(|key, value| before.values.get(key) == Some(value));
        self.fun
            .last_val_types
            .retain(|key, _| self.fun.last_val_temps.contains_key(key));
    }

    pub(super) fn parameter_is_reassigned(body: &[Statement], name: &str) -> bool {
        let mut found = false;
        let mut inspect = |lhs: &Expr| {
            if matches!(lhs, Expr::Identifier(value) if value == name) {
                found = true;
            }
        };
        crate::ast::visit::walk_assign_targets(body, &mut inspect);
        crate::ast::visit::walk_stmts(body, &mut |expression| {
            if let Expr::Block(statements) = expression {
                crate::ast::visit::walk_assign_targets(statements, &mut inspect);
            }
        });
        found
    }

    // 2026-10-22: assignment-site demotion loses the incoming value when a
    // lazy branch is skipped. Bind mutable parameters at entry in their ABI
    // type, including pointers and vectors; no machine-word boxing is needed.
    pub(super) fn bind_mutable_parameter(
        &mut self,
        out: &mut String,
        name: &str,
        ty: &Type,
        raw: &str,
    ) {
        // 2026-10-25: parameter slots are emitted before the body's %t
        // counter is reset; sharing the %t namespace produced duplicate
        // definitions in large functions (browser_catalogue_scan %t48).
        let slot = self.fun.next_reg_with_prefix("ps");
        let physical = self.llvm_type(ty);
        writeln!(out, "  {} = alloca {}", slot, physical).ok();
        writeln!(out, "  store {} {}, ptr {}", physical, raw, slot).ok();
        self.fun.let_bindings.insert(name.to_string(), slot.clone());
        self.fun
            .let_binding_types
            .insert(name.to_string(), ty.clone());
        self.fun
            .let_original_types
            .insert(name.to_string(), ty.clone());
        self.fun.let_binding_allocas.insert(slot.clone());
        self.fun.native_parameter_slots.insert(slot);
    }

    // 2026-10-22: logical operators license evaluation of the RHS only on one
    // edge. Register-level and/or cannot implement that rule for calls, traps
    // or guarded reads. Dedicated predecessors keep nested control-flow phis
    // valid without stack slots. Retire only into an equivalent shared CFG IR.
    //
    // 2026-11-13 (H5 phase C): the fast-path predicate and the register-level
    // emission are shared with the HIR arm (`emit_short_circuit_hir`); the
    // HIR twins of the two syntactic predicates mirror the AST matches
    // one-for-one (to_ast's literal map is 1:1), so fast-vs-CFG routing can
    // never diverge between the two paths.
    pub(super) fn short_circuit_register_fast(
        left: super::emit_expr::ExprView<'_>,
        right: super::emit_expr::ExprView<'_>,
    ) -> bool {
        Self::view_is_side_effect_free(right)
            && !Self::view_contains_beginprogram(left)
            && !Self::view_contains_beginprogram(right)
    }

    pub(super) fn view_is_side_effect_free(view: super::emit_expr::ExprView<'_>) -> bool {
        match view {
            super::emit_expr::ExprView::Ast(e) => Self::expr_is_side_effect_free(e),
            super::emit_expr::ExprView::Hir(h) => Self::hir_is_side_effect_free(h),
        }
    }

    pub(super) fn view_contains_beginprogram(view: super::emit_expr::ExprView<'_>) -> bool {
        match view {
            super::emit_expr::ExprView::Ast(e) => Self::expr_contains_beginprogram(e),
            super::emit_expr::ExprView::Hir(h) => Self::hir_contains_beginprogram(h),
        }
    }

    /// HIR twin of `expr_is_side_effect_free`. Conservative: any kind not
    /// listed answers false (the CFG form is always safe); true only where
    /// the AST match above answers true for the `to_ast` image. `Div`/`Mod`/
    /// `Shl`/`Shr` are excluded for the same speculation-safety reason.
    fn hir_is_side_effect_free(expr: &crate::hir::expr::HirExpr) -> bool {
        use crate::hir::expr::{HirExprKind as K, HirLiteral as L};
        match &expr.kind {
            K::Literal(L::BeginProgram) => false,
            K::Literal(_) | K::Identifier(_) | K::UnitLiteral { .. } => true,
            K::Binary { op, left, right } => {
                !Self::binop_can_trap(*op)
                    && Self::hir_is_side_effect_free(left)
                    && Self::hir_is_side_effect_free(right)
            }
            K::Unary { inner, .. }
            | K::Cast { inner, .. }
            | K::Field {
                receiver: inner, ..
            } => Self::hir_is_side_effect_free(inner),
            _ => false,
        }
    }

    /// HIR twin of `expr_contains_beginprogram`. `BeginProgram` reaches HIR
    /// as a literal (`HirLiteral::BeginProgram`); the recursion mirrors the
    /// AST walk.
    fn hir_contains_beginprogram(expr: &crate::hir::expr::HirExpr) -> bool {
        use crate::hir::expr::{HirExprKind as K, HirLiteral as L};
        match &expr.kind {
            K::Literal(L::BeginProgram) => true,
            K::Binary { left, right, .. } => {
                Self::hir_contains_beginprogram(left) || Self::hir_contains_beginprogram(right)
            }
            K::Unary { inner, .. }
            | K::Cast { inner, .. }
            | K::Field {
                receiver: inner, ..
            }
            | K::Deref(inner)
            | K::AddrOf(inner)
            | K::Consume(inner)
            | K::Await(inner) => Self::hir_contains_beginprogram(inner),
            _ => false,
        }
    }

    /// The register-level and/or fast path over expression views (both sides
    /// emit through `emit_view_expr`). Callers must have checked
    /// `short_circuit_register_fast` first; a false answer selects the CFG
    /// form instead.
    pub(super) fn short_circuit_register_level(
        &mut self,
        out: &mut String,
        operands: (
            super::emit_expr::ExprView<'_>,
            super::emit_expr::ExprView<'_>,
        ),
        short_value: bool,
        indent: &str,
    ) -> TypedRegister {
        let left = super::emit_expr::emit_view_expr(self, out, operands.0, indent);
        let right = super::emit_expr::emit_view_expr(self, out, operands.1, indent);
        let left_truth = self.logical_truth(out, &left, indent);
        let right_truth = self.logical_truth(out, &right, indent);
        let raw = self.fun.gen_reg();
        let opcode = if short_value { "or" } else { "and" };
        writeln!(
            out,
            "{indent}{raw} = {opcode} i1 {left_truth}, {right_truth}"
        )
        .ok();
        let result = self.fun.gen_reg();
        writeln!(out, "{indent}{result} = zext i1 {raw} to i8").ok();
        TypedRegister {
            name: result,
            ty: Type::bool_(),
        }
    }

    pub(super) fn emit_short_circuit(
        &mut self,
        out: &mut String,
        operands: (&Expr, &Expr),
        short_value: bool,
        indent: &str,
    ) -> TypedRegister {
        // The CFG form exists to license side effects and traps on the RHS.
        // A literal/arithmetic RHS has neither, so the old register-level and/or
        // is semantically identical and lets LLVM keep the hot guard branch
        // straight-line (ws_frame pays measurably for the control flow).
        if Self::short_circuit_register_fast(
            super::emit_expr::ExprView::Ast(operands.0),
            super::emit_expr::ExprView::Ast(operands.1),
        ) {
            return self.short_circuit_register_level(
                out,
                (
                    super::emit_expr::ExprView::Ast(operands.0),
                    super::emit_expr::ExprView::Ast(operands.1),
                ),
                short_value,
                indent,
            );
        }
        self.emit_logical_control(
            out,
            LogicalInputs {
                left: operands.0,
                right: operands.1,
                exit: false,
            },
            short_value,
            indent,
        )
    }

    /// 2026-11-13 (H5 phase C): the HIR And/Or entry. `Some` when the
    /// register-level fast path applies (identical predicate to the AST
    /// path); `None` declines to whole-expression conversion, keeping the
    /// CFG form on today's AST routing. The caller additionally gates on
    /// operand losslessness before emission (the view path cannot fall back
    /// mid-emission).
    pub(super) fn emit_short_circuit_hir(
        &mut self,
        out: &mut String,
        operands: (
            super::emit_expr::ExprView<'_>,
            super::emit_expr::ExprView<'_>,
        ),
        short_value: bool,
        indent: &str,
    ) -> Option<TypedRegister> {
        if !Self::short_circuit_register_fast(operands.0, operands.1) {
            return None;
        }
        Some(self.short_circuit_register_level(out, operands, short_value, indent))
    }

    pub(super) fn emit_exit_short_circuit(
        &mut self,
        out: &mut String,
        operands: (&Expr, &Expr),
        short_value: bool,
        indent: &str,
    ) -> TypedRegister {
        self.emit_logical_control(
            out,
            LogicalInputs {
                left: operands.0,
                right: operands.1,
                exit: true,
            },
            short_value,
            indent,
        )
    }

    fn emit_logical_control(
        &mut self,
        out: &mut String,
        inputs: LogicalInputs<'_>,
        short_value: bool,
        indent: &str,
    ) -> TypedRegister {
        self.fun.invalidate_state_value_cache();
        let left = self.logical_operand(out, inputs.left, inputs.exit, indent);
        if self.fun.terminated {
            self.fun.invalidate_state_value_cache();
            return TypedRegister {
                name: "0".into(),
                ty: Type::bool_(),
            };
        }
        let condition = self.logical_truth(out, &left, indent);
        let identity = self.fun.gen_reg();
        let identity = identity.trim_start_matches('%');
        let short = format!("logical.short.{identity}");
        let rhs = format!("logical.rhs.{identity}");
        let rhs_done = format!("logical.value.{identity}");
        let merge = format!("logical.end.{identity}");
        let (on_true, on_false) = if short_value {
            (&short, &rhs)
        } else {
            (&rhs, &short)
        };
        writeln!(
            out,
            "{indent}br i1 {condition}, label %{on_true}, label %{on_false}"
        )
        .ok();
        writeln!(out, "{short}:\n{indent}br label %{merge}\n{rhs}:").ok();
        self.fun.cur_block = Some(rhs);
        let scope = self.logical_scope();
        let value = self.logical_rhs(out, inputs, indent);
        self.merge_logical_scope(scope);
        if value.is_some() {
            writeln!(
                out,
                "{indent}br label %{rhs_done}\n{rhs_done}:\n{indent}br label %{merge}"
            )
            .ok();
        }
        writeln!(out, "{merge}:").ok();
        let result = self.fun.gen_reg();
        let constant = u8::from(short_value);
        let incoming =
            value.map_or_else(String::new, |value| format!(", [ {value}, %{rhs_done} ]"));
        writeln!(
            out,
            "{indent}{result} = phi i8 [ {constant}, %{short} ]{incoming}"
        )
        .ok();
        self.fun.cur_block = Some(merge);
        self.fun.terminated = false;
        self.fun.invalidate_state_value_cache();
        TypedRegister {
            name: result,
            ty: Type::bool_(),
        }
    }

    fn expr_contains_beginprogram(expr: &Expr) -> bool {
        match expr {
            Expr::BeginProgram => true,
            Expr::BinaryOp(_, left, right) | Expr::Within(left, right) => {
                Self::expr_contains_beginprogram(left) || Self::expr_contains_beginprogram(right)
            }
            Expr::UnaryOp(_, inner)
            | Expr::Cast(inner, _)
            | Expr::Field(inner, _)
            | Expr::Deref(inner)
            | Expr::AddrOf(inner)
            | Expr::Consume(inner)
            | Expr::Await(inner) => Self::expr_contains_beginprogram(inner),
            _ => false,
        }
    }

    /// Conservative "safe to evaluate speculatively": no call, memory access,
    /// control flow, consumption, plugin boundary, OR trapping/UB arithmetic. A
    /// false answer merely uses the safe short-circuit CFG; it never changes
    /// semantics.
    ///
    /// 2026-11-26: purity is NOT speculation safety. The `&&`/`||` register
    /// fast path evaluates the RHS eagerly before the branch, so an operand
    /// that is UB for some inputs runs even when the left side would have
    /// short-circuited it (`e != 0 && s / e > 0` divides by zero; `e < 64 &&
    /// (s << e) > 0` shifts by >= the width). BUGS.md 2026-11-09. Excluding
    /// those ops routes the operand through the lazy CFG.
    fn expr_is_side_effect_free(expr: &Expr) -> bool {
        match expr {
            // `beginprogram` participates in reactor bootstrap edge state;
            // even inside an otherwise pure predicate, keep the lazy CFG the
            // precondition contract expects.
            Expr::BeginProgram => false,
            Expr::Quoted(_)
            | Expr::Decimal(_)
            | Expr::Char(_)
            | Expr::TaggedLiteral(_, _)
            | Expr::TaggedQuotedLiteral(_, _)
            | Expr::Bool(_)
            | Expr::Float(_)
            | Expr::Identifier(_)
            | Expr::UnitLiteral { .. } => true,
            Expr::BinaryOp(kind, left, right) => {
                !Self::binop_can_trap(*kind)
                    && Self::expr_is_side_effect_free(left)
                    && Self::expr_is_side_effect_free(right)
            }
            Expr::Within(left, right) => {
                Self::expr_is_side_effect_free(left) && Self::expr_is_side_effect_free(right)
            }
            Expr::UnaryOp(_, inner) | Expr::Cast(inner, _) | Expr::Field(inner, _) => {
                Self::expr_is_side_effect_free(inner)
            }
            _ => false,
        }
    }

    /// True for the binary ops that are UB/poison for some operand values, so
    /// they are unsafe to evaluate speculatively (eagerly, on a path the
    /// guard may not take). `Div`/`Mod` divide by zero; `Shl`/`Shr` shift by
    /// >= the bit width. Wrapping `Add`/`Sub`/`Mul`, the bitwise ops, and
    /// comparisons are total.
    fn binop_can_trap(kind: BinaryOpKind) -> bool {
        matches!(
            kind,
            BinaryOpKind::Div | BinaryOpKind::Mod | BinaryOpKind::Shl | BinaryOpKind::Shr
        )
    }

    fn logical_rhs(
        &mut self,
        out: &mut String,
        inputs: LogicalInputs<'_>,
        indent: &str,
    ) -> Option<String> {
        let value = self.logical_operand(out, inputs.right, inputs.exit, indent);
        if self.fun.terminated {
            return None;
        }
        let truth = self.logical_truth(out, &value, indent);
        let result = self.fun.gen_reg();
        writeln!(out, "{indent}{result} = zext i1 {truth} to i8").ok();
        Some(result)
    }

    fn logical_operand(
        &mut self,
        out: &mut String,
        expression: &Expr,
        exit: bool,
        indent: &str,
    ) -> TypedRegister {
        if !exit {
            return self.emit_expr(out, expression, indent);
        }
        // Exit fields intentionally read committed state rather than an earlier
        // SSA snapshot. Exit arithmetic/comparisons return i64; ordinary call
        // and literal fallbacks retain their actual type until Bool coercion.
        match expression {
            Expr::Identifier(name) if self.ctx.field_index_map.contains_key(name) => {
                TypedRegister {
                    name: self.emit_exit_expr(out, expression, indent),
                    ty: Type::bits(64),
                }
            }
            Expr::BinaryOp(..) | Expr::UnaryOp(..) => TypedRegister {
                name: self.emit_exit_expr(out, expression, indent),
                ty: Type::bits(64),
            },
            _ => self.emit_expr(out, expression, indent),
        }
    }

    fn logical_truth(&mut self, out: &mut String, value: &TypedRegister, indent: &str) -> String {
        let value = self.coerce_to_i8_bool(out, indent, value);
        let truth = self.fun.gen_reg();
        writeln!(out, "{indent}{truth} = icmp ne i8 {}, 0", value.name).ok();
        truth
    }
}
