// ── Expression Codegen Dispatch ────────────────────────────────────────
// 2026-07-12: Phase 4 — Emit LLVM IR for all unified Expr variants.
// Flat dispatch: each Expr variant mapped to named helper or submodule.
// Contains critical optimization history — handle with care.
//
// 2026-06-13: equality_saturation::simplify() REMOVED — exponential blowup
// on deeply nested || chains (32+ terms = 13M+ calls). LLVM -O3 does the same.
// See patches/2026-06-13-remove-simplify-from-emit-expr.patch for exact removed code.
//
// 2026-11-13 (H5 phase C, expression slice): HIR-native dispatch now covers
// Match (scrutinee, patterns, guards, bodies), Slice, StructLiteral, Tuple,
// and Field. The `to_ast` crossings that remain are AST-shaped CALLEE
// surfaces, each left with its reason:
//   - Index: the helper threads the index expression into `emit_method_call`
//     for tier-2 `op At` inlining, and `MaskIndexOperands` stores the AST
//     receiver. Porting needs the method-call family first.
//   - MethodCall: CONVERTED (2026-11-13): receiver crosses as `ExprView`
//     (prefix/deref/field probes read the view; dyn collection-element and
//     concrete recovery use `index_object_identifier` /
//     `struct_literal_type_name`), args cross as `ArgsView`. The UFCS
//     desugar leaf converts via `as_ast_leaf`/`as_ast` (documented: the
//     desugared `Expr::Call` is AST-shaped). Reflect is CONVERTED:
//     `emit_reflection` takes an `ExprView`, gated by `hir_expr_lossless`.
//   - Call: intrinsic / enum-constructor / struct-constructor / frgn callee
//     surfaces take AST argument slices. Ordinary user-call arguments are
//     already emitted through the HIR operand path; the eager slice is the
//     reconstructibility gate for those AST-only callee surfaces.
//   - short-circuit Binary: CONVERTED for the register-level fast path
//     (2026-11-13): `emit_short_circuit_hir` shares the exact predicate
//     (`short_circuit_register_fast`) and emission with the AST path; the
//     CFG form (impure RHS / beginprogram) declines to whole-expression
//     conversion, keeping today's AST routing.
//   - Block children: `to_ast::stmt` supplies the SOURCE statement to the
//     statement seam's splice fallback. It is not a dispatch reconstruction,
//     and stays necessary while the families above can decline.
//   - Match `List` arm bodies: accepted collection-witness constructor
//     exception (needs the declared result type to construct via the
//     collection ops).
// 2026-06-28: fix empty-indent emit_expr — default indent prevents %t{N} violations.

use crate::analysis::generic_specialization::{mangle_specialization, unify_generic_binding};
use crate::ast::*;
use crate::ast::{Expr, Statement, Type};
use crate::backend::llvm::divrem::DivRemProof;
use crate::backend::llvm::emit_stmt;
use crate::backend::llvm::helpers::WordImageCopy;

/// 2026-10-07 (frgn void signature agreement): build the `call` line for a
/// foreign symbol. A void callee emits `call void @sym(args)` (no result
/// assignment); otherwise `%dst = call ret @sym(args)`. Shared by the direct
/// (`emit_direct_frgn_call`) and bridge (`emit_bridge_frgn_call`) emitters so
/// the call form can never disagree with the `declare` loop
/// (`ResultType::is_void`, llvm/mod.rs). `dst`/`ret_llvm` are ignored when
/// `is_void` — pass `""` for `dst` to make that explicit at the call site.
fn frgn_call_line(is_void: bool, dst: &str, ret_llvm: &str, symbol: &str, args: &str) -> String {
    if is_void {
        format!("call void @{}({})", symbol, args)
    } else {
        format!("{} = call {} @{}({})", dst, ret_llvm, symbol, args)
    }
}

/// 2026-08-07 (Phase 7): the source of a Boolean mask in `data[mask]` — a
/// compile-time Boolean list literal, or a Bool[N] state field (by its %State
/// field index).
enum MaskSource {
    Constant(Vec<bool>),
    StateField(usize),
}

/// 2026-08-07 (object instance pools): the operands of a mask index — the object
/// expression + register, and the mask source. Bundled so
/// `emit_masked_index` stays under the parameter budget.
struct MaskIndexOperands<'a> {
    obj: &'a Expr,
    obj_reg: &'a TypedRegister,
    source: MaskSource,
}

/// 2026-12-23: a fixed-array value being stored through a destination pointer.
/// The declared array type travels beside the value so a pointer-to-array place
/// and a by-value aggregate image share one store path.
pub(crate) struct FixedArrayStoreValue<'a> {
    pub value: &'a TypedRegister,
    pub array_ty: &'a Type,
    pub destination: &'a str,
}

/// 2026-08-07 (object instance pools): everything a member body needs — the
/// receiver (a boxed struct address OR an unpacked instance prefix), the
/// member top-level, and the bound argument registers. Bundled so
/// `emit_member_body` stays under the parameter budget.
/// 2026-08-15 (coll grow-on-full): the scaffolded push member's grow guard —
/// `when len == cap { <grow action> }` — the FIRST statement of the synthesized
/// InsertAt body (`coll_scaffold::synth_push`). Identified structurally so the
/// backend can strip it when the frontend proves the coll cannot overflow
/// (`ctx.coll_safe_txns`). The grow action is a side-effect expression
/// (`Resize#(#Self, cap*2)` or a declared `op Grow` binding call).
fn is_grow_guard(stmt: &crate::ast::top::Statement) -> bool {
    let crate::ast::top::Statement::Guarded(cond, then_b) = stmt else {
        return false;
    };
    let len_cap_compare = matches!(
        cond,
        crate::ast::Expr::BinaryOp(
            crate::ast::BinaryOpKind::Eq,
            l,
            r,
        ) if (is_ident(l.as_ref(), "len") && is_ident(r.as_ref(), "cap"))
            || (is_ident(l.as_ref(), "cap") && is_ident(r.as_ref(), "len"))
    );
    len_cap_compare
        && then_b
            .iter()
            .all(|s| matches!(s, crate::ast::Statement::Expression(_)))
}

fn is_ident(e: &crate::ast::Expr, name: &str) -> bool {
    matches!(e, crate::ast::Expr::Identifier(n) if n == name)
}

/// 2026-08-17 (Phase B): literal-only compile-time check for tuple element
/// deferral. A deferred element's materialization moves to the loop preheader,
/// so it must not reference body-defined registers. Literals (Decimal, Char,
/// TaggedLiteral, TaggedQuotedLiteral, Bool, Float) emit operand-free adds; any
/// Identifier/Field/Call element is body-defined and stays inline.
pub(crate) fn is_compile_time_const(e: &Expr) -> bool {
    matches!(
        e,
        Expr::Decimal(_)
            | Expr::Char(_)
            | Expr::TaggedLiteral(..)
            | Expr::TaggedQuotedLiteral(..)
            | Expr::Bool(_)
            | Expr::Float(_)
    )
}

/// 2026-11-13 (H5 phase C): HIR twin of `is_compile_time_const`. Matches the
/// same literal set the AST predicate accepts (`Quoted`/`Bytes` and
/// `BeginProgram` are NOT compile-time-constant for the preheader-allocation
/// decision).
fn is_hir_compile_time_const(e: &crate::hir::expr::HirExpr) -> bool {
    use crate::hir::expr::{HirExprKind, HirLiteral};
    matches!(
        &e.kind,
        HirExprKind::Literal(
            HirLiteral::Int(_)
                | HirLiteral::Char(_)
                | HirLiteral::TaggedInt(..)
                | HirLiteral::TaggedBytes(..)
                | HirLiteral::Bool(_)
                | HirLiteral::Float(_)
        )
    )
}

pub(crate) struct MemberInvocation<'a> {
    pub recv_reg: &'a TypedRegister,
    pub type_name: &'a str,
    pub member: &'a crate::ast::TopLevel,
    pub arg_regs: &'a [(String, Type)],
    /// (instance prefix, pool row register) — "0" for a static instance.
    pub prefix: Option<(String, String)>,
}

/// 2026-10-15 (type-dependent member statefulness): the bare nominal name of a
/// concrete type binding, for looking it up in `type_stateful_members`
/// (`Custom("GrowBuf")` / `Applied("Stack", …)` → the base name). Compound and
/// primitive shapes without a nominal head have no obj members, so `None`.
fn concrete_type_name(ty: &Type) -> Option<&str> {
    match ty {
        Type::Custom(n) => Some(n.as_str()),
        Type::Applied(n, _) | Type::Generic(n, _) => Some(n.as_str()),
        _ => None,
    }
}

/// Pack an SVO inline header: `len` and `cap` into disjoint bit ranges with
/// bit 0 as the inline tag.
///
/// Layout (2026-07-31, §8.5-E2):
///   bit 0        — inline tag (1 = inline storage, 0 = heap)
///   bits 1..32   — capacity
///   bits 32..64  — length
///
/// The previous packing `(len << 32) | (cap << 32) | 1` shifted both fields
/// by 32, so `cap` and `len` OR'd into the SAME bits and were unrecoverable.
/// The disjoint layout lets a reader round-trip len/cap/tag from the header.
// 2026-08-15 (coll plan §3.5): pack_svo_header REMOVED — SVO (Small Vector
// Optimization) was never enabled in production; lists construct via the
// coll scaffolded ops.
use crate::backend::llvm::intrinsics::{emit_intrinsic_call, template_for_op};
use crate::backend::llvm::types;
use crate::backend::llvm::{
    BOXED_WORD, GEP_INDEX_WORD, LlvmBackend, TypedRegister, slice_llvm_type,
};

// The counsel contract layer: inert identity attributes, checked by counsel-check.
use counsel::post;

use std::fmt::Write;

/// 2026-11-05 (H4 slice D): dual-fueled tuple elements — `Ast` keeps the
/// legacy path; `Hir` emits covered leaves natively through
/// `emit_hir_operand` (uncovered leaves convert per-element). The caller
/// must reconstruct-check ALL elements BEFORE calling: materialization
/// allocates first, so a mid-loop fallback would double-emit.
pub(crate) enum TupleElems<'a> {
    Ast(&'a [Expr]),
    Hir(&'a [crate::hir::expr::HirExpr], crate::hir::ids::NodeId),
    Contextual(&'a [Expr], &'a [Type]),
}

/// 2026-11-05 (H4 slice D): dual-fueled match arms — `Ast` keeps the legacy
/// path; `Hir` emits every part natively: patterns drive the condition/bind
/// helpers directly, guards and bodies go through `emit_hir_operand`. List
/// bodies keep the AST collection-witness path (declared result type) — an
/// accepted constructor exception, converted at that single leaf.
/// 2026-11-13 (H5 phase C expression slice): the AST arm slice is gone;
/// nothing is reconstructed for dispatch.
pub(crate) enum MatchArms<'a> {
    Ast(&'a [crate::ast::MatchArm]),
    Hir(&'a [crate::hir::expr::HirMatchArm]),
}

impl MatchArms<'_> {
    fn len(&self) -> usize {
        match self {
            MatchArms::Ast(arms) => arms.len(),
            MatchArms::Hir(arms) => arms.len(),
        }
    }
}

/// 2026-11-13 (H5 phase C): the match scrutinee without an AST reconstruction.
/// `emit_match` evaluates it through the same path the source form used.
pub(crate) enum MatchScrutinee<'a> {
    Ast(&'a Expr),
    Hir(&'a crate::hir::expr::HirExpr),
}

/// 2026-11-13 (H5 phase C): a borrowed expression view for AST-shaped helper
/// dispatch that only needs an identifier/shape probe or an operand
/// emission. The AST side answers exactly as before; the HIR side probes the
/// 1:1 HIR shape and emits through `emit_hir_operand`.
#[derive(Debug, Clone, Copy)]
pub(crate) enum ExprView<'a> {
    Ast(&'a Expr),
    Hir(&'a crate::hir::expr::HirExpr),
}

/// 2026-12-23: a direct float literal (or its negation) is the one shape a
/// declared float width may prime before emission. Compound expressions have
/// their own operand type and must not inherit an enclosing declaration.
fn is_direct_float_literal_ast(expr: &Expr) -> bool {
    match expr {
        Expr::Float(_) => true,
        Expr::UnaryOp(UnaryOpKind::Neg, inner) => matches!(inner.as_ref(), Expr::Float(_)),
        _ => false,
    }
}

fn is_direct_float_literal_hir(expr: &crate::hir::expr::HirExpr) -> bool {
    use crate::hir::expr::{HirExprKind, HirLiteral};
    match &expr.kind {
        HirExprKind::Literal(HirLiteral::Float(_)) => true,
        HirExprKind::Unary {
            op: UnaryOpKind::Neg,
            inner,
        } => matches!(inner.kind, HirExprKind::Literal(HirLiteral::Float(_))),
        _ => false,
    }
}

impl ExprView<'_> {
    /// The bare identifier this expression names, if any.
    fn identifier(&self) -> Option<&str> {
        match self {
            ExprView::Ast(Expr::Identifier(n)) => Some(n.as_str()),
            ExprView::Hir(crate::hir::expr::HirExpr {
                kind: crate::hir::expr::HirExprKind::Identifier(n),
                ..
            }) => Some(n.as_str()),
            _ => None,
        }
    }

    /// 2026-11-13 (H5 phase C, receiver slice): the identifier an Index's
    /// object names, if any (dyn collection-element detection).
    fn index_object_identifier(&self) -> Option<&str> {
        match self {
            ExprView::Ast(Expr::Index(obj, _)) => match obj.as_ref() {
                Expr::Identifier(n) => Some(n.as_str()),
                _ => None,
            },
            ExprView::Hir(crate::hir::expr::HirExpr {
                kind: crate::hir::expr::HirExprKind::Index(obj, _),
                ..
            }) => match &obj.kind {
                crate::hir::expr::HirExprKind::Identifier(n) => Some(n.as_str()),
                _ => None,
            },
            _ => None,
        }
    }

    /// 2026-11-13 (H5 phase C, receiver slice): the declared type name of a
    /// struct-literal receiver (dyn vtable concrete recovery).
    fn struct_literal_type_name(&self) -> Option<&str> {
        match self {
            ExprView::Ast(Expr::StructLiteral { type_name, .. }) => Some(type_name.as_str()),
            ExprView::Hir(crate::hir::expr::HirExpr {
                kind: crate::hir::expr::HirExprKind::StructLiteral { type_name, .. },
                ..
            }) => Some(type_name.as_str()),
            _ => None,
        }
    }

    /// True when this view is a Deref receiver (pure shape probe).
    fn is_deref(&self) -> bool {
        matches!(
            self,
            ExprView::Ast(Expr::Deref(_))
                | ExprView::Hir(crate::hir::expr::HirExpr {
                    kind: crate::hir::expr::HirExprKind::Deref(_),
                    ..
                })
        )
    }

    /// The receiver as AST for the UFCS desugar leaf (documented exception —
    /// the desugared `Expr::Call`/`emit_user_call` surface is AST-shaped;
    /// the HIR caller's losslessness gate makes the conversion infallible).
    fn as_ast_leaf(&self) -> Expr {
        match self {
            ExprView::Ast(e) => (*e).clone(),
            ExprView::Hir(h) => {
                crate::hir::to_ast::expr(h).expect("lossless UFCS receiver (caller-gated)")
            }
        }
    }
}

/// Emit a viewed operand. HIR views are lossless on this path (the coverage
/// predicate checked the whole expression before emission).
pub(super) fn emit_view_expr(
    backend: &mut LlvmBackend,
    out: &mut String,
    view: ExprView<'_>,
    indent: &str,
) -> TypedRegister {
    match view {
        ExprView::Ast(e) => backend.emit_expr(out, e, indent),
        ExprView::Hir(h) => backend
            .emit_hir_operand(out, h, indent)
            .expect("lossless slice operand"),
    }
}

/// 2026-11-09 (H5 seam refactor): spawn arguments by index. The helpers below
/// evaluate args at the same points as before; HIR args prefer the operand
/// path and fall back to the reconstructed AST leaf.
pub(crate) enum SpawnArgs<'a> {
    Ast(&'a [Expr]),
    Hir(&'a [crate::hir::expr::HirExpr]),
}

pub(crate) struct SpawnCtx<'a> {
    pub type_name: &'a str,
    pub storage: crate::ast::SpawnStorage,
    pub args: &'a SpawnArgs<'a>,
}

impl SpawnArgs<'_> {
    pub(crate) fn len(&self) -> usize {
        match self {
            SpawnArgs::Ast(args) => args.len(),
            SpawnArgs::Hir(args) => args.len(),
        }
    }

    pub(crate) fn emit_arg(
        &self,
        backend: &mut LlvmBackend,
        out: &mut String,
        indent: &str,
        index: usize,
    ) -> TypedRegister {
        match self {
            SpawnArgs::Ast(args) => backend.emit_expr(out, &args[index], indent),
            SpawnArgs::Hir(args) => backend
                .emit_hir_operand(out, &args[index], indent)
                .expect("reconstructible spawn arg"),
        }
    }

    pub(crate) fn ident_name(&self, index: usize) -> Option<&str> {
        match self {
            SpawnArgs::Ast(args) => args[index].as_var_name(),
            SpawnArgs::Hir(args) => match &args[index].kind {
                crate::hir::expr::HirExprKind::Identifier(name) => Some(name),
                _ => None,
            },
        }
    }

    pub(crate) fn is_field(&self, index: usize) -> bool {
        match self {
            SpawnArgs::Ast(args) => matches!(args[index], Expr::Field(..)),
            SpawnArgs::Hir(args) => matches!(
                args[index].kind,
                crate::hir::expr::HirExprKind::Field { .. }
            ),
        }
    }
}

/// 2026-11-13 (H5 phase C, MethodCall slice): call-site arguments by view.
/// Mirrors `SpawnArgs`: each arg evaluates at the same point as before; HIR
/// args prefer the operand path and fall back to the reconstructed AST leaf.
/// The HIR caller gates whole-expression losslessness first (receiver AND
/// args), so the operand path's fallback cannot fire mid-list.
#[derive(Clone, Copy)]
pub(crate) enum ArgsView<'a> {
    Ast(&'a [Expr]),
    Hir(&'a [crate::hir::expr::HirExpr]),
}

impl ArgsView<'_> {
    pub(crate) fn len(&self) -> usize {
        match self {
            ArgsView::Ast(args) => args.len(),
            ArgsView::Hir(args) => args.len(),
        }
    }

    /// Emit argument `index` at the same point the AST loop did (one result
    /// register per argument, allocated before its emission).
    pub(crate) fn emit_arg(
        &self,
        backend: &mut LlvmBackend,
        out: &mut String,
        indent: &str,
        index: usize,
    ) -> TypedRegister {
        match self {
            ArgsView::Ast(args) => {
                let arg_tmp = backend.fun.gen_reg();
                backend.emit_expr_inner(out, &arg_tmp, &args[index], indent)
            }
            ArgsView::Hir(args) => backend
                .emit_hir_operand(out, &args[index], indent)
                .expect("lossless method-call argument"),
        }
    }

    /// The argument list as AST — for the UFCS desugar leaf, which builds an
    /// AST-shaped `Expr::Call` (documented exception; the HIR caller's
    /// losslessness gate makes the conversion infallible here).
    pub(crate) fn as_ast(&self) -> Vec<Expr> {
        match self {
            ArgsView::Ast(args) => args.to_vec(),
            ArgsView::Hir(args) => args
                .iter()
                .map(crate::hir::to_ast::expr)
                .collect::<Option<Vec<_>>>()
                .expect("lossless UFCS argument list"),
        }
    }
}

/// Operands for one pointer-index GEP. Grouped to keep the emitter helper
/// within the repository's parameter budget.
struct PointerGep<'a> {
    data: &'a str,
    elem: &'a Type,
    index: &'a str,
}

impl LlvmBackend {
    /// Emit LLVM IR for an expression. Returns the result register and type.
    /// This is the entry point for all expression codegen.
    pub(crate) fn emit_expr(
        &mut self,
        out: &mut String,
        expr: &Expr,
        indent: &str,
    ) -> TypedRegister {
        let expr = expr.clone();
        let v = self.fun.gen_reg();
        let indent = if indent.is_empty() { "  " } else { indent };
        self.emit_expr_inner(out, &v, &expr, indent)
    }

    /// Inner dispatch: one arm per Expr variant.
    /// 2026-11-05 (H4 slice D): the AST Consume arm, extracted verbatim so the
    /// HIR native family shares ONE implementation. Undo: inline back into
    /// emit_expr_inner's `Expr::Consume` arm.
    pub(crate) fn emit_consume_operand(
        &mut self,
        out: &mut String,
        inner: &crate::ast::Expr,
        indent: &str,
    ) -> TypedRegister {
        // 2026-08-01 (Phase 3): the consumed operand's value is used
        // normally; its backing is destroyed after the enclosing op —
        // recorded here and freed at the statement boundary.
        let reg = self.emit_expr(out, inner, indent);
        self.fun.pending_consumes.push(reg.name.clone());
        reg
    }

    /// 2026-11-05 (H4 slice D): the AST Await arm, extracted verbatim so the
    /// HIR native family shares ONE implementation. Undo: inline back into
    /// emit_expr_inner's `Expr::Await` arm.
    pub(crate) fn emit_await_handle(
        &mut self,
        out: &mut String,
        inner: &crate::ast::Expr,
        indent: &str,
    ) -> TypedRegister {
        let h = self.emit_expr(out, inner, indent);
        let hi = self.adapt_to_i64(out, indent, &h);
        let r = self.fun.gen_reg();
        let sched_i = self.fun.gen_reg();
        writeln!(
            out,
            "{indent}{sched_i} = ptrtoint ptr @__briev_sched to i64"
        )
        .ok();
        let st = if self.ctx.defn_takes_state("briev_await_impl") {
            "ptr %state, "
        } else {
            ""
        };
        writeln!(
            out,
            "{indent}{r} = call i64 @briev_await_impl({st}i64 {sched_i}, i64 {hi})"
        )
        .ok();
        TypedRegister {
            name: r,
            ty: Type::int(),
        }
    }

    /// 2026-11-05 (H4 slice D): the AST Deref arm, extracted verbatim so the
    /// HIR native family shares ONE implementation. Undo: inline back into
    /// emit_expr_inner's `Expr::Deref` arm.
    pub(crate) fn emit_deref_load(
        &mut self,
        out: &mut String,
        v: &str,
        inner: &crate::ast::Expr,
        indent: &str,
    ) -> TypedRegister {
        let ptr_reg = self.emit_expr(out, inner, indent);
        // 2026-11-17 (class C3): a dereference operand is ALWAYS an address, so
        // it must always be canonicalised. The old gate
        // `matches!(ptr_reg.ty, Type::Ptr(_))` never fired for `&state_field`,
        // because `emit_addr_of_identifier` stamps the resulting i64 handle as
        // `Int` (it emits `ptrtoint ptr <gep> to i64`). The handle then went
        // straight into `load i64, ptr %handle` — invalid IR. `canonical_ptr`
        // already does the right thing for both shapes: pass a recorded pointer
        // through, inttoptr an i64 handle.
        let load_ptr = self.canonical_ptr(out, indent, &ptr_reg.name);
        let pointee_ty = match &ptr_reg.ty {
            Type::Ptr(inner_ty) | Type::PtrConst(inner_ty) => inner_ty.as_ref().clone(),
            _ => Type::int(), // fallback
        };
        let llvm_ty = self.llvm_type(&pointee_ty);
        writeln!(
            out,
            "{}{} = load {}{}, ptr {}, align 8",
            indent,
            v,
            if self.fun.volatile_read {
                "volatile "
            } else {
                ""
            },
            llvm_ty,
            load_ptr
        )
        .ok();
        TypedRegister {
            name: v.to_string(),
            ty: pointee_ty,
        }
    }

    /// Address-taking, mutation and loop carriers all materialize the same local.
    /// 2026-11-29: use the binding's load type for its spill (String SSA values
    /// are pointers, float values are floats). Retire when local storage is
    /// assigned before emission. This also preserves the 2026-07-31 outlined
    /// float guard-param fix when the first use is an assignment.
    pub(super) fn local_storage_slot(
        &mut self,
        out: &mut String,
        indent: &str,
        name: &str,
        reg: String,
    ) -> String {
        if self.fun.let_binding_allocas.contains(&reg)
            || self.fun.param_slots.values().any(|s| s == &reg)
            || self.fun.native_parameter_slots.contains(&reg)
        {
            return reg;
        }
        let ty = self.get_local_type(name);
        let slot_ty = self.llvm_type(&ty);
        let slot = self.fun.gen_reg();
        writeln!(out, "{indent}{slot} = alloca {slot_ty}, align 8").ok();
        // The slot holds the value REPRESENTATION, which is not always the
        // Briev type's lowering: a struct value is the boxed word handle while
        // `llvm_type(struct)` is the `ptr` parameter ABI the slot and the
        // read path use (issue #205).
        let seed = self.adapt_emitted_to_slot(
            out,
            indent,
            &TypedRegister {
                name: reg.clone(),
                ty: ty.clone(),
            },
            &slot_ty,
        );
        writeln!(out, "{indent}store {slot_ty} {seed}, ptr {slot}").ok();
        self.fun.let_bindings.insert(name.to_owned(), slot.clone());
        self.fun.let_binding_allocas.insert(slot.clone());
        slot
    }

    /// 2026-11-05 (H4 slice D): the AST AddrOf identifier path (state-field
    /// GEP / struct-literal alloca / let-slot spill / function pointer),
    /// extracted verbatim so the HIR native family shares ONE implementation.
    /// Undo: inline back into emit_expr_inner's `Expr::AddrOf` arm.
    pub(crate) fn emit_addr_of_identifier(
        &mut self,
        out: &mut String,
        indent: &str,
        name: &String,
    ) -> TypedRegister {
        // 2026-12-18 (#274): `&array` is the address of the first element
        // packaged with the length: a `Slice<T>` value `{ ptr, i64 }`.
        // Prefer a local binding over a same-named state field, mirroring
        // ordinary identifier resolution.
        if let Some(reg) = self.emit_array_slice_addr(out, indent, name) {
            return reg;
        }
        if let Some(&idx) = self.ctx.field_index_map.get(name) {
            return self.emit_state_field_addr(out, indent, idx);
        }
        let ptr_word = self.ptr_int_ty();
        if let Some(alloca) = self.fun.struct_literal_allocas.get(name).cloned() {
            // 2026-07-24: &struct_literal emits the alloca pointer.
            // Used by PyModule_Create2(&moduledef, ...) in bridge code.
            let ptr = self.fun.gen_reg();
            writeln!(
                out,
                "{}{} = ptrtoint ptr {} to {}",
                indent, ptr, alloca, ptr_word
            )
            .ok();
            self.fun.record_value_width(ptr.clone(), ptr_word.clone());
            return TypedRegister {
                name: ptr,
                ty: Type::int(),
            };
        }
        if let Some(reg) = self.get_local(name) {
            // 2026-07-24: &let_var — take address of let-bound variable.
            let slot = self.local_storage_slot(out, indent, name, reg);
            let ptr = self.fun.gen_reg();
            writeln!(
                out,
                "{}{} = ptrtoint ptr {} to {}",
                indent, ptr, slot, ptr_word
            )
            .ok();
            self.fun.record_value_width(ptr.clone(), ptr_word.clone());
            return TypedRegister {
                name: ptr,
                ty: Type::ptr(self.get_local_type(name)),
            };
        }
        // 2026-07-24: &function_name emits function pointer.
        // Used by struct literals for method table entries.
        let ptr = self.fun.gen_reg();
        let symbol = self.definition_symbol(name);
        writeln!(
            out,
            "{}{} = ptrtoint ptr @{} to {}",
            indent, ptr, symbol, ptr_word
        )
        .ok();
        self.fun.record_value_width(ptr.clone(), ptr_word.clone());
        TypedRegister {
            name: ptr,
            ty: Type::int(),
        }
    }

    fn emit_array_slice_addr(
        &mut self,
        out: &mut String,
        indent: &str,
        name: &str,
    ) -> Option<TypedRegister> {
        let array_ty = self.array_binding_type(name)?;
        self.emit_array_slice_value(out, indent, name, &array_ty)
    }

    /// Address one state field without going through a value load. A
    /// struct-typed field's slot holds the INSTANCE address (2026-07-31 A7),
    /// so `&field` is that address rather than the `%State` slot pointer.
    fn emit_state_field_addr(
        &mut self,
        out: &mut String,
        indent: &str,
        idx: usize,
    ) -> TypedRegister {
        let is_struct_field = self
            .ctx
            .field_briev_types
            .get(idx)
            .map_or(false, |t| match t {
                Type::Custom(n) => self.ctx.struct_types.contains_key(n),
                _ => false,
            });
        if is_struct_field {
            let (loaded, _) = self.emit_state_load_i64_by_idx(out, indent, idx);
            return TypedRegister {
                name: loaded,
                ty: Type::int(),
            };
        }
        let gep = self.emit_state_gep(out, indent, "aof", "%state", idx);
        let ptr_word = self.ptr_int_ty();
        let ptr = self.fun.gen_reg();
        writeln!(
            out,
            "{}{} = ptrtoint ptr {} to {}",
            indent, ptr, gep, ptr_word
        )
        .ok();
        self.fun.record_value_width(ptr.clone(), ptr_word.clone());
        let pointee = self
            .ctx
            .field_briev_types
            .get(idx)
            .cloned()
            .unwrap_or_else(Type::int);
        TypedRegister {
            name: ptr,
            ty: Type::ptr(pointee),
        }
    }

    /// Shared address-of entry for AST and HIR. Supports every place shape
    /// this language currently admits: identifiers, indexed elements,
    /// dereferences, and whole arrays.
    pub(crate) fn emit_addr_of_expr(
        &mut self,
        out: &mut String,
        indent: &str,
        inner: &Expr,
    ) -> Option<TypedRegister> {
        match inner {
            Expr::Identifier(name) => Some(self.emit_addr_of_identifier(out, indent, name)),
            Expr::Index(base, index) => self.emit_addr_of_index(out, indent, base, index),
            Expr::Field(base, field) => self.emit_addr_of_field(out, indent, base, field),
            Expr::Deref(ptr) => {
                let reg = self.emit_expr(out, ptr, indent);
                // `&*p` is the pointer value itself; keep the pointee type
                // when the register carries one so later `(*p).f` matches.
                let pointee = match &reg.ty {
                    Type::Ptr(inner) | Type::PtrConst(inner) => (**inner).clone(),
                    _ => return None,
                };
                Some(TypedRegister {
                    name: reg.name,
                    ty: Type::ptr(pointee),
                })
            }
            _ => None,
        }
    }

    /// Address of a real struct/obj field. The receiver is already an image
    /// address or a handle to one; GEP by the shared field-layout authority so
    /// `&h.field` and `h.field = v` address the same slot.
    fn emit_addr_of_field(
        &mut self,
        out: &mut String,
        indent: &str,
        base: &Expr,
        field: &str,
    ) -> Option<TypedRegister> {
        let recv_reg = self.field_receiver(out, ExprView::Ast(base), indent);
        let type_name = self.resolve_obj_key(&recv_reg.ty)?;
        let field_ty = self
            .get_struct_fields(&type_name)?
            .iter()
            .find(|(name, _)| name == field)?
            .1
            .clone();
        if self.packed_field(&type_name, field).is_some() {
            return None;
        }
        let offset = self.lookup_field_offset(&type_name, field);
        let recv_llvm = self.llvm_type(&recv_reg.ty);
        let mut recv_hw = if recv_llvm.starts_with('i') || recv_llvm == "ptr" {
            recv_llvm.clone()
        } else {
            self.ptr_int_ty()
        };
        self.harvest_emitted_widths(out);
        recv_hw = self
            .fun
            .value_llvm_ty
            .get(&recv_reg.name)
            .filter(|w| w.starts_with('i') || w.as_str() == "ptr")
            .cloned()
            .unwrap_or(recv_hw);
        let ptr = self.fun.gen_reg();
        if recv_hw == "ptr" {
            writeln!(out, "{indent}{ptr} = bitcast ptr {} to ptr", recv_reg.name).ok();
        } else {
            writeln!(
                out,
                "{indent}{ptr} = inttoptr {recv_hw} {} to ptr",
                recv_reg.name
            )
            .ok();
        }
        let gep = self.fun.gen_reg();
        writeln!(
            out,
            "{indent}{gep} = getelementptr i8, ptr {ptr}, {GEP_INDEX_WORD} {offset}"
        )
        .ok();
        let handle = self.fun.gen_reg();
        let ptr_word = self.ptr_int_ty();
        writeln!(out, "{indent}{handle} = ptrtoint ptr {gep} to {ptr_word}").ok();
        self.fun.record_value_width(handle.clone(), ptr_word);
        Some(TypedRegister {
            name: handle,
            ty: Type::ptr(field_ty),
        })
    }

    fn array_binding_type(&self, name: &str) -> Option<Type> {
        if self.fun.let_bindings.contains_key(name) {
            return self
                .fun
                .let_original_types
                .get(name)
                .or_else(|| self.fun.let_binding_types.get(name))
                .cloned()
                .filter(|t| matches!(t, Type::Vector(_, _)));
        }
        let idx = *self.ctx.field_index_map.get(name)?;
        self.ctx
            .field_briev_types
            .get(idx)
            .cloned()
            .filter(|t| matches!(t, Type::Vector(_, _)))
    }

    /// Address of the aggregate backing an array place plus its LLVM array
    /// type. Local arrays spill through `local_storage_slot` so the GEP base
    /// is always a pointer; state fields GEP directly into `%State`.
    fn array_base_pointer(
        &mut self,
        out: &mut String,
        indent: &str,
        base: &Expr,
        array_ty: &Type,
    ) -> Option<(String, String)> {
        let agg_ty = self.vector_array_llvm_type(array_ty)?;
        let Expr::Identifier(name) = base else {
            return None;
        };
        if let Some(reg) = self.get_local(name) {
            let slot = self.local_storage_slot(out, indent, name, reg);
            return Some((slot, agg_ty));
        }
        let &idx = self.ctx.field_index_map.get(name)?;
        let field = self.emit_state_gep(out, indent, "aof", "%state", idx);
        Some((field, agg_ty))
    }

    fn emit_array_slice_value(
        &mut self,
        out: &mut String,
        indent: &str,
        name: &str,
        array_ty: &Type,
    ) -> Option<TypedRegister> {
        let Type::Vector(element, dims) = array_ty else {
            return None;
        };
        let ident = Expr::Identifier(name.to_string());
        let (base, agg_ty) = self.array_base_pointer(out, indent, &ident, array_ty)?;
        let first = self.fun.gen_reg();
        writeln!(
            out,
            "{indent}{first} = getelementptr {agg_ty}, ptr {base}, \
             {GEP_INDEX_WORD} 0, {GEP_INDEX_WORD} 0"
        )
        .ok();
        let len = dims
            .first()
            .and_then(|dim| self.vector_dimension_extent(dim))
            .unwrap_or(0);
        let with_ptr = self.fun.gen_reg();
        writeln!(
            out,
            "{indent}{with_ptr} = insertvalue {} undef, ptr {first}, 0",
            slice_llvm_type()
        )
        .ok();
        let slice = self.fun.gen_reg();
        writeln!(
            out,
            "{indent}{slice} = insertvalue {} {with_ptr}, {BOXED_WORD} {len}, 1",
            slice_llvm_type()
        )
        .ok();
        let elem = if dims.len() > 1 {
            Type::Vector(element.clone(), dims[1..].to_vec())
        } else {
            (**element).clone()
        };
        Some(TypedRegister {
            name: slice,
            ty: Type::Slice {
                element: Box::new(elem),
                len: Some(len),
            },
        })
    }

    /// Address of one indexed element as a typed pointer handle. The element
    /// stride comes from the same storage type used by reads and stores.
    fn emit_addr_of_index(
        &mut self,
        out: &mut String,
        indent: &str,
        base: &Expr,
        index: &Expr,
    ) -> Option<TypedRegister> {
        let idx_reg = self.emit_expr(out, index, indent);
        let gep_idx = self.gep_index(out, indent, &idx_reg);
        if let Some(reg) = self.emit_array_index_addr(out, indent, base, &gep_idx) {
            return Some(reg);
        }
        // Pointer/slice/deref base: evaluate once, then GEP through its data
        // pointer. A row-view base arrives as an LLVM ptr already.
        let base_reg = self.emit_expr(out, base, indent);
        self.emit_pointer_index_addr(out, indent, base, &base_reg, &gep_idx)
    }

    fn emit_array_index_addr(
        &mut self,
        out: &mut String,
        indent: &str,
        base: &Expr,
        gep_idx: &str,
    ) -> Option<TypedRegister> {
        let Expr::Identifier(name) = base else {
            return None;
        };
        let array_ty = self.array_binding_type(name)?;
        let Type::Vector(inner, dims) = array_ty.clone() else {
            return None;
        };
        let (base_ptr, agg_ty) = self.array_base_pointer(out, indent, base, &array_ty)?;
        let gep = self.fun.gen_reg();
        writeln!(
            out,
            "{indent}{gep} = getelementptr {agg_ty}, ptr {base_ptr}, \
             {GEP_INDEX_WORD} 0, {GEP_INDEX_WORD} {gep_idx}"
        )
        .ok();
        if dims.len() == 1 {
            return Some(self.indexed_handle(out, indent, &gep, (*inner).clone()));
        }
        Some(TypedRegister {
            name: gep,
            ty: Type::Vector(inner, dims[1..].to_vec()),
        })
    }

    fn emit_pointer_index_addr(
        &mut self,
        out: &mut String,
        indent: &str,
        base: &Expr,
        base_reg: &TypedRegister,
        gep_idx: &str,
    ) -> Option<TypedRegister> {
        match &base_reg.ty {
            Type::Vector(inner, dims) if !dims.is_empty() => {
                let row_ty = Type::Vector(inner.clone(), dims.clone());
                let agg_ty = self.vector_array_llvm_type(&row_ty)?;
                // 2026-12-23: by-value array results arrive as aggregates;
                // derive a real pointer before the GEP, including when this
                // address-of path receives a call result or other temporary.
                let base_ptr = self.index_base_address(out, indent, base, base_reg);
                let gep = self.fun.gen_reg();
                writeln!(
                    out,
                    "{indent}{gep} = getelementptr {agg_ty}, ptr {base_ptr}, \
                     {GEP_INDEX_WORD} 0, {GEP_INDEX_WORD} {gep_idx}"
                )
                .ok();
                let elem = (**inner).clone();
                if dims.len() == 1 {
                    return Some(self.indexed_handle(out, indent, &gep, elem));
                }
                Some(TypedRegister {
                    name: gep,
                    ty: Type::Vector(Box::new(elem), dims[1..].to_vec()),
                })
            }
            Type::Ptr(inner) | Type::PtrConst(inner) => {
                let elem = (**inner).clone();
                let data = self.canonical_ptr(out, indent, &base_reg.name);
                Some(self.emit_pointer_gep(
                    out,
                    indent,
                    PointerGep {
                        data: &data,
                        elem: &elem,
                        index: gep_idx,
                    },
                ))
            }
            Type::Slice { element, .. } => {
                let data = self.fun.gen_reg();
                writeln!(
                    out,
                    "{indent}{data} = extractvalue {} {}, 0",
                    slice_llvm_type(),
                    base_reg.name
                )
                .ok();
                Some(self.emit_pointer_gep(
                    out,
                    indent,
                    PointerGep {
                        data: &data,
                        elem: element,
                        index: gep_idx,
                    },
                ))
            }
            _ => None,
        }
    }

    fn indexed_handle(
        &mut self,
        out: &mut String,
        indent: &str,
        gep: &str,
        elem: Type,
    ) -> TypedRegister {
        let handle = self.fun.gen_reg();
        let ptr_word = self.ptr_int_ty();
        writeln!(out, "{indent}{handle} = ptrtoint ptr {gep} to {ptr_word}").ok();
        self.fun.record_value_width(handle.clone(), ptr_word);
        TypedRegister {
            name: handle,
            ty: Type::ptr(elem),
        }
    }

    fn emit_pointer_gep(
        &mut self,
        out: &mut String,
        indent: &str,
        gep: PointerGep<'_>,
    ) -> TypedRegister {
        let elem_llvm = self.llvm_type(gep.elem);
        let addr = self.fun.gen_reg();
        writeln!(
            out,
            "{indent}{addr} = getelementptr {elem_llvm}, ptr {}, {GEP_INDEX_WORD} {}",
            gep.data, gep.index
        )
        .ok();
        self.indexed_handle(out, indent, &addr, gep.elem.clone())
    }

    /// 2026-11-05 (H4 slice D): native HIR expression emission for the first
    /// families — literals and identifiers. The arms mirror the AST arms
    /// exactly (same helpers, same IR shapes); `None` means the family is not
    /// ported yet and the caller must convert via `hir::to_ast::expr`.
    pub(crate) fn emit_hir_expr(
        &mut self,
        out: &mut String,
        expr: &crate::hir::expr::HirExpr,
        indent: &str,
    ) -> Option<TypedRegister> {
        use crate::hir::expr::{HirExprKind, HirLiteral};
        let v = self.fun.gen_reg();
        let reg = match &expr.kind {
            HirExprKind::Literal(lit) => match lit {
                HirLiteral::Int(n) => self.emit_int(out, &v, *n, indent),
                HirLiteral::TaggedInt(n, _) => self.emit_int(out, &v, *n, indent),
                HirLiteral::Char(c) => {
                    writeln!(out, "{}{} = add i32 0, {}", indent, v, *c as i64).ok();
                    TypedRegister {
                        name: v.clone(),
                        ty: Type::char_(),
                    }
                }
                HirLiteral::Float(f) => {
                    // 2026-11-22 (#153): same declared-width rule as the AST
                    // leaf (emit_float_literal_at).
                    let width = self.fun.pending_float_width.clone();
                    self.emit_float_literal_at(
                        out,
                        &v,
                        *f,
                        width.as_deref().unwrap_or("float"),
                        indent,
                    )
                }
                HirLiteral::Bool(b) => {
                    let val = if *b { 1 } else { 0 };
                    writeln!(out, "{}{} = add i8 0, {}", indent, v, val).ok();
                    TypedRegister {
                        name: v.clone(),
                        ty: Type::bool_(),
                    }
                }
                HirLiteral::BeginProgram => {
                    let flag = format!("@briev_begin_{}", self.fun.txn_name);
                    if self.fun.txn_name.is_empty() {
                        writeln!(out, "{}{} = add i8 0, 1", indent, v).ok();
                    } else {
                        let loaded = self.fun.gen_reg();
                        writeln!(out, "{}{} = load i1, ptr {}", indent, loaded, flag).ok();
                        writeln!(out, "{}{} = zext i1 {} to i8", indent, v, loaded).ok();
                    }
                    TypedRegister {
                        name: v.clone(),
                        ty: Type::bool_(),
                    }
                }
                HirLiteral::Bytes(bytes) => self.emit_string_literal(out, &v, bytes, indent),
                HirLiteral::TaggedBytes(bytes, prefix) if prefix == "b" => {
                    self.emit_byte_literal(out, &v, bytes, indent)
                }
                HirLiteral::TaggedBytes(bytes, _) => {
                    self.emit_string_literal(out, &v, bytes, indent)
                }
            },
            HirExprKind::Identifier(name) => self.emit_identifier_load(out, &v, name, indent),
            HirExprKind::AddrOf(inner) => {
                self.fun.invalidate_state_value_cache();
                // Reconstruct the lvalue shape to share ONE address emitter
                // with the AST path; HIR AddrOf remains lossless for all
                // supported places (identifier, index, deref, array).
                if let Some(ast_inner) = crate::hir::to_ast::expr(inner) {
                    if let Some(reg) = self.emit_addr_of_expr(out, indent, &ast_inner) {
                        return Some(reg);
                    }
                }
                let reg = match &inner.kind {
                    HirExprKind::Identifier(name) => {
                        Some(self.emit_addr_of_identifier(out, indent, name))
                    }
                    _ => self
                        .emit_hir_operand(out, inner, indent)
                        .map(|inner_reg| TypedRegister {
                            name: inner_reg.name,
                            ty: inner_reg.ty,
                        }),
                };
                self.fun.invalidate_state_value_cache();
                return reg;
            }
            HirExprKind::Consume(inner) => {
                let Some(reg) = self.emit_hir_operand(out, inner, indent) else {
                    return None;
                };
                self.fun.pending_consumes.push(reg.name.clone());
                reg
            }
            HirExprKind::Await(inner) => {
                self.fun.invalidate_state_value_cache();
                let Some(h) = self.emit_hir_operand(out, inner, indent) else {
                    return None;
                };
                let hi = self.adapt_to_i64(out, indent, &h);
                let r = self.fun.gen_reg();
                let sched_i = self.fun.gen_reg();
                writeln!(
                    out,
                    "{indent}{sched_i} = ptrtoint ptr @__briev_sched to i64"
                )
                .ok();
                let st = if self.ctx.defn_takes_state("briev_await_impl") {
                    "ptr %state, "
                } else {
                    ""
                };
                writeln!(
                    out,
                    "{indent}{r} = call i64 @briev_await_impl({st}i64 {sched_i}, i64 {hi})"
                )
                .ok();
                TypedRegister {
                    name: r,
                    ty: Type::int(),
                }
            }
            HirExprKind::Deref(inner) => {
                let Some(ptr_reg) = self.emit_hir_operand(out, inner, indent) else {
                    return None;
                };
                let load_ptr = if matches!(ptr_reg.ty, Type::Ptr(_) | Type::PtrConst(_)) {
                    self.canonical_ptr(out, indent, &ptr_reg.name)
                } else {
                    ptr_reg.name.clone()
                };
                let pointee_ty = match &ptr_reg.ty {
                    Type::Ptr(inner_ty) | Type::PtrConst(inner_ty) => inner_ty.as_ref().clone(),
                    _ => Type::int(),
                };
                let llvm_ty = self.llvm_type(&pointee_ty);
                writeln!(
                    out,
                    "{}{} = load {}{}, ptr {}, align 8",
                    indent,
                    v,
                    if self.fun.volatile_read {
                        "volatile "
                    } else {
                        ""
                    },
                    llvm_ty,
                    load_ptr
                )
                .ok();
                TypedRegister {
                    name: v.clone(),
                    ty: pointee_ty,
                }
            }
            HirExprKind::Match { scrutinee, arms } => {
                // Mirror the AST arm: an armless match is a void value and
                // emits no scrutinee.
                if arms.is_empty() {
                    return Some(TypedRegister {
                        name: v.clone(),
                        ty: Type::void(),
                    });
                }
                // 2026-11-13 (H5 phase C): HIR-native dispatch — the
                // scrutinee, patterns, guards and bodies all emit through the
                // operand path; nothing is reconstructed for shape.
                self.fun.invalidate_state_value_cache();
                let reg = self.emit_match(
                    out,
                    &v,
                    MatchScrutinee::Hir(scrutinee),
                    &MatchArms::Hir(arms),
                    indent,
                );
                self.fun.invalidate_state_value_cache();
                reg
            }
            HirExprKind::Lambda { params, body } => {
                return Some(self.emit_lambda_value(out, indent, params, body));
            }
            HirExprKind::Spawn {
                type_name,
                args,
                storage,
            } => {
                self.fun.invalidate_state_value_cache();
                let spawn = SpawnCtx {
                    type_name,
                    storage: *storage,
                    args: &SpawnArgs::Hir(args),
                };
                let reg = self.emit_spawn_value(out, indent, &spawn);
                self.fun.invalidate_state_value_cache();
                return Some(reg);
            }
            HirExprKind::Block(children) => {
                // 2026-11-05 (H4 slice D): children recurse through the
                // statement seam (native or per-child conversion); the
                // trailing Expression(Match) value special-case mirrors the
                // AST arm (json.bv fix). All children reconstruct BEFORE the
                // first emits — no partial IR on fallback.
                let ast_children: Vec<crate::ast::Statement> = match children
                    .iter()
                    .map(crate::hir::to_ast::stmt)
                    .collect::<Option<Vec<_>>>()
                {
                    Some(c) => c,
                    None => return None,
                };
                let mut last = TypedRegister {
                    name: v.clone(),
                    ty: Type::void(),
                };
                let n = children.len();
                for (i, child) in children.iter().enumerate() {
                    if self.fun.terminated {
                        break;
                    }
                    if i + 1 == n {
                        if let crate::hir::stmt::HirStmtKind::Expression(
                            e @ crate::hir::expr::HirExpr {
                                kind: crate::hir::expr::HirExprKind::Match { .. },
                                ..
                            },
                        ) = &child.kind
                        {
                            // 2026-11-13 (H5 phase C): emit the trailing
                            // expression match natively. The per-child source
                            // reconstruction above already proves this node
                            // lossless for the statement seam.
                            last = self
                                .emit_hir_expr(out, e, indent)
                                .expect("lossless trailing match expression");
                            continue;
                        }
                    }
                    last = match super::emit_hir_stmt::emit_hir_statement(
                        self,
                        out,
                        child,
                        Some(&ast_children[i]),
                        indent,
                    ) {
                        Some(reg) => reg,
                        // Unreachable (children pre-converted); kept total.
                        None => self.emit_statement(out, &ast_children[i], indent),
                    };
                }
                last
            }
            HirExprKind::Slice {
                array,
                start,
                end,
                stride,
            } => {
                // 2026-11-13 (H5 phase C): HIR views drive the shared slice
                // helper — shape probes read HIR, bounds emit through the
                // operand path. No AST reconstruction.
                let Some(array_reg) = self.emit_hir_operand(out, array, indent) else {
                    return None;
                };
                self.emit_slice_with_array(
                    out,
                    &v,
                    ExprView::Hir(array),
                    start.as_deref().map(ExprView::Hir),
                    end.as_deref().map(ExprView::Hir),
                    stride.as_deref().map(ExprView::Hir),
                    array_reg,
                    indent,
                )
            }
            HirExprKind::Index(obj, index) => {
                // Reconstruct-check obj AND index BEFORE the receiver emits:
                // the whole dispatch (masks, tier-2 At inlining, state fields,
                // list layouts) reads their AST shapes; only the receiver
                // register is operand-split (covered leaves native).
                let Some(ast_obj) = crate::hir::to_ast::expr(obj) else {
                    return None;
                };
                let Some(ast_index) = crate::hir::to_ast::expr(index) else {
                    return None;
                };
                let Some(obj_reg) = self.emit_hir_operand(out, obj, indent) else {
                    return None;
                };
                self.emit_index_with_obj(out, &v, &ast_obj, &ast_index, obj_reg, indent)
            }
            HirExprKind::StructLiteral {
                type_name, fields, ..
            } => {
                // 2026-11-13 (H5 phase C): HIR-native field emission; the
                // image allocation and store tail are shared with the AST
                // path.
                self.emit_hir_struct_literal(out, type_name.as_str().into(), fields, indent)
            }
            HirExprKind::Tuple(items) => {
                // 2026-11-13 (H5 phase C): elements emit through the operand
                // path; coverage proved the whole tuple lossless before the
                // materializer allocates. The expression id binds this site to
                // the frontend's frame-placement proof.
                self.emit_tuple(out, &v, &TupleElems::Hir(items, expr.id), indent)
            }
            HirExprKind::Cast { inner, to, .. } => {
                if let Some(reg) =
                    self.emit_numeric_literal_cast(out, ExprView::Hir(inner), to, indent)
                {
                    return Some(reg);
                }
                let Some(src) = self.emit_hir_operand(out, inner, indent) else {
                    return None;
                };
                self.emit_cast_operand(out, &v, src, to, indent)
            }
            HirExprKind::Call {
                callee,
                args,
                analysis_id,
            } => {
                // Reconstructibility guard BEFORE any emission: the shared
                // user-call loop emits one argument at a time, so a mid-loop
                // `Other` would double-emit on fallback.
                let ast_args: Vec<crate::ast::Expr> = args
                    .iter()
                    .map(crate::hir::to_ast::expr)
                    .collect::<Option<Vec<_>>>()?;
                let site = crate::backend::llvm::intrinsics::IntrinsicSite {
                    analysis_id: *analysis_id,
                    allocation: matches!(callee.as_str(), "Malloc#" | "Alloc#")
                        .then_some(expr.id.0),
                };
                let Some(reg) = self.emit_call_hir(out, &v, callee, args, &ast_args, site, indent)
                else {
                    return None;
                };
                reg
            }
            HirExprKind::Field { receiver, name } => {
                // 2026-11-13 (H5 phase C): HIR-native field dispatch; the
                // shared helper probes the HIR receiver directly and emits it
                // once through the operand path.
                self.emit_field_expression(out, ExprView::Hir(receiver), (&v, name), indent)
            }
            HirExprKind::Reflect {
                receiver,
                name,
                kind,
            } => {
                // 2026-11-13 (H5 phase C): the receiver crosses as a view.
                // The lossless gate is the exact `to_ast` reconstructibility
                // predicate (Other is the one shape to_ast cannot rebuild);
                // declining returns None for the statement seam's source
                // splice, as before.
                if !hir_expr_lossless(receiver) {
                    return None;
                }
                self.emit_reflection(out, &v, ExprView::Hir(receiver), name, *kind, indent)
            }
            HirExprKind::MethodCall {
                receiver,
                name,
                args,
                ..
            } => {
                // 2026-11-13 (H5 phase C): arguments cross as a view (the
                // operand path emits each; losslessness of receiver AND args
                // is gated first, so neither the UFCS desugar leaf nor the
                // operand fallback can fire mid-list). The receiver still
                // crosses as AST pending the receiver-view slice.
                if !hir_expr_lossless(receiver) || !args.iter().all(hir_expr_lossless) {
                    return None;
                }
                self.fun.invalidate_state_value_cache();
                let reg = self.emit_method_call(
                    out,
                    &v,
                    ExprView::Hir(receiver),
                    name,
                    ArgsView::Hir(args),
                    indent,
                );
                self.fun.invalidate_state_value_cache();
                reg
            }
            HirExprKind::IsType { .. } => {
                writeln!(out, "{}{} = add i8 0, 1", indent, v).ok();
                TypedRegister {
                    name: v.clone(),
                    ty: Type::bool_(),
                }
            }
            HirExprKind::Unary { op, inner } => {
                let Some(operand) = self.emit_hir_operand(out, inner, indent) else {
                    return None;
                };
                self.emit_unary_op(out, &v, op, &operand, indent)
            }
            HirExprKind::Binary { op, left, right } => {
                // And/Or short-circuit (2026-11-13, H5 phase C): the
                // register-level fast path emits both operands through the
                // view path when the shared predicate holds and both operands
                // are lossless (coverage guarantees this on the operand path;
                // the gate repeats it for direct callers). Otherwise decline:
                // whole-expression conversion keeps the CFG form on today's
                // AST routing.
                if matches!(
                    op,
                    crate::ast::BinaryOpKind::And | crate::ast::BinaryOpKind::Or
                ) {
                    let short_value = matches!(op, crate::ast::BinaryOpKind::Or);
                    if hir_expr_lossless(left)
                        && hir_expr_lossless(right)
                        && Self::short_circuit_register_fast(
                            ExprView::Hir(left),
                            ExprView::Hir(right),
                        )
                    {
                        return Some(self.short_circuit_register_level(
                            out,
                            (ExprView::Hir(left), ExprView::Hir(right)),
                            short_value,
                            indent,
                        ));
                    }
                    return None;
                }
                // 2026-07-21 Mod special case (phi-tracked counter dividend),
                // mirrored from the AST arm.
                if matches!(op, crate::ast::BinaryOpKind::Mod)
                    && matches!(
                        &left.kind,
                        HirExprKind::Identifier(name)
                            if self.fun.phi_field_regs.contains_key(name)
                    )
                {
                    let Some(l) = self.emit_hir_operand(out, left, indent) else {
                        return None;
                    };
                    let Some(r) = self.emit_hir_operand(out, right, indent) else {
                        return None;
                    };
                    let tr_l = self.fun.gen_reg();
                    let tr_r = self.fun.gen_reg();
                    writeln!(out, "{}{} = trunc i64 {} to i32", indent, tr_l, l.name).ok();
                    writeln!(out, "{}{} = trunc i64 {} to i32", indent, tr_r, r.name).ok();
                    let ur = self.fun.gen_reg();
                    writeln!(out, "{}{} = urem i32 {}, {}", indent, ur, tr_l, tr_r).ok();
                    writeln!(out, "{}{} = zext i32 {} to i64", indent, v, ur).ok();
                    return Some(TypedRegister {
                        name: v.clone(),
                        ty: Type::int(),
                    });
                }
                let (l, r) = self.emit_binary_operands_hir(out, left, right, indent)?;
                // 2026-07-21: operand type mix (float/int), mirrored verbatim.
                let (conv_l, conv_r) =
                    if l.ty != r.ty && (l.ty == Type::float() || r.ty == Type::float()) {
                        if l.ty == Type::float() && r.ty == Type::int() {
                            let conv = self.fun.gen_reg();
                            writeln!(out, "{}{} = trunc i64 {} to i32", indent, conv, r.name).ok();
                            let fl = self.fun.gen_reg();
                            writeln!(out, "{}{} = bitcast i32 {} to float", indent, fl, conv).ok();
                            (
                                l.clone(),
                                TypedRegister {
                                    name: fl,
                                    ty: Type::float(),
                                },
                            )
                        } else if l.ty == Type::int() && r.ty == Type::float() {
                            let conv = self.fun.gen_reg();
                            writeln!(out, "{}{} = trunc i64 {} to i32", indent, conv, l.name).ok();
                            let fl = self.fun.gen_reg();
                            writeln!(out, "{}{} = bitcast i32 {} to float", indent, fl, conv).ok();
                            (
                                TypedRegister {
                                    name: fl,
                                    ty: Type::float(),
                                },
                                r.clone(),
                            )
                        } else {
                            (l.clone(), r.clone())
                        }
                    } else {
                        (l.clone(), r.clone())
                    };
                // 2026-11-15 (stability): Float div/0 zero-check on the HIR path,
                // mirrored from the AST arm (emit_expr.rs:2182). The
                // interpreter raises RuntimeError::DivisionByZero; native
                // codegen must match via @llvm.trap(). Without this, the HIR
                // and AST emission paths diverge (A/B byte-identity failure).
                // 2026-11-14 added a float div/0 zero-check here (compare +
                // branch to @llvm.trap) to match the interpreter. 2026-12-13
                // (plan float-division-ieee): float division by zero is IEEE
                // (±inf / NaN), the interpreter now agrees, and the check cost
                // 3.2x: a compare + branch + trap block between every division is
                // a branch target, so the loop never vectorised (118 scalar
                // divisions in 1464 instructions vs 22 scalar + 25 four-lane in
                // 669). Integer division keeps its own path below.
                let proof = if matches!(
                    op,
                    crate::ast::BinaryOpKind::Div | crate::ast::BinaryOpKind::Mod
                ) {
                    self.hir_divrem_proof(*op, left, right, expr.id)
                } else {
                    None
                };
                self.emit_normalized_binary_op_with_proof(
                    out,
                    (&v, indent),
                    op,
                    (&conv_l, &conv_r),
                    proof.as_ref(),
                )
            }
            _ => return None,
        };
        Some(reg)
    }

    fn transparent_marked_allocation(&self, expr: &crate::hir::expr::HirExpr) -> bool {
        use crate::hir::expr::HirExprKind;
        match &expr.kind {
            HirExprKind::Cast { inner, .. } | HirExprKind::Consume(inner) => {
                self.transparent_marked_allocation(inner)
            }
            HirExprKind::Call { callee, .. } => {
                (callee == "Malloc#" || callee == "Alloc#")
                    && self.explicit_free_sites.contains(&expr.id.0)
            }
            _ => false,
        }
    }

    /// 2026-12-27: paired initializers and assignments must retain the
    /// exact HIR site for lifetime and division facts even in AST mode.
    /// Unpaired AST expressions have no such authority. Retire this switch
    /// with the AST control path, never infer a site from expression text.
    pub(super) fn use_hir_value(&self, expr: &crate::hir::expr::HirExpr) -> bool {
        use crate::ast::BinaryOpKind::{Div, Mod};
        use crate::hir::expr::HirExprKind;
        if crate::backend::hir_emit_enabled() {
            return true;
        }
        let mut needs_site = false;
        crate::hir::walk::walk_expr(expr, &mut |node| {
            needs_site |= match node.kind {
                HirExprKind::Binary { op: Div | Mod, .. } => true,
                HirExprKind::Call { .. } => self.explicit_free_sites.contains(&node.id.0),
                _ => false,
            };
        });
        needs_site
    }

    /// Emit one operand natively when its family is ported; otherwise convert
    /// just this leaf to AST and emit it. Callers guard whole expressions with
    /// `hir_expr_family_covered` (deep), so a `None` here means an
    /// unreconstructable node — never partial emission.
    pub(crate) fn emit_hir_operand(
        &mut self,
        out: &mut String,
        expr: &crate::hir::expr::HirExpr,
        indent: &str,
    ) -> Option<TypedRegister> {
        // 2026-11-05 (rating_population_gate): check coverage FIRST —
        // `emit_hir_expr` allocates its result register up front, so routing
        // an uncovered leaf through it burned one register per argument and
        // drifted every downstream register number versus the AST path.
        // 2026-11-13 (H5 phase C): Match is native in operand position (the
        // statement seam keeps its `.smt_*` routing for discarded expression
        // matches, so `hir_expr_family_covered` excludes it).
        let match_native = matches!(&expr.kind, crate::hir::expr::HirExprKind::Match { .. });
        // PE-4: a transparent wrapper around an explicit-free allocation
        // must go through the HIR call seam so its stable NodeId reaches the
        // intrinsic emitter as an explicit parameter. The AST fallback has no
        // site identity, and ambient state would misattribute nested calls.
        let marked_allocation = self.transparent_marked_allocation(expr);
        if match_native || marked_allocation || hir_expr_family_covered(expr) {
            if let Some(reg) = self.emit_hir_expr(out, expr, indent) {
                return Some(reg);
            }
        }
        if let Some(coverage) = &mut self.hir_coverage {
            coverage.operand_adapter_attempts += 1;
        }
        let ast = crate::hir::to_ast::expr(expr)?;
        Some(self.emit_expr(out, &ast, indent))
    }

    // 2026-12-21: an absent or identity graph route still has a width
    // conversion. Preserve the source's sign until typed routes carry it.
    fn integer_cast_opcode(&self, source: &Type, from: u32, to: u32) -> &'static str {
        debug_assert_ne!(from, to);
        if from > to {
            return "trunc";
        }
        if self.is_protocol_member(source, "UInt") {
            "zext"
        } else {
            "sext"
        }
    }

    /// 2026-11-05 (H4 slice D): the AST Cast arm tail (everything after
    /// operand emission), extracted verbatim so the HIR native family
    /// shares ONE implementation. Takes the operand REGISTER — the HIR
    /// side emits its operand natively, no AST needed. Undo: inline back
    /// into emit_expr_inner's `Expr::Cast` arm.
    pub(crate) fn emit_cast_operand(
        &mut self,
        out: &mut String,
        v: &str,
        src: TypedRegister,
        target: &Type,
        indent: &str,
    ) -> TypedRegister {
        // 2026-11-03: propagate the allocation strategy through an
        // address cast. `Alloc#` records its strategy under the
        // allocation register; `Free#(a as Ptr<T>)` evaluates the cast
        // to a NEW register, so without this the strategy lookup missed
        // and `@free` ran on a brk-backed arena pointer (invalid free).
        let src_strategy = self.fun.alloc_strategies.get(&src.name).cloned();
        let address_cast = matches!(target, Type::Ptr(_)) || matches!(src.ty, Type::Ptr(_));
        // Try casting graph path first
        if let Some(result) = self.emit_cast_path(out, v, &src, target, indent) {
            if address_cast {
                if let Some(st) = &src_strategy {
                    if result.name != src.name {
                        self.fun
                            .alloc_strategies
                            .insert(result.name.clone(), st.clone());
                    }
                }
            }
            return result;
        }
        let target_ll = self.llvm_type(target);
        let src_ll = self.llvm_type(&src.ty);
        // 2026-07-17: Priorities for cast dispatch (LLVM coercion fallback):
        // 1. Ptr<T> target → inttoptr (never String — String/Data have Custom type)
        // 2. String/Data target → runtime helper
        // 3. i64 target + Ptr<T> source → ptrtoint
        // 4. i64 target + string-producing expr → __str_to_int
        // 5. double/i64 float conversions
        // 6. Generic bitcast
        if matches!(target, Type::Ptr(_)) {
            // 2026-07-26: Only inttoptr when the source is an integer.
            // If source is already a pointer, ptr→i64→ptr to assign v.
            if src_ll != "ptr" {
                self.inttoptr_word(out, indent, &v, &src.name);
            } else {
                writeln!(out, "{}{} = ptrtoint ptr {} to i64", indent, v, src.name).ok();
                self.inttoptr_word(out, indent, &v, &v);
            }
        } else if target_ll == "i64" && matches!(src.ty, Type::Ptr(_)) {
            // 2026-07-30: Ptr values stored as i64 internally (ptrtoint
            // at function entry). Register is already i64 — identity.
            return TypedRegister {
                name: src.name.clone(),
                ty: target.clone(),
            };
        } else if target_ll == "double" {
            writeln!(out, "{}{} = sitofp i64 {} to double", indent, v, src.name).ok();
        } else if target_ll == "i64" && src_ll == "double" {
            writeln!(out, "{}{} = fptosi double {} to i64", indent, v, src.name).ok();
        } else if target_ll == "i64" && src_ll == "ptr" {
            // 2026-07-18: Custom types (String, etc.) are stored as i64 in
            // state fields — the value is already ptrtoint. Skip conversion.
            if matches!(src.ty, Type::Custom(_)) {
                return TypedRegister {
                    name: src.name.clone(),
                    ty: target.clone(),
                };
            }
            // 2026-07-30: Ptr values stored as i64 internally — identity.
            if matches!(src.ty, Type::Ptr(_)) {
                return TypedRegister {
                    name: src.name.clone(),
                    ty: target.clone(),
                };
            }
            writeln!(out, "{}{} = ptrtoint ptr {} to i64", indent, v, src.name).ok();
        } else if target_ll == "ptr" && src_ll == "i64" {
            self.inttoptr_word(out, indent, &v, &src.name);
        } else if let Some(n) = crate::type_universe::bits_width(target) {
            // 2026-08-13 (pack): no-graph fallback for `as Bits<N>` —
            // same truncation contract as the casting-graph path.
            let tgt = format!("i{}", n);
            if src_ll == tgt {
                return TypedRegister {
                    name: src.name.clone(),
                    ty: target.clone(),
                };
            }
            writeln!(
                out,
                "{}{} = trunc {} {} to {}",
                indent, v, src_ll, src.name, tgt
            )
            .ok();
        } else if src_ll == target_ll {
            // Same LLVM type — relabel, never emit a cast. `trunc i64 %x to
            // i64` is not valid IR (2026-11-22, caught by the saltpetre
            // corpus after the width arm below landed).
            return TypedRegister {
                name: src.name.clone(),
                ty: target.clone(),
            };
        } else if super::fp_cast_op(&src_ll, &target_ll).is_some()
            || matches!(
                (
                    super::int_width(&src_ll),
                    super::int_width(&target_ll)
                ),
                (Some(from), Some(to)) if from != to
            )
        {
            // 2026-11-22 (issues #153/#154/#155): a WIDTH delta is never a
            // bitcast. `bitcast i64 %x to i32` is invalid IR — LLVM rejects
            // the module. Use the width-correct op: fpext/fptrunc inside the
            // float class, trunc/sext/zext inside the integer class, and bitcast
            // only for a genuine same-width class change (ptr↔i64).
            let op = match super::fp_cast_op(&src_ll, &target_ll) {
                Some(op) => op,
                None => {
                    let (from, to) = (
                        super::int_width(&src_ll).unwrap_or(64),
                        super::int_width(&target_ll).unwrap_or(64),
                    );
                    self.integer_cast_opcode(&src.ty, from, to)
                }
            };
            writeln!(
                out,
                "{}{} = {} {} {} to {}",
                indent, v, op, src_ll, src.name, target_ll
            )
            .ok();
        } else {
            writeln!(
                out,
                "{}{} = bitcast {} {} to {}",
                indent, v, src_ll, src.name, target_ll
            )
            .ok();
        }
        if address_cast {
            if let Some(st) = &src_strategy {
                self.fun.alloc_strategies.insert(v.to_string(), st.clone());
            }
        }
        TypedRegister {
            name: v.to_string(),
            ty: target.clone(),
        }
    }

    /// 2026-11-05 (H4 slice D): the AST Identifier arm, extracted verbatim so
    /// the HIR native expression family shares ONE implementation. Undo:
    /// inline back into emit_expr_inner's `Expr::Identifier` arm.
    pub(crate) fn emit_identifier_load(
        &mut self,
        out: &mut String,
        v: &str,
        name: &String,
        indent: &str,
    ) -> TypedRegister {
        // 2026-08-27 (Slice B): @-addressed trigger VALUE read — an
        // MMIO input pin: volatile load at the static address through
        // the boxed-pointer ABI. Writes never reach here (the
        // typechecker rejects pin assignment).
        if let Some(&addr) = self.ctx.trg_addresses.get(name.as_str()) {
            let p = self.fun.gen_reg();
            self.inttoptr_word(out, indent, &p, &addr.to_string());
            let r = self.fun.gen_reg();
            writeln!(
                out,
                "{}{} = load volatile i64, ptr {}, align 8",
                indent, r, p
            )
            .ok();
            return TypedRegister {
                name: r,
                ty: Type::int(),
            };
        }
        // 2026-08-15 (coll grow-on-full): `#Self` in a member body is
        // the receiver HANDLE (the boxed-self pointer re-boxed to the
        // target's integer width). The scaffolded push/pop grow guards
        // pass it to the capacity intrinsics (`Resize#(#Self, cap*2)`)
        // and the Grow/Shrink strategy bindings. §15.1 hashword.
        if name == "#Self" {
            if let Some((_, self_ptr)) = self.fun.self_binding.clone() {
                let iw = format!("i{}", self.ctx.int_bits);
                let h = self.fun.gen_reg();
                writeln!(out, "{}{} = ptrtoint ptr {} to {}", indent, h, self_ptr, iw).ok();
                return TypedRegister {
                    name: h,
                    ty: Type::int(),
                };
            }
        }
        // 2026-08-07 (object instance pools): a bare member name in an
        // UNPACKED member body resolves to the instance's top-level
        // slot — `data` inside `st`'s push → the `st.data` field.
        // 2026-08-17 (param/field shadowing): a member-body PARAMETER
        // or local shadows a same-named instance field (lexical
        // scoping). `txn init(cap: Int)` on obj HashMap has a state
        // field `cap` (slot 6); without this guard, `cap` in the body
        // resolved to the field column (zero at init) instead of the
        // passed seed — dropping the 2*N capacity seed so cap
        // defaulted to 256 (hash_ops_idio sum froze at 2·Σ0..255). A
        // bound local/param must win; fall through to the local lookup
        // below. 2026-08-18: nulling the prefix (flat) instead of an
        // empty `if` block.
        let pooled_prefix = if self.fun.let_bindings.contains_key(name) {
            None
        } else {
            self.fun.self_prefix.clone()
        };
        if let Some((prefix, row_reg)) = pooled_prefix {
            let slot = format!("{}.{}", prefix, name);
            if let Some(&idx) = self.ctx.field_index_map.get(&slot) {
                let (row, row_ty, load_ty) =
                    self.emit_instance_column_row(out, indent, idx, &row_reg);
                if matches!(&row_ty, Type::Vector(_, _)) {
                    return TypedRegister {
                        name: row,
                        ty: row_ty,
                    };
                }
                let loaded = self.fun.gen_reg();
                writeln!(out, "{}{} = load {}, ptr {}", indent, loaded, load_ty, row).ok();
                // 2026-11-28 (wasm32 width-channel completion): record the
                // loaded width so the very next consumer sees it — this is the
                // producer-side record that the harvest alone cannot provide.
                if load_ty == "i64" {
                    self.fun.record_value_width(&loaded, BOXED_WORD);
                }
                return TypedRegister {
                    name: loaded,
                    ty: row_ty,
                };
            }
            // 2026-08-09 (Bug 1 / Phase 5): a BOXED/SPILLED member body
            // has no `{base}.{member}` field slot (the instance is a
            // per-heap block, not a pooled column) — resolve the member
            // through the boxed_offsets layout directly: inttoptr the
            // handle + GEP the byte offset.
            if let Some(offsets) = self.ctx.boxed_offsets.get(prefix.as_str()).cloned() {
                if let Some((off, mty)) = offsets.get(name) {
                    // 2026-10-23 (wasm32 obj-init): boxed obj handles
                    // and pointer-sized member slots follow
                    // `ctx.int_bits`; the native i64 boxed-word form
                    // is invalid on wasm32.
                    let hw = self.value_width_or_target_width(out, &row_reg);
                    let ptr = self.fun.gen_reg();
                    writeln!(
                        out,
                        "{}{} = inttoptr {} {} to ptr",
                        indent, ptr, hw, row_reg
                    )
                    .ok();
                    let gep = self.fun.gen_reg();
                    writeln!(
                        out,
                        "{}{} = getelementptr i8, ptr {}, i64 {}",
                        indent, gep, ptr, off
                    )
                    .ok();
                    let llvm_ty = self.llvm_type(mty);
                    let loaded = self.fun.gen_reg();
                    writeln!(out, "{}{} = load {}, ptr {}", indent, loaded, llvm_ty, gep).ok();
                    return TypedRegister {
                        name: loaded,
                        ty: mty.clone(),
                    };
                }
            }
        }
        /// 2026-08-07 (Phase 7): a let MUTATED via `x = ...` is
        /// redirected to an alloca slot by the assign — reads must load
        // from the slot (fresh across loop iterations), NOT resolve a
        // stale `last_val_temps` register that is not dominated in a
        // loop (accumulating `acc = acc + i` in a foreach summed to
        // zero). Checked before last_val_temps.
        let slot_opt: Option<String> = self
            .fun
            .let_bindings
            .get(name)
            .filter(|r| self.fun.let_binding_allocas.contains(*r))
            .cloned();
        if let Some(slot) = slot_opt {
            let briev_ty = self.get_local_type(name);
            // 2026-12-26 (PE-5 C3): a private scalar slot narrowed from the
            // target word loads at its physical width and sign-extends back,
            // so every downstream consumer sees the declared width unchanged.
            if let Some(narrow) = self.fun.narrowed_slots.get(&slot).cloned() {
                let target = self.value_slot_llvm_type(&briev_ty);
                let loaded = self.load_narrow_slot(out, indent, &slot, &narrow, &target);
                return TypedRegister {
                    name: loaded,
                    ty: briev_ty,
                };
            }
            // 2026-12-04 (issue #194 regression): a struct slot holds the
            // boxed-word handle, not the FFI pointer. value_slot_llvm_type
            // answers the storage form so the load matches the alloca.
            let llvm_ty = self.value_slot_llvm_type(&briev_ty);
            let loaded = self.fun.gen_reg();
            writeln!(
                out,
                "{}{} = load {}, ptr {}, align 8",
                indent, loaded, llvm_ty, slot
            )
            .ok();
            // The load is a value PRODUCER: record what it emitted, so a
            // consumer of a struct local (a `ptr` image address here, not the
            // `llvm_type`-derived guess) converts from the emission, never
            // from a type (Golden Rule 26; issue #205).
            self.fun.record_value_width(&loaded, llvm_ty.clone());
            return TypedRegister {
                name: loaded,
                ty: briev_ty,
            };
        }
        // 2026-08-06 (fix): a closure-let identifier reads its env
        // block address (a real first-class value) — resolved by the
        // normal let-binding path below.
        // 2026-07-29: Accumulation chaining — check last_val_temps FIRST.
        // When a field is written multiple times in one iteration, the second
        // read must return the just-computed value, not the loop-header phi,
        // so the first write forms a live dependency chain (not dead code).
        if let Some(reg) = self.fun.last_val_temps.get(name) {
            let briev_ty = self
                .fun
                .last_val_types
                .get(name)
                .cloned()
                .or_else(|| {
                    self.ctx
                        .field_index_map
                        .get(name)
                        .and_then(|idx| self.ctx.field_briev_types.get(*idx).cloned())
                })
                .unwrap_or(Type::int());
            return TypedRegister {
                name: reg.clone(),
                ty: briev_ty,
            };
        }
        // 2026-07-29: Path 2 — Vector phi group extractelement.
        // Checked after last_val_temps so that intra-iteration writes
        // to vector-grouped fields (if any) resolve correctly.
        if !self.fun.active_vector_groups.is_empty() {
            let groups_clone = self.fun.active_vector_groups.clone();
            let f2p_clone = self.fun.field_to_phi.clone();
            let f2l_clone = self.fun.field_to_lane.clone();
            if let Some(lane_reg) = crate::backend::llvm::vector_phi::emit_extractelement(
                &mut self.fun,
                out,
                name,
                &groups_clone,
                &f2p_clone,
                &f2l_clone,
                indent,
            ) {
                let briev_ty = self
                    .ctx
                    .field_index_map
                    .get(name)
                    .and_then(|idx| self.ctx.field_briev_types.get(*idx).cloned())
                    .unwrap_or(Type::int());
                return TypedRegister {
                    name: lane_reg,
                    ty: briev_ty,
                };
            }
        }
        // 2026-07-31 (A5): obj member `self` slot read — a bare slot
        // name in a member body resolves to self+offset (GEP + load).
        // Array slots are skipped here — `data[i]` is handled by the
        // Index arm (self-slot array GEP), not loaded as a scalar.
        // 2026-08-18 (shadow guard, BOXED read): a bound param/local
        // shadows a same-named field here too — symmetric with the
        // pooled read guard above and the boxed write guard in
        // emit_stmt.rs.
        let self_binding = if self.fun.let_bindings.contains_key(name) {
            None
        } else {
            self.fun.self_binding.clone()
        };
        if let Some((self_type, self_ptr)) = &self_binding {
            let is_self_slot = self
                .ctx
                .struct_types
                .get(self_type)
                .map_or(false, |f| f.iter().any(|(n, _)| n == name));
            if is_self_slot {
                let (slot_ty, _) = self
                    .ctx
                    .struct_types
                    .get(self_type)
                    .and_then(|f| f.iter().find(|(n, _)| n == name))
                    .map(|(_, ty)| (ty.clone(), ()))
                    .unwrap_or((Type::int(), ()));
                if !matches!(slot_ty, Type::Vector(_, _)) {
                    let offset = self.lookup_field_offset(self_type, name);
                    let gep = self.fun.gen_reg();
                    writeln!(
                        out,
                        "{}{} = getelementptr i8, ptr {}, i64 {}",
                        indent, gep, self_ptr, offset
                    )
                    .ok();
                    // 2026-08-01 (D3): a STRUCT-typed self-slot
                    // (`inner: ListBuffer<T>`) — its value is its
                    // ADDRESS (the instance lives in the obj's
                    // storage), like state-slots/struct-literals. Field
                    // access on it (`inner.data`) GEPs the address;
                    // loading the aggregate would break
                    // emit_field_access's inttoptr base.
                    let is_struct_slot = match &slot_ty {
                        Type::Custom(n) => self.ctx.struct_types.contains_key(n),
                        Type::Applied(n, _) => self.ctx.struct_types.contains_key(n),
                        _ => false,
                    };
                    if is_struct_slot {
                        let addr = self.fun.gen_reg();
                        writeln!(out, "{}{} = ptrtoint ptr {} to i64", indent, addr, gep).ok();
                        return TypedRegister {
                            name: addr,
                            ty: slot_ty,
                        };
                    }
                    // 2026-08-13 (Phase 5): an `atomic` self-slot reads
                    // with an atomic load.
                    if let Some(ordering) = self.atomic_field_ordering(self_type, name) {
                        let alt = if matches!(slot_ty, Type::Ptr(_)) {
                            format!("i{}", self.ctx.int_bits)
                        } else {
                            self.llvm_type(&slot_ty)
                        };
                        let asz =
                            types::type_size(&slot_ty, self.ctx.type_universe.as_ref()).max(1);
                        let aval = self.fun.gen_reg();
                        writeln!(
                            out,
                            "{}{} = load atomic {}, ptr {} {}, align {}",
                            indent, aval, alt, gep, ordering, asz
                        )
                        .ok();
                        return TypedRegister {
                            name: aval,
                            ty: slot_ty,
                        };
                    }
                    // 2026-08-13 (pack): a packed self-slot reads its
                    // bit-slice out of the byte image (whole-byte =
                    // plain aligned load); typed Bits(bits) — the
                    // register's true width.
                    if let Some(pf) = self.packed_field(self_type, name) {
                        let pv = self.emit_packed_field_load(out, indent, &gep, &pf);
                        return TypedRegister {
                            name: pv,
                            ty: Type::Bits(pf.bits),
                        };
                    }
                    // 2026-08-01 (D3): a Ptr-typed self-slot stores the
                    // HANDLE at i{int_bits} (ptrtoint at store) — load
                    // that width, not `ptr`, so inttoptr consumers
                    // (`buckets[h]`) work. 2026-08-11: width-aware —
                    // a wasm32 pointer slot is i32, not hardcoded i64.
                    let llvm_ty = if matches!(slot_ty, Type::Ptr(_)) {
                        format!("i{}", self.ctx.int_bits)
                    } else {
                        self.llvm_type(&slot_ty)
                    };
                    let val = self.fun.gen_reg();
                    writeln!(out, "{}{} = load {}, ptr {}", indent, val, llvm_ty, gep).ok();
                    return TypedRegister {
                        name: val,
                        ty: slot_ty,
                    };
                }
                // 2026-08-01 (A10): a self-slot ARRAY name (`data` in
                // `data[i]`) is consumed by the Index arm's self-slot
                // GEP path, so its identifier read is dead. Return the
                // self pointer as a placeholder — falling through to
                // the global lookup emitted an undefined `@data` global
                // (the scalar self-slot read above deliberately skips
                // Vector slots).
                return TypedRegister {
                    name: self_ptr.clone(),
                    ty: slot_ty,
                };
            }
        }
        // 2026-07-17: Remaining paths: local binding,
        // phi register, state field, global constant.
        if let Some(reg) = self.get_local(name) {
            if self.fun.native_parameter_slots.contains(&reg) {
                let ty = self.get_local_type(name);
                let loaded = self.fun.gen_reg();
                writeln!(
                    out,
                    "{}{} = load {}, ptr {}",
                    indent,
                    loaded,
                    self.llvm_type(&ty),
                    reg
                )
                .ok();
                return TypedRegister { name: loaded, ty };
            }
            // 2026-07-18: If the binding is an alloca (param slot,
            // uninitialized let, or txn param slot), emit a load.
            if self.fun.param_slots.values().any(|s| s == &reg)
                || self.fun.let_binding_allocas.contains(&reg)
            {
                let ty = self.get_local_type(name);
                // A slice slot stores the whole two-word aggregate; the
                // default i64 load below is for boxed scalar slots.
                if matches!(ty, Type::Slice { .. }) {
                    let slot_ty = self.value_slot_llvm_type(&ty);
                    let loaded = self.fun.gen_reg();
                    writeln!(
                        out,
                        "{}{} = load {}, ptr {}, align 8",
                        indent, loaded, slot_ty, reg
                    )
                    .ok();
                    return TypedRegister { name: loaded, ty };
                }
                let loaded = self.fun.gen_reg();
                writeln!(out, "{}{} = load i64, ptr {}, align 8", indent, loaded, reg).ok();
                // 2026-08-11 (Phase 2a2 fix): a BOXED param slot holds
                // the boxed i64 machine word (String/Data = address,
                // Char = native i32, Bool = i8). Unbox at the load —
                // the same conversion state-field reads apply — so the
                // value's SSA type matches its register. Previously the
                // param was typed `int()`, which on wasm32 is i32, so a
                // String param was re-widened (`sext i32`) on store.
                if self.is_string_operand(&ty) || self.is_blob_operand(&ty) {
                    let p = self.fun.gen_reg();
                    self.inttoptr_word(out, indent, &p, &loaded);
                    TypedRegister { name: p, ty }
                } else if self.is_protocol_member(&ty, "Char") {
                    let t = self.fun.gen_reg();
                    writeln!(out, "{}{} = trunc i64 {} to i32", indent, t, loaded).ok();
                    TypedRegister { name: t, ty }
                } else if self.is_protocol_member(&ty, "Bool") {
                    let t = self.fun.gen_reg();
                    writeln!(out, "{}{} = trunc i64 {} to i8", indent, t, loaded).ok();
                    TypedRegister { name: t, ty }
                } else if self.is_protocol_member(&ty, "Float") {
                    // 2026-10-05 (json.bv): a Float param is boxed into
                    // its i64 slot (bitcast <float width> → integer, zext to
                    // i64). Unbox at the read — a raw i64 in a float operand
                    // (`fmul fast float <i64>`) is invalid IR. 2026-12-23:
                    // derive the element width from the declared type so
                    // Half/Float16 params unbox as half, not float.
                    let lt = self.llvm_type(&ty);
                    match lt.as_str() {
                        "double" => {
                            let d = self.fun.gen_reg();
                            writeln!(out, "{}{} = bitcast i64 {} to double", indent, d, loaded)
                                .ok();
                            TypedRegister { name: d, ty }
                        }
                        "half" | "bfloat" => {
                            let t = self.fun.gen_reg();
                            let f = self.fun.gen_reg();
                            writeln!(
                                out,
                                "{}{} = trunc {BOXED_WORD} {} to i16",
                                indent, t, loaded
                            )
                            .ok();
                            writeln!(out, "{}{} = bitcast i16 {} to {}", indent, f, t, lt).ok();
                            TypedRegister { name: f, ty }
                        }
                        _ => {
                            let t = self.fun.gen_reg();
                            let f = self.fun.gen_reg();
                            writeln!(out, "{}{} = trunc i64 {} to i32", indent, t, loaded).ok();
                            writeln!(out, "{}{} = bitcast i32 {} to float", indent, f, t).ok();
                            TypedRegister { name: f, ty }
                        }
                    }
                } else {
                    // 2026-08-11 (Phase 2a2 fix): a narrow INTEGER
                    // param (`Int` on wasm32 is i32) is widened to the
                    // i64 slot at function entry; reading it back must
                    // truncate to the native width so the register type
                    // matches the value's Briev type (i32, not i64).
                    let lt = self.llvm_type(&ty);
                    if lt.starts_with('i') && lt != "i64" {
                        let t = self.fun.gen_reg();
                        writeln!(out, "{}{} = trunc i64 {} to {}", indent, t, loaded, lt).ok();
                        TypedRegister { name: t, ty }
                    } else {
                        TypedRegister { name: loaded, ty }
                    }
                }
            } else {
                let ty = self.get_local_type(name);
                // 2026-08-13: a boxed Bool/Char param is registered in
                // let_binding_types as Int (emit_definition line 2066);
                // let_original_types keeps the true Briev type. Recover
                // it so the Char case can unbox below.
                let orig_ty = self
                    .fun
                    .let_original_types
                    .get(name)
                    .cloned()
                    .unwrap_or_else(|| ty.clone());
                // 2026-08-13: a Float/Double param is boxed to an i64
                // handle at function entry (emit_box_param), with the
                // native float register cached in reg_float_cache. Any
                // read of the local must yield the NATIVE float, else a
                // `f as String` cast emits `call float_to_str(float %boxed_i64)`
                // (a type mismatch). Unbox through the cache.
                if self.is_protocol_member(&ty, "Float")
                    && let Some(cached) = self.fun.reg_float_cache.get(&reg)
                {
                    TypedRegister {
                        name: cached.clone(),
                        ty,
                    }
                } else if ty == Type::int() && self.is_protocol_member(&orig_ty, "Char") {
                    // 2026-08-13: a boxed Char param is registered in
                    // let_binding_types as Int (the box) while
                    // let_original_types keeps Char. Its register is a
                    // boxed i64; truncate to the native i32 the literal
                    // comparisons / casts expect.
                    // 2026-10-05 (json.bv): the `ty == Int` guard is
                    // REQUIRED — a NATIVE Char local (`let c: Char =
                    // char_at(...)`, typed Char, register already i32)
                    // must NOT be truncated (`trunc i64 <i32>` =
                    // invalid IR; `c as Int` then mis-lowered). Mirrors
                    // the String/obj branches' guard.
                    let t = self.fun.gen_reg();
                    writeln!(out, "{}{} = trunc i64 {} to i32", indent, t, reg).ok();
                    TypedRegister {
                        name: t,
                        ty: orig_ty,
                    }
                } else if (self.is_string_operand(&orig_ty) || self.is_blob_operand(&orig_ty))
                    && ty == Type::int()
                {
                    // 2026-08-28 (String ABI fix): a boxed String/Data
                    // txn param is typed Int (the box) but physically
                    // an i64 handle pointing at [len][bytes]. The
                    // Char arm above truncates; this arm inttoptrs
                    // to recover the ptr so downstream String ops
                    // (length, compare, slice) and adapt_to_i64
                    // (ptrtoint) work correctly. The round-trip is
                    // folded by LLVM's optimizer.
                    let t = self.fun.gen_reg();
                    self.inttoptr_word(out, indent, &t, &reg);
                    TypedRegister {
                        name: t,
                        ty: orig_ty,
                    }
                } else if ty == Type::int()
                    && Self::boxed_obj_base(&orig_ty, &self.ctx.struct_types)
                        .is_some_and(|base| !self.ctx.spawn_pools.contains_key(&base))
                {
                    // 2026-08-28 (String ABI fix, obj params): a boxed
                    // OBJ param (StringBuilder, custom structs) is an
                    // i64 heap-block handle — inttoptr to recover the
                    // ptr so field access and member calls on the
                    // recovered self work. Spawn-pool handles are
                    // EXCLUDED: a row id is not a heap pointer (mirrors
                    // the get_local fallback restriction).
                    let t = self.fun.gen_reg();
                    self.inttoptr_word(out, indent, &t, &reg);
                    TypedRegister {
                        name: t,
                        ty: orig_ty,
                    }
                } else {
                    TypedRegister {
                        name: reg.clone(),
                        ty,
                    }
                }
            }
        } else if let Some(phi_reg_str) = self
            .fun
            .pending_phi_backedge
            .get(name)
            .cloned()
            .or_else(|| self.fun.phi_field_regs.get(name).cloned())
        {
            // 2026-08-26 (folded-shape correctness): when a guard
            // conditionally rewrote a field mid-body, its merge phi is
            // registered in pending_phi_backedge ONLY — preferring the
            // static header phi here made every LATER statement chain
            // off the stale pre-guard value (two-when repro: second
            // `acc += …` added to the entry value, first add lost).
            // pending_phi_backedge is seeded with the same header regs
            // at body start, so preferring it changes nothing before
            // any merge and picks up merges afterwards.
            let phi_reg_str = &phi_reg_str;
            let briev_ty = self
                .ctx
                .field_index_map
                .get(name)
                .and_then(|idx| self.ctx.field_briev_types.get(*idx).cloned())
                .unwrap_or(Type::int());
            if briev_ty == Type::float64() {
                // 2026-07-21: With native float types, phi is already double.
                // Check field_types to determine if conversion is needed.
                let is_native = self
                    .ctx
                    .field_index_map
                    .get(name)
                    .and_then(|idx| self.ctx.field_types.get(*idx))
                    .map_or(false, |t| t == "double");
                if is_native {
                    let dbl_reg = phi_reg_str.clone();
                    self.fun
                        .reg_float_cache
                        .insert(phi_reg_str.clone(), dbl_reg.clone());
                    TypedRegister {
                        name: dbl_reg,
                        ty: Type::float64(),
                    }
                } else {
                    let dbl = self.fun.gen_reg();
                    writeln!(
                        out,
                        "{}{} = bitcast i64 {} to double",
                        indent, dbl, phi_reg_str
                    )
                    .ok();
                    self.fun
                        .reg_float_cache
                        .insert(phi_reg_str.clone(), dbl.clone());
                    TypedRegister {
                        name: dbl,
                        ty: Type::float64(),
                    }
                }
            } else if briev_ty == Type::float() {
                // 2026-07-21: With native float types, phi is already float.
                let is_native = self
                    .ctx
                    .field_index_map
                    .get(name)
                    .and_then(|idx| self.ctx.field_types.get(*idx))
                    .map_or(false, |t| t == "float");
                if is_native {
                    let fl_reg = phi_reg_str.clone();
                    self.fun
                        .reg_float_cache
                        .insert(phi_reg_str.clone(), fl_reg.clone());
                    TypedRegister {
                        name: fl_reg,
                        ty: Type::float(),
                    }
                } else {
                    let tr = self.fun.gen_reg();
                    let fl = self.fun.gen_reg();
                    writeln!(out, "{}{} = trunc i64 {} to i32", indent, tr, phi_reg_str).ok();
                    writeln!(out, "{}{} = bitcast i32 {} to float", indent, fl, tr).ok();
                    self.fun
                        .reg_float_cache
                        .insert(phi_reg_str.clone(), fl.clone());
                    TypedRegister {
                        name: fl,
                        ty: Type::float(),
                    }
                }
            } else {
                TypedRegister {
                    name: phi_reg_str.clone(),
                    ty: briev_ty,
                }
            }
        } else if self.ctx.plain_lets.contains(name) {
            // 2026-10-17 (plain storage): a plain let loads from its
            // module-scope @global with its NATIVE llvm type — no
            // %State access, no i64-slot boxing. Same value, same
            // name; the machine simply doesn't carry it.
            let (ty, _) = self
                .ctx
                .plain_global_types
                .get(name)
                .cloned()
                .unwrap_or((Type::int(), None));
            let llvm_ty = self.plain_global_llvm_type(&ty);
            let r = self.fun.gen_reg();
            if self.plain_context_active() {
                let slot = self
                    .emit_plain_slot_addr(out, indent, name)
                    .expect("plain field missing from %PlainState index");
                writeln!(
                    out,
                    "{}{} = load {}, ptr {}, align 8",
                    indent, r, llvm_ty, slot
                )
                .ok();
            } else {
                writeln!(
                    out,
                    "{}{} = load {}, ptr @{}, align 8",
                    indent, r, llvm_ty, name
                )
                .ok();
            }
            TypedRegister { name: r, ty }
        } else if let Some(&idx) = self.ctx.field_index_map.get(name) {
            // 2026-07-19: Load with native type from field_types (e.g. "float",
            // "double", "i64"). No unboxing needed — LLVM type matches %State
            // struct layout. Phi registers remain i64 (handled above).
            // 2026-07-20: State fields are always i64 in %State. For float-typed
            // fields, trunc+bitcast i64 → float so downstream arithmetic gets
            // correct types (matches the phi path at lines 100-104).
            let (loaded, briev_ty) = self.emit_state_load_i64_by_idx(out, indent, idx);
            // 2026-07-21: With native float types, the load already returns
            // float/double. Check field_types[idx] to skip the conversion.
            let field_llvm_ty = self
                .ctx
                .field_types
                .get(idx)
                .cloned()
                .unwrap_or_else(|| "i64".to_string());
            if briev_ty == Type::float64() && field_llvm_ty == "double" {
                TypedRegister {
                    name: loaded,
                    ty: Type::float64(),
                }
            } else if briev_ty == Type::float() && field_llvm_ty == "float" {
                TypedRegister {
                    name: loaded,
                    ty: Type::float(),
                }
            } else if briev_ty == Type::float64() {
                let dbl = self.fun.gen_reg();
                writeln!(out, "{}{} = bitcast i64 {} to double", indent, dbl, loaded).ok();
                TypedRegister {
                    name: dbl,
                    ty: Type::float64(),
                }
            } else if briev_ty == Type::float() {
                let tr = self.fun.gen_reg();
                let fl = self.fun.gen_reg();
                writeln!(out, "{}{} = trunc i64 {} to i32", indent, tr, loaded).ok();
                writeln!(out, "{}{} = bitcast i32 {} to float", indent, fl, tr).ok();
                TypedRegister {
                    name: fl,
                    ty: Type::float(),
                }
            } else if self.is_string_operand(&briev_ty) || self.is_blob_operand(&briev_ty) {
                // 2026-08-01 (B0): A Briev String value is a ptr to a
                // length-prefixed [len][bytes] buffer. State slots hold
                // the address as an i64 machine word (uniform %State
                // layout, push_field_type), so a String field load must
                // inttoptr the slot back to the ptr representation —
                // mirroring the float unboxing branches above and the
                // Ptr<T> state-adapter pattern.
                // 2026-08-07 (Phase 7): Data shares the [len][bytes]
                // representation (Blob protocol) — its state slots
                // must inttoptr the same way.
                let str_p = self.fun.gen_reg();
                self.inttoptr_word(out, indent, &str_p, &loaded);
                TypedRegister {
                    name: str_p,
                    ty: briev_ty,
                }
            } else {
                // 2026-08-10: flexible Int/UInt %State slots are now
                // i{int_bits} (push_field_type), so `loaded` is already
                // the arithmetic width — no trunc needed. Bool/String/
                // Data/Ptr slots stay i64 and are boxed/unboxed above.
                let enum_handle = matches!(
                    &briev_ty,
                    Type::Custom(n) | Type::Applied(n, _)
                        if self.is_enum_type_name(n)
                );
                if enum_handle && field_llvm_ty == "i64" && self.ctx.int_bits < 64 {
                    let tr = self.fun.gen_reg();
                    writeln!(out, "{}{} = trunc i64 {} to i32", indent, tr, loaded).ok();
                    self.fun.record_value_width(tr.clone(), "i32".to_string());
                    TypedRegister {
                        name: tr,
                        ty: briev_ty,
                    }
                } else {
                    if enum_handle {
                        self.fun
                            .value_llvm_ty
                            .insert(loaded.clone(), field_llvm_ty.clone());
                    }
                    TypedRegister {
                        name: loaded,
                        ty: briev_ty,
                    }
                }
            }
        } else if let Some((ty, _)) = self.ctx.constants.get(name) {
            // 2026-07-17: Load global constants with the correct LLVM
            // type. Float constants are declared as `constant float` in
            // the IR (not i64), so loading them as i64 produces garbage
            // bits and type mismatches in float operations.
            if *ty == Type::float() {
                writeln!(out, "{}{} = load float, ptr @{}", indent, v, name).ok();
                TypedRegister {
                    name: v.to_string(),
                    ty: Type::float(),
                }
            } else if *ty == Type::float64() {
                writeln!(out, "{}{} = load double, ptr @{}", indent, v, name).ok();
                TypedRegister {
                    name: v.to_string(),
                    ty: Type::float64(),
                }
            } else if self.is_string_operand(ty) {
                // 2026-08-01 (B3): a String constant's @s global holds
                // the [len][bytes] pointer; load it as a ptr and type it
                // with the DECLARED constant type (a String member, not
                // a hardcoded Type::string()) so reflection/ops see the
                // right protocol. Was load i64 typed Int, which broke
                // `s::Length` on an unwritten literal (const-folded to a
                // global).
                writeln!(out, "{}{} = load ptr, ptr @{}", indent, v, name).ok();
                TypedRegister {
                    name: v.to_string(),
                    ty: ty.clone(),
                }
            } else if *ty == Type::int() {
                let hw = format!("i{}", self.ctx.int_bits);
                writeln!(out, "{}{} = load {}, ptr @{}", indent, v, hw, name).ok();
                TypedRegister {
                    name: v.to_string(),
                    ty: Type::int(),
                }
            } else {
                // 2026-10-22: use the same target-derived type as the
                // constant global. Flexible Int is i32 on wasm32; a
                // hardcoded i64 load made comparisons invalid.
                let llvm_ty = self.llvm_type(ty);
                writeln!(out, "{}{} = load {}, ptr @{}", indent, v, llvm_ty, name).ok();
                // 2026-11-17 (corpus slice C): record the ACTUAL width. A
                // `const BASE: Ptr<Int>` loads as `ptr`, but every adapter that
                // sees the stamped `Ptr` type assumes an i64 handle and emits
                // `inttoptr i64 <ptr>` — invalid IR. `reg_value_ll` is the
                // width channel the cast lane already maintains for precisely
                // this "stamped type lies about the register width" problem
                // (reg_llvm_ty is NOT used: it can be stale after a re-material
                // step and trusting it regressed three tier1 fixtures).
                if llvm_ty == "ptr" {
                    self.fun
                        .value_llvm_ty
                        .insert(v.to_string(), "ptr".to_string());
                }
                TypedRegister {
                    name: v.to_string(),
                    ty: ty.clone(),
                }
            }
        } else if let Some(init) = self.ctx.inits.get(name) {
            // 2026-08-09 (init kind, Phase 2): a runtime-seeded
            // invariant reads its seeded global. Load with the declared
            // type (like the constants path) — the global is a mutable
            // i64/float/double/ptr slot seeded once in the pre-reactor
            // phase and never written again.
            let ty = &init.ty;
            if *ty == Type::float() {
                writeln!(out, "{}{} = load float, ptr @{}", indent, v, name).ok();
                TypedRegister {
                    name: v.to_string(),
                    ty: Type::float(),
                }
            } else if *ty == Type::float64() {
                writeln!(out, "{}{} = load double, ptr @{}", indent, v, name).ok();
                TypedRegister {
                    name: v.to_string(),
                    ty: Type::float64(),
                }
            } else if self.is_string_operand(ty) || matches!(ty, Type::Ptr(_)) {
                writeln!(out, "{}{} = load ptr, ptr @{}", indent, v, name).ok();
                // 2026-11-17 (class C1): record the ACTUAL width. A `Ptr`-typed
                // constant loads as a real `ptr`, but the stamped type maps to
                // the i64 handle domain, so every consumer that trusts the stamp
                // treats this pointer as an i64 (`store i64 %t0` into a slot).
                self.fun
                    .value_llvm_ty
                    .insert(v.to_string(), "ptr".to_string());
                TypedRegister {
                    name: v.to_string(),
                    ty: ty.clone(),
                }
            } else {
                writeln!(out, "{}{} = load i64, ptr @{}", indent, v, name).ok();
                TypedRegister {
                    name: v.to_string(),
                    ty: Type::int(),
                }
            }
        } else {
            // 2026-11-17 (class D): the last resort. A name that is not a phi, a
            // plain let, a %State field, or an `init` global is NOT
            // automatically a module global — assuming so emits `load … ptr
            // @name` for a symbol nothing declares, and the failure surfaces
            // kilometres away as an LLVM verifier dump (`use of undefined value
            // '@FD_STDOUT'`, from an `export let` that both storage walks
            // skipped). Say what is wrong here instead, and only fall back to a
            // global when the name IS one.
            if !self.ident_is_module_global(name) {
                // Not a symbol this module defines. Emitting `load … ptr @name`
                // produced invalid IR that surfaced only at `opt` (class D:
                // `export let` was skipped by both storage walks). Warn with the
                // cause and materialise a zero instead: the module stays valid,
                // nothing references an undeclared symbol, and the build says
                // what happened. A placeholder *declaration* would be worse —
                // it would look intentional and silently carry 0.
                self.warnings.push(format!(
                    "warning: `{name}` is read but has no storage in this module — it is not a \
                     local, a `%State` field, a plain global, a constant, or an init global. It \
                     is treated as 0. If it is declared at module scope, the declaration is not \
                     reaching the backend (an `export`-wrapped `let` is the known shape); if it \
                     is meant to be imported, add the import."
                ));
                // The placeholder is typed as flexible `Int`, whose LLVM
                // width is `ctx.int_bits` (i32 on wasm32). Emitting a
                // hard-coded i64 zero here makes every later `ensure_typed_value`
                // believe an i64 register already has its expected i32 type,
                // producing an invalid `store i32 %i64`. Keep the emission fact
                // with the value and record its width.
                let zero_ty = format!("i{}", self.ctx.int_bits);
                writeln!(out, "{}{} = add {} 0, 0", indent, v, zero_ty).ok();
                self.fun.record_value_width(v.to_string(), zero_ty);
                return TypedRegister {
                    name: v.to_string(),
                    ty: Type::int(),
                };
            }
            writeln!(out, "{}{} = load i64, ptr @{}", indent, v, name).ok();
            TypedRegister {
                name: v.to_string(),
                ty: Type::int(),
            }
        }
    }

    /// Is `name` a symbol this module actually emits a global for?
    ///
    /// Used only by the identifier read's last resort: a `true` answer means the
    /// `load … ptr @name` is well-formed, a `false` answer is a compiler bug (or
    /// a program the frontend should have rejected) and must not become IR.
    /// 2026-11-18 (issue #7): made `pub(crate)` so the post-outline validation
    /// (`validate_cold_body_idents`) shares the EXACT predicate the emission
    /// uses — they must never disagree.
    pub(crate) fn ident_is_module_global(&self, name: &str) -> bool {
        if self.ctx.constants.contains_key(name)
            || self.ctx.inits.contains_key(name)
            || self.ctx.plain_global_types.contains_key(name)
            || self.ctx.mmio_fields.contains_key(name)
            || self.ctx.component_initializers.contains_key(name)
        {
            return true;
        }
        // Synthetic and runtime-provided symbols never reach the maps above.
        const SYNTHETIC_PREFIXES: &[&str] = &[
            "str.",
            "chan_val_",
            "briev_",
            "__briev_",
            "cell$",
            "arg",
            "coll_arena_",
            "__arena_",
            "__spawn_next_",
        ];
        if SYNTHETIC_PREFIXES.iter().any(|p| name.starts_with(p)) {
            return true;
        }
        // A `Type.member` name is an unpacked instance column, registered as a
        // %State field — reaching here means the instance was not unpacked, which
        // the field map has already reported.
        name.contains('.')
    }

    pub(crate) fn emit_expr_inner(
        &mut self,
        out: &mut String,
        v: &str,
        expr: &Expr,
        indent: &str,
    ) -> TypedRegister {
        match expr {
            // ── Literals ─────────────────────────────────────────────
            Expr::Consume(inner) => self.emit_consume_operand(out, inner, indent),

            // 2026-08-26 (async Phase C): await drives the segmented task
            // through the C scheduler's round-robin and returns its result.
            // A non-task value passes through unchanged (briev_await returns
            // out-of-range handles as-is — the deadlock-posture identity).
            Expr::Await(inner) => {
                let reg = self.emit_await_handle(out, inner, indent);
                self.fun.invalidate_state_value_cache();
                reg
            }

            Expr::Decimal(n) => self.emit_int(out, v, *n, indent),
            Expr::Char(c) => {
                // 2026-08-01 (audit): a Char literal emits at its NATIVE i32
                // width (the universe declares Char = 32-bit), matching Char
                // state fields and cast results. Boxed Char params are the
                // sole i64 exception (zext at defn entry). The Print#
                // dispatch and adapt_to_i64 widen i32 → i64 for the runtime
                // ABI; the register's ty carries `Char` so the generic
                // Print# routes it to __print_char (not __print_int).
                writeln!(out, "{}{} = add i32 0, {}", indent, v, *c as i64).ok();
                TypedRegister {
                    name: v.to_string(),
                    ty: Type::char_(),
                }
            }
            Expr::TaggedLiteral(n, _) => self.emit_int(out, v, *n, indent),
            Expr::Float(f) => {
                // 2026-07-29: Direct bitcast from hex bits — LLVM IR accepts
                // the integer pattern directly, and the bitcast result is
                // already float-typed (no add/fadd wrappers). The hex bits
                // also stop the verifier rejecting high-precision literals.
                // 2026-11-22 (#153): the width comes from the DECLARED type
                // when the enclosing statement knows one — see
                // emit_float_literal_at.
                let width = self.fun.pending_float_width.clone();
                self.emit_float_literal_at(out, v, *f, width.as_deref().unwrap_or("float"), indent)
            }
            Expr::Bool(b) => {
                let val = if *b { 1 } else { 0 };
                writeln!(out, "{}{} = add i8 0, {}", indent, v, val).ok();
                TypedRegister {
                    name: v.to_string(),
                    ty: Type::bool_(),
                }
            }
            Expr::BeginProgram => {
                // True exactly once at program start (entry-loop). Reads the
                // node's `@briev_begin_<name>` flag; the node's body clears it
                // when its goal is met, so the precondition stops gating after
                // the entry loop completes. Outside a transaction (no txn_name)
                // it evaluates as `true`.
                let flag = format!("@briev_begin_{}", self.fun.txn_name);
                if self.fun.txn_name.is_empty() {
                    writeln!(out, "{}{} = add i8 0, 1", indent, v).ok();
                } else {
                    let loaded = self.fun.gen_reg();
                    writeln!(out, "{}{} = load i1, ptr {}", indent, loaded, flag).ok();
                    writeln!(out, "{}{} = zext i1 {} to i8", indent, v, loaded).ok();
                }
                TypedRegister {
                    name: v.to_string(),
                    ty: Type::bool_(),
                }
            }
            Expr::Quoted(bytes) => self.emit_string_literal(out, v, bytes, indent),
            // 2026-08-06 (Phase 7): `#b"..."` is a raw-bytes Data literal —
            // the [len][bytes] constant must carry the EXACT bytes (the lossy
            // UTF-8 string path would turn \x89 into the replacement char).
            Expr::TaggedQuotedLiteral(bytes, prefix) if prefix == "b" => {
                self.emit_byte_literal(out, v, bytes, indent)
            }
            Expr::TaggedQuotedLiteral(bytes, _) => self.emit_string_literal(out, v, bytes, indent),

            // ── Identifier ───────────────────────────────────────────
            Expr::Identifier(name) => self.emit_identifier_load(out, v, name, indent),

            Expr::Call(name, args, analysis_id) => {
                if name.ends_with('#') {
                    let reg = self.emit_intrinsic_call_dispatch(
                        out,
                        v,
                        name,
                        args,
                        crate::backend::llvm::intrinsics::IntrinsicSite {
                            analysis_id: *analysis_id,
                            allocation: None,
                        },
                        indent,
                    );
                    self.fun.invalidate_state_value_cache();
                    reg
                }
                // 2026-08-23 (Phase 5d): ENUM VARIANT CONSTRUCTION — `Ok(x)`
                // boxes { tag: variant index, payload } as an i64 handle.
                // Runs BEFORE user-call resolution so variants can't be
                // shadowed accidentally at the emission layer (the
                // typechecker already lets user fns shadow).
                else if let Some((_enum_name, tag_idx)) = self.enum_variant_ctor(name) {
                    // 2026-10-21 (B0): pass the VARIANT NAME, not the
                    // destination register. The old call passed `v`, so
                    // payload-type lookup always missed (diagnosed by
                    // BRIEV_DIAG_ENUM_TYPE).
                    self.emit_enum_construct(out, name, tag_idx, args, indent)
                } else if self.ctx.struct_types.contains_key(name) {
                    // 2026-07-31 (A5): struct constructor call — `Stack()` /
                    // `Person("Alice", 30)` — emits a struct literal with the
                    // args as positional fields.
                    let fields: Vec<(String, Expr)> = self
                        .ctx
                        .struct_types
                        .get(name)
                        .cloned()
                        .unwrap_or_default()
                        .iter()
                        .enumerate()
                        .map(|(i, (fname, _))| {
                            let value = args.get(i).cloned().unwrap_or_else(|| Expr::Decimal(0));
                            (fname.clone(), value)
                        })
                        .collect();
                    self.emit_struct_literal(out, v, name, &fields, indent)
                } else {
                    self.emit_user_call(out, v, name, args, indent)
                }
            }

            // ── BinaryOp ─────────────────────────────────────────────
            // 2026-10-22: choose the evaluation edge before emitting operands;
            // the existing register-only binary paths remain for eager ops.
            Expr::BinaryOp(BinaryOpKind::And, lhs, rhs) => {
                self.emit_short_circuit(out, (lhs, rhs), false, indent)
            }
            Expr::BinaryOp(BinaryOpKind::Or, lhs, rhs) => {
                self.emit_short_circuit(out, (lhs, rhs), true, indent)
            }
            Expr::BinaryOp(kind, lhs, rhs) => {
                // 2026-07-21: Mod with phi-tracked counter dividend — trunc i64
                // to i32 so LLVM uses imul $magic (1 uop) instead of mul %reg
                // (3 uops, 128-bit) for modulo-by-constant optimization. The
                // counter is bounded by its loop precondition (< 2^31), so the
                // truncation is safe. Non-counter values skip this optimization.
                // Check BEFORE emit_expr so we can inspect the AST (field name).
                if matches!(kind, crate::ast::BinaryOpKind::Mod)
                    && matches!(lhs.as_ref(), Expr::Identifier(name)
                        if self.fun.phi_field_regs.contains_key(name))
                {
                    let l = self.emit_expr(out, lhs, indent);
                    let r = self.emit_expr(out, rhs, indent);
                    let tr_l = self.fun.gen_reg();
                    let tr_r = self.fun.gen_reg();
                    writeln!(out, "{}{} = trunc i64 {} to i32", indent, tr_l, l.name).ok();
                    writeln!(out, "{}{} = trunc i64 {} to i32", indent, tr_r, r.name).ok();
                    let ur = self.fun.gen_reg();
                    writeln!(out, "{}{} = urem i32 {}, {}", indent, ur, tr_l, tr_r).ok();
                    writeln!(out, "{}{} = zext i32 {} to i64", indent, v, ur).ok();
                    TypedRegister {
                        name: v.to_string(),
                        ty: Type::int(),
                    }
                } else {
                    let (l, r) = self.emit_binary_operands_ast(out, lhs, rhs, indent);
                    // 2026-07-21: Convert operands to matching types before emission.
                    // 2026-11-15: share numeric promotion with binary dispatch and
                    // type the zero check from the promoted divisor.
                    let (l, r) = self
                        .adapt_mixed_float_operands(out, indent, &l, &r)
                        .unwrap_or((l, r));
                    // 2026-12-13 (plan float-division-ieee): no float zero-check.
                    // IEEE defines the result (±inf / NaN) and the interpreter
                    // matches; the compare would pin the divisor and block the
                    // algebra. Integer division keeps its handling elsewhere.
                    self.emit_normalized_binary_op(out, (v, indent), kind, (&l, &r))
                }
            }

            // ── UnaryOp ──────────────────────────────────────────────
            Expr::UnaryOp(kind, e) => {
                let operand = self.emit_expr(out, e, indent);
                self.emit_unary_op(out, v, kind, &operand, indent)
            }

            // ── Block ────────────────────────────────────────────────
            Expr::Block(stmts) => {
                let mut last = TypedRegister {
                    name: v.to_string(),
                    ty: Type::void(),
                };
                let n = stmts.len();
                for (i, stmt) in stmts.iter().enumerate() {
                    if self.fun.terminated {
                        break;
                    }
                    // 2026-10-05 (json.bv): a block whose VALUE is used and
                    // whose last statement is a `match` must emit the
                    // EXPRESSION match. Routing it to the void statement-match
                    // (`.smt_*`) returned a dummy register — used as the arm
                    // value it was undefined (`use of undefined value`). Same
                    // rule as the defn-tail fix in emit_definition.
                    if i + 1 == n {
                        if let crate::ast::Statement::Expression(e @ crate::ast::Expr::Match(..)) =
                            stmt
                        {
                            last = self.emit_expr(out, e, indent);
                            continue;
                        }
                    }
                    last = self.emit_statement(out, stmt, indent);
                }
                last
            }

            // ── If ───────────────────────────────────────────────────
            Expr::If(cond, then, else_) => {
                self.fun.invalidate_state_value_cache();
                let cond_reg = self.emit_expr(out, cond, indent);
                let then_l = self.fun.gen_reg();
                let else_l = self.fun.gen_reg();
                let end_l = self.fun.gen_reg();
                let then_lbl = format!("if.then{}", then_l);
                let else_lbl = format!("if.else{}", else_l);
                let end_lbl = format!("if.end{}", end_l);
                writeln!(
                    out,
                    "{}br i1 {}, label %{}, label %{}",
                    indent, cond_reg.name, then_lbl, else_lbl
                )
                .ok();
                writeln!(out, "{}{}:", indent, then_lbl).ok();
                self.fun.invalidate_state_value_cache();
                let then_reg = self.emit_expr(out, then, indent);
                writeln!(out, "{}br label %{}", indent, end_lbl).ok();
                writeln!(out, "{}{}:", indent, else_lbl).ok();
                self.fun.invalidate_state_value_cache();
                let else_reg = match else_ {
                    Some(e) => self.emit_expr(out, e, indent),
                    None => TypedRegister {
                        name: self.fun.gen_reg(),
                        ty: Type::void(),
                    },
                };
                writeln!(out, "{}br label %{}", indent, end_lbl).ok();
                writeln!(out, "{}{}:", indent, end_lbl).ok();
                self.fun.invalidate_state_value_cache();
                TypedRegister {
                    name: v.to_string(),
                    ty: then_reg.ty,
                }
            }

            // ── Tuple ────────────────────────────────────────────────
            Expr::Tuple(exprs) => self.emit_tuple(out, v, &TupleElems::Ast(exprs), indent),

            // ── List literal ─────────────────────────────────────────
            Expr::List(exprs) => {
                // 2026-07-24: Struct array optimization. When ALL elements
                // are struct literals of the same known struct type, emit
                // a contiguous stack array instead of a heap-allocated list.
                // This produces a C-compatible pointer for bridge code.
                if let Some(elem_ty) = self.detect_struct_list(exprs) {
                    return self.emit_struct_array(out, v, exprs, &elem_ty, indent);
                }
                // 2026-08-16 (slice-6 deletion, plan 2026-08-14): a bare
                // `Expr::List` reaching codegen is a COMPILER BUG — every
                // typed list literal constructs through the collection's own
                // ops (construct_local_collection at let-sites and typed call
                // args), and the uncontextualized literal is a typechecker
                // error (mod.rs:1872). The stale `[len][elems]` heap-seq
                // layout is GONE; the tier ops read `[data, cap, len]`, so a
                // heap-seq List would misalign every op read. Fail loudly.
                panic!(
                    "a bare list literal reached codegen without a collection type — \
                     list literals must construct through the collection's ops \
                     (annotate the binding: `let xs: List<Int> = [...]`)"
                );
            }

            // ── Struct literal ─────────────────────────────────────────
            Expr::StructLiteral {
                type_name,
                fields,
                specs: _,
            } => self.emit_struct_literal(out, v, type_name, fields, indent),

            // ── Field access ─────────────────────────────────────────
            Expr::Field(obj, field) => {
                return self.emit_field_expression(out, ExprView::Ast(obj), (v, field), indent);
            }

            // ── Index ────────────────────────────────────────────────
            // 2026-07-14: List/seq indexing uses 2-slot heap protocol.
            // Ptr-typed values are heap-allocated buffers; others use extractelement.
            // 2026-07-17: Raw Ptr buffers (from Malloc#) use index directly.
            // List/tuple heap sequences use idx+1 (slot 0 = length header).
            // Check the original AST expression to decide.
            Expr::Index(obj, index) => {
                let obj_reg = self.emit_expr(out, obj, indent);
                self.emit_index_with_obj(out, v, obj, index, obj_reg, indent)
            }

            // ── Cast ─────────────────────────────────────────────────
            // 2026-07-30: Casting graph resolves protocol→protocol paths.
            // Falls through to LLVM coercion when no graph path exists.
            Expr::Cast(expr, target) => {
                if let Some(reg) =
                    self.emit_numeric_literal_cast(out, ExprView::Ast(expr), target, indent)
                {
                    return reg;
                }
                let src = self.emit_expr(out, expr, indent);
                self.emit_cast_operand(out, v, src, target, indent)
            }

            Expr::IsType(_, _) => {
                writeln!(out, "{}{} = add i8 0, 1", indent, v).ok();
                TypedRegister {
                    name: v.to_string(),
                    ty: Type::bool_(),
                }
            }

            // ── Within ───────────────────────────────────────────────
            Expr::Within(expr, _) => self.emit_expr(out, expr, indent),

            // ── Match ────────────────────────────────────────────────
            Expr::Match(scrutinee, arms) => {
                if arms.is_empty() {
                    return TypedRegister {
                        name: v.to_string(),
                        ty: Type::void(),
                    };
                }
                self.fun.invalidate_state_value_cache();
                let reg = self.emit_match(
                    out,
                    v,
                    MatchScrutinee::Ast(scrutinee),
                    &MatchArms::Ast(arms),
                    indent,
                );
                self.fun.invalidate_state_value_cache();
                reg
            }

            // ── Lambda ───────────────────────────────────────────────
            // 2026-08-14 (stdlib-cleanup): a lambda in expression position
            // (a call ARGUMENT — `iter_map(list, x -> x * 2)`) is a real
            // first-class closure value, NOT an inlined body evaluation. It
            // lowers to a heap env block `[fn_ptr, cap1..capN]` whose address
            // is the value, with the closure body emitted as a
            // `briev_closure_N` function — the same representation a `let`
            // binds (emit_stmt Statement::Let lambda arm). The address flows as
            // an i64 handle like other boxed values; the defn-call path
            // inttoptrs it when the callee's param is `Type::Function` (ptr).
            Expr::Lambda(params, body) => {
                // 2026-11-09 (H5 seam refactor): the AST lambda lowers its
                // body to HIR and shares the value emitter with the HIR arm.
                let hir_body = crate::hir::lower_standalone_expr(body);
                return self.emit_lambda_value(out, indent, params, &hir_body);
            }

            // ── Address-of ────────────────────────────────────────────
            Expr::AddrOf(inner) => {
                self.fun.invalidate_state_value_cache();
                let reg = if let Some(reg) = self.emit_addr_of_expr(out, indent, inner) {
                    reg
                } else if let Expr::Identifier(name) = inner.as_ref() {
                    self.emit_addr_of_identifier(out, indent, name)
                } else {
                    // Non-lvalue operands keep the historical value-handle
                    // fallback. Every supported place (identifier, index,
                    // deref, array) was handled above; this path exists for
                    // foreign/expression forms that already carry an address.
                    let inner_reg = self.emit_expr(out, inner, indent);
                    TypedRegister {
                        name: inner_reg.name,
                        ty: inner_reg.ty,
                    }
                };
                self.fun.invalidate_state_value_cache();
                reg
            }

            // ── Dereference ───────────────────────────────────────────
            Expr::Deref(inner) => self.emit_deref_load(out, v, inner, indent),

            // ── Field access / reflection / method call (2026-07-31) ─
            Expr::Field(recv, name) => {
                return self.emit_field_access(out, None, ExprView::Ast(recv), name, indent);
            }
            Expr::Reflect(recv, target, kind) => {
                return self.emit_reflection(out, v, ExprView::Ast(recv), target, *kind, indent);
            }
            Expr::MethodCall(recv, name, args, _) => {
                // 2026-07-31 (A5): self-bound member emission. Emit the
                // receiver's struct address, bind `self`, bind the params,
                // emit the member body inline, restore the previous binding.
                self.fun.invalidate_state_value_cache();
                let reg = self.emit_method_call(
                    out,
                    v,
                    ExprView::Ast(recv),
                    name,
                    ArgsView::Ast(args),
                    indent,
                );
                self.fun.invalidate_state_value_cache();
                return reg;
            }
            Expr::DerivationBlock(_) | Expr::FormattingAnnotation(_) => {
                writeln!(out, "{}{} = add i64 0, 0", indent, v).ok();
                TypedRegister {
                    name: v.to_string(),
                    ty: Type::void(),
                }
            }
            // 2026-07-19: Plugin-intercept calls must be resolved by Front plugins
            // before codegen. If one reaches here, the plugin system failed.
            Expr::PluginIntercept { .. } => {
                panic!("unresolved plugin-intercept call reached codegen");
            }
            Expr::StructLiteral {
                type_name,
                fields,
                specs: _,
            } => {
                return self.emit_struct_literal(out, v, type_name, fields, indent);
            }
            Expr::Exists(name) => {
                panic!(
                    "compile-time existence check '{}' reached LLVM codegen",
                    name
                )
            }
            Expr::Slice {
                array,
                start,
                end,
                stride,
            } => {
                // 2026-07-26: Evaluate slice bounds for side effects.
                // The narrowing pass converts constant-bounds slices to Vector<T,N>
                // before codegen; this arm handles dynamic slices.
                let array_reg = self.emit_expr(out, array, indent);
                self.emit_slice_with_array(
                    out,
                    v,
                    ExprView::Ast(array),
                    start.as_deref().map(ExprView::Ast),
                    end.as_deref().map(ExprView::Ast),
                    stride.as_deref().map(ExprView::Ast),
                    array_reg,
                    indent,
                )
            }

            // 2026-08-07 (Phase 7): a range is an ITERABLE, consumed only by
            // `foreach` (SPEC §11.4) — the foreach arm lowers the counted
            // loop directly from the Expr::Range node, so this arm is only
            // reached for a range used as a scalar value (a hard error).
            Expr::Range { .. } => {
                panic!("a range expression is only valid as a `foreach` iterable, not as a value")
            }
            // 2026-09-28 (E3): the `[*]` selector is eagerly expanded by
            // electronics analysis; it is never a codegen value.
            Expr::Wildcard => panic!("the `[*]` wildcard selector is not a codegen value"),
            // 2026-08-07 (object instance pools): `spawn Obj(args)` — allocate
            // the next pool row from the __spawn_next_<base> counter, run the
            // Init member at that row, increment the counter, and return the
            // row as the linear handle.
            Expr::Spawn {
                type_name,
                args,
                storage,
            } => {
                self.fun.invalidate_state_value_cache();
                let spawn = SpawnCtx {
                    type_name,
                    storage: *storage,
                    args: &SpawnArgs::Ast(args.as_slice()),
                };
                let reg = self.emit_spawn_value(out, indent, &spawn);
                self.fun.invalidate_state_value_cache();
                return reg;
            }
            Expr::UnitLiteral { value, unit } => {
                // 2026-10-05 (Phase 0.6b): quantity literals lower EXACTLY
                // like Float literals — the SI value through the same
                // bitcast path. `literal_si` applies the suffix scale
                // (`10ms` → 0.01), the same conversion the spec/analysis
                // consumers perform; the old code emitted the raw number.
                // The old `@__briev_f64_to_bits` call was undefined in every
                // runtime (no C symbol) and its typed register lied (a
                // `double` register labeled Float): `let v: Float =
                // 3.3Volt;` produced a float-labeled i64 register that then
                // failed at `__print_float` — the same declared-vs-register
                // class as the int-literal float-init bug (BUGS.md).
                let si = crate::parser::quantity::literal_si(*value, unit);
                let reg = self.fun.gen_reg();
                let h = crate::backend::llvm::float_to_llvm_hex(si);
                writeln!(out, "{indent}{reg} = bitcast i32 {h} to float").ok();
                TypedRegister {
                    name: reg,
                    ty: Type::float(),
                }
            }
        }
    }

    // ── Sub-helpers ──────────────────────────────────────────────────

    /// 2026-08-07 (Phase 7): lower `array[mask]` — a masked select (SPEC
    /// §16.5). The mask is either a compile-time Boolean list (interned as a
    /// `@bmask` constant) or a Bool[N] state field (an i64-slot array in
    /// %State). Two object kinds:
    ///   - a byte buffer (Data/String/Bits) → a new [len][bytes] Data buffer
    ///     via `briev_mask_select` (ptr-typed, like a byte literal);
    ///   - an Int/Bool vector state field (`[N x i64]`) → a new heap List of
    ///     the selected elements via `briev_mask_select64`.
    /// Mask lengths longer than the data truncate (the mask governs), matching
    /// the interpreter. The typechecker has already rejected unsupported
    /// containers, so the object here is a byte buffer or an i64-slot vector.
    /// 2026-08-22 (Phase 6a/6b, DRY): box a `[len, e0, e1, …]` gather/slice
    /// buffer as a tier List handle (`[data, cap, len]`, data = pointer to
    /// slot 1). Consumers (`picked[i]`, `Count#`) read this layout.
    /// 2026-10-09 (T2b, slice/view): a ZERO-COPY VIEW for a CONTIGUOUS slice
    /// `data[a:b]` of a 1-D vector state column. Replaces the copy path
    /// (`briev_slice_range64` = `Alloc# + Copy#` into a fresh `[len][elems]`
    /// buffer). The view's header block is `{ data_ptr, len, len }` — the SAME
    /// shape `box_gather_as_tier_list` produces — but `data_ptr` points
    /// DIRECTLY into the source column at element `lo` (no copy). Downstream
    /// `Index`/foreach consumers read `data_ptr + i` = source element `lo+i`,
    /// so `sub[i]` = `data[lo+i]` (correct) and `Count#` = `len`. The view is
    /// an alias of the source (a mutation of the source is reflected); for a
    /// read-only reduction (the benchmark) it saves the per-iteration copy.
    fn emit_contiguous_slice_view(
        &mut self,
        out: &mut String,
        indent: &str,
        fidx: usize,
        data_ptr: &str,
        vec_ty: &crate::ast::Type,
        lo: &TypedRegister,
        hi: &TypedRegister,
        n: i64,
    ) -> TypedRegister {
        let elem_ty = match vec_ty {
            Type::Vector(inner, _) => (**inner).clone(),
            _ => Type::int(),
        };
        // Clamp lo/hi into [0, n] and hi >= lo (mirrors the runtime gather's
        // coll_min/coll_hi_fix contract). min(x,n) = (x<n ? x : n);
        // max(a,b) = (a>b ? a : b) — icmp+select (valid LLVM IR).
        // 2026-11-28 (RC1): the bounds live at the i64 word here (the clamp
        // names i64) — a target-word Int arg was passed raw (state_column_slice).
        let lo_a = self.adapt_emitted_to_width(out, indent, &lo.name, BOXED_WORD);
        let hi_a = self.adapt_emitted_to_width(out, indent, &hi.name, BOXED_WORD);
        let lo_lt_n = self.fun.gen_reg();
        writeln!(out, "{}{} = icmp slt i64 {}, {}", indent, lo_lt_n, lo_a, n).ok();
        let lo_c = self.fun.gen_reg();
        writeln!(
            out,
            "{}{} = select i1 {}, i64 {}, i64 {}",
            indent, lo_c, lo_lt_n, lo_a, n
        )
        .ok();
        let hi_lt_n = self.fun.gen_reg();
        writeln!(out, "{}{} = icmp slt i64 {}, {}", indent, hi_lt_n, hi_a, n).ok();
        let hi_c = self.fun.gen_reg();
        writeln!(
            out,
            "{}{} = select i1 {}, i64 {}, i64 {}",
            indent, hi_c, hi_lt_n, hi_a, n
        )
        .ok();
        let hi_gt_lo = self.fun.gen_reg();
        writeln!(
            out,
            "{}{} = icmp sgt i64 {}, {}",
            indent, hi_gt_lo, hi_c, lo_c
        )
        .ok();
        let hi_f = self.fun.gen_reg();
        writeln!(
            out,
            "{}{} = select i1 {}, i64 {}, i64 {}",
            indent, hi_f, hi_gt_lo, hi_c, lo_c
        )
        .ok();
        let len = self.fun.gen_reg();
        writeln!(out, "{}{} = sub i64 {}, {}", indent, len, hi_f, lo_c).ok();
        // len == 0 when hi < lo (empty range).
        let hi_ge_lo = self.fun.gen_reg();
        writeln!(
            out,
            "{}{} = icmp sge i64 {}, {}",
            indent, hi_ge_lo, hi_f, lo_c
        )
        .ok();
        let len0 = self.fun.gen_reg();
        writeln!(
            out,
            "{}{} = select i1 {}, i64 {}, i64 0",
            indent, len0, hi_ge_lo, len
        )
        .ok();
        // The view's data pointer = the source column's element base. The
        // state column for a Vector field is `[N x elem]` (element 0 is the
        // base), so GEP by element index `lo_c` lands on source element lo.
        // (Matches the contiguous gather's e0 = slot 1 of [1, e0, …].)
        let agg_ty = self
            .ctx
            .field_types
            .get(fidx)
            .cloned()
            .unwrap_or_else(|| "i64".to_string());
        let base_ptr = self.fun.gen_reg();
        writeln!(
            out,
            "{}{} = getelementptr {}, ptr {}, i32 0, i64 {}",
            indent, base_ptr, agg_ty, data_ptr, lo_c
        )
        .ok();
        // Emit the { base_ptr, len, len } header block (NO copy — zero-copy view).
        let block = self.fun.gen_reg();
        writeln!(out, "{}{} = call ptr @malloc(i64 24)", indent, block).ok();
        let d0 = self.fun.gen_reg();
        writeln!(
            out,
            "{}{} = getelementptr i8, ptr {}, i64 0",
            indent, d0, block
        )
        .ok();
        let base_h = self.fun.gen_reg();
        writeln!(
            out,
            "{}{} = ptrtoint ptr {} to i64",
            indent, base_h, base_ptr
        )
        .ok();
        writeln!(out, "{}  store i64 {}, ptr {}", indent, base_h, d0).ok();
        let d1 = self.fun.gen_reg();
        writeln!(
            out,
            "{}{} = getelementptr i8, ptr {}, i64 8",
            indent, d1, block
        )
        .ok();
        writeln!(out, "{}  store i64 {}, ptr {}", indent, len0, d1).ok();
        let d2 = self.fun.gen_reg();
        writeln!(
            out,
            "{}{} = getelementptr i8, ptr {}, i64 16",
            indent, d2, block
        )
        .ok();
        writeln!(out, "{}  store i64 {}, ptr {}", indent, len0, d2).ok();
        let handle = self.fun.gen_reg();
        let handle = self.boxed_list_handle(out, indent, &block);
        // target (the 24-byte header is i64-slot); recording it lets the
        // consumer's slot-spelling question answer honestly.
        self.fun.record_value_width(&handle, BOXED_WORD);
        TypedRegister {
            name: handle,
            ty: crate::ast::Type::Applied("List".into(), vec![elem_ty]),
        }
    }

    fn box_gather_as_tier_list(
        &mut self,
        out: &mut String,
        indent: &str,
        buf: &str,
        elem_ty: crate::ast::Type,
    ) -> TypedRegister {
        let len_p = self.fun.gen_reg();
        writeln!(out, "{}{} = load i64, ptr {}", indent, len_p, buf).ok();
        let block = self.fun.gen_reg();
        writeln!(out, "{}{} = call ptr @malloc(i64 24)", indent, block).ok();
        let d0 = self.fun.gen_reg();
        writeln!(
            out,
            "{}{} = getelementptr i8, ptr {}, i64 0",
            indent, d0, block
        )
        .ok();
        let e0 = self.fun.gen_reg();
        writeln!(
            out,
            "{}{} = getelementptr i64, ptr {}, i64 1",
            indent, e0, buf
        )
        .ok();
        let data_h = self.fun.gen_reg();
        writeln!(out, "{}{} = ptrtoint ptr {} to i64", indent, data_h, e0).ok();
        writeln!(out, "{}store i64 {}, ptr {}", indent, data_h, d0).ok();
        let d1 = self.fun.gen_reg();
        writeln!(
            out,
            "{}{} = getelementptr i8, ptr {}, i64 8",
            indent, d1, block
        )
        .ok();
        writeln!(out, "{}store i64 {}, ptr {}", indent, len_p, d1).ok();
        let d2 = self.fun.gen_reg();
        writeln!(
            out,
            "{}{} = getelementptr i8, ptr {}, i64 16",
            indent, d2, block
        )
        .ok();
        writeln!(out, "{}store i64 {}, ptr {}", indent, len_p, d2).ok();
        let handle = self.boxed_list_handle(out, indent, &block);
        TypedRegister {
            name: handle,
            ty: Type::Applied("List".into(), vec![elem_ty]),
        }
    }

    /// 2026-11-28 (RC1, rule 17 DRY): the boxed-tier-list HANDLE ABI is an
    /// i64 word on every target (the 24-byte [data, cap, len] header has
    /// i64 slots). One helper for every `ptrtoint ptr block` producer so
    /// each records the i64 honestly — the consumer's slot-spelling question
    /// (a Ptr-View over the handle) then answers from the record instead of
    /// a type-derived guess (state_column_slice/slice_basics).
    fn boxed_list_handle(&mut self, out: &mut String, indent: &str, block: &str) -> String {
        let handle = self.fun.gen_reg();
        writeln!(out, "{}{} = ptrtoint ptr {} to i64", indent, handle, block).ok();
        self.fun.record_value_width(&handle, BOXED_WORD);
        handle
    }

    fn emit_masked_index(
        &mut self,
        out: &mut String,
        op: MaskIndexOperands<'_>,
        indent: &str,
    ) -> TypedRegister {
        // The mask pointer + mask length (shared by both gathers).
        // 2026-08-22 (Phase 6a): a Bool[N] STATE column is [N x i8] — the
        // gather must read i8 masks, so StateField sources select the
        // _i8mask runtime variants (constant masks materialize as [N x i64]
        // globals and keep the original helpers).
        let mut i8_mask = false;
        let (mask_ptr, mask_len) = match op.source {
            MaskSource::Constant(bits) => {
                let bytes: Vec<u8> = bits.iter().map(|b| if *b { 1 } else { 0 }).collect();
                let mi = self
                    .ctx
                    .mask_constants
                    .iter()
                    .position(|m| m == &bytes)
                    .unwrap_or_else(|| {
                        self.ctx.mask_constants.push(bytes.clone());
                        self.ctx.mask_constants.len() - 1
                    });
                let cast = self.fun.gen_reg();
                writeln!(
                    out,
                    "{}{} = bitcast [{} x i64]* @bmask.{} to ptr",
                    indent,
                    cast,
                    bytes.len(),
                    mi
                )
                .ok();
                (cast, bytes.len() as i64)
            }
            MaskSource::StateField(fidx) => {
                // Route on the STORED column type ("[N x i8]"), not a
                // protocol lookup — the storage width is what the gather
                // must match. Protocol membership proved unreliable here
                // (Bool element didn't resolve → silent i64 misread).
                i8_mask = self
                    .ctx
                    .field_types
                    .get(fidx)
                    .map(|ty| ty.contains(" x i8"))
                    .unwrap_or(false);
                let gep = self.emit_state_gep(out, indent, "m", "%state", fidx);
                let n = self
                    .ctx
                    .field_briev_types
                    .get(fidx)
                    .map(|t| self.vector_element_count(t))
                    .unwrap_or(0);
                (gep, n as i64)
            }
        };
        // Byte-buffer object → the byte gather; result is a ptr-typed Data.
        if self.is_string_operand(&op.obj_reg.ty) || self.is_blob_operand(&op.obj_reg.ty) {
            let data_ptr = op.obj_reg.name.clone();
            let r = self.fun.gen_reg();
            writeln!(
                out,
                "{}{} = call ptr @briev_mask_select({}ptr {}, ptr {}, i64 {})",
                indent,
                r,
                if self.ctx.defn_takes_state("briev_mask_select") {
                    "ptr %state, "
                } else {
                    ""
                },
                data_ptr,
                mask_ptr,
                mask_len
            )
            .ok();
            return TypedRegister {
                name: r,
                ty: Type::Custom("Blob".into()),
            };
        }
        if matches!(&op.obj_reg.ty, Type::Bits(_)) {
            // Bits is a raw byte sequence without a [len] header — the byte
            // gather needs the header; inttoptr the i64 handle's bits (the
            // slot holds the buffer pointer for a Bytes-typed field).
            let p = self.fun.gen_reg();
            writeln!(
                out,
                "{}{} = inttoptr i64 {} to ptr",
                indent, p, op.obj_reg.name
            )
            .ok();
            let r = self.fun.gen_reg();
            writeln!(
                out,
                "{}{} = call ptr @briev_mask_select(ptr {}, ptr {}, i64 {})",
                indent, r, p, mask_ptr, mask_len
            )
            .ok();
            return TypedRegister {
                name: r,
                ty: Type::Custom("Blob".into()),
            };
        }
        // Heap coll value (`List<Int>` / any growable `coll obj` — a boxed
        // `[data, cap, len]` tier block, slot 0 = element data ptr, slot 2 =
        // length) → the typed gather over its elements. 2026-08-16 (slice-6
        // deletion): the OLD `[len, e0, e1, …]` heap-seq layout is GONE — a
        // real coll's slot 0 is the data POINTER, not the length, so the old
        // gather (load len at slot 0, GEP slot 1) read a garbage length and
        // segfaulted. The result is a proper tier block: the selected elements
        // buffer from briev_mask_select64 is boxed as `[data, cap, len]`
        // (cap == len — exact-fit selection).
        if self.is_coll_type(&op.obj_reg.ty)
            && matches!(
                self.ctx.coll_storage.get(match &op.obj_reg.ty {
                    Type::Custom(n) | Type::Applied(n, _) => n.as_str(),
                    _ => "",
                }),
                Some(crate::backend::llvm::coll_scaffold::CollStorage::HeapGrowable)
            )
        {
            let list_p = self.fun.gen_reg();
            writeln!(
                out,
                "{}{} = inttoptr i64 {} to ptr",
                indent, list_p, op.obj_reg.name
            )
            .ok();
            // data = *(slot 0) — the element buffer.
            let data = self.fun.gen_reg();
            writeln!(out, "{}{} = load i64, ptr {}", indent, data, list_p).ok();
            // len = *(slot 2).
            let len_p = self.fun.gen_reg();
            writeln!(
                out,
                "{}{} = getelementptr i8, ptr {}, i64 16",
                indent, len_p, list_p
            )
            .ok();
            let len = self.fun.gen_reg();
            writeln!(out, "{}{} = load i64, ptr {}", indent, len, len_p).ok();
            let data_p = self.fun.gen_reg();
            self.inttoptr_word(out, indent, &data_p, &data);
            let buf = self.fun.gen_reg();
            writeln!(
                out,
                "{}{} = call ptr @briev_mask_select64({}ptr {}, i64 {}, ptr {}, i64 {})",
                indent,
                buf,
                if self.ctx.defn_takes_state("briev_mask_select64") {
                    "ptr %state, "
                } else {
                    ""
                },
                data_p,
                len,
                mask_ptr,
                mask_len
            )
            .ok();
            // Box the selection as a tier List block: [data, cap, len].
            let block = self.fun.gen_reg();
            writeln!(out, "{}{} = call ptr @malloc(i64 24)", indent, block).ok();
            let sel_len = self.fun.gen_reg();
            writeln!(out, "{}{} = load i64, ptr {}", indent, sel_len, buf).ok();
            let d0 = self.fun.gen_reg();
            writeln!(
                out,
                "{}{} = getelementptr i8, ptr {}, i64 0",
                indent, d0, block
            )
            .ok();
            let buf_h = self.fun.gen_reg();
            writeln!(out, "{}{} = ptrtoint ptr {} to i64", indent, buf_h, buf).ok();
            writeln!(out, "{}store i64 {}, ptr {}", indent, buf_h, d0).ok();
            let d1 = self.fun.gen_reg();
            writeln!(
                out,
                "{}{} = getelementptr i8, ptr {}, i64 8",
                indent, d1, block
            )
            .ok();
            writeln!(out, "{}store i64 {}, ptr {}", indent, sel_len, d1).ok();
            let d2 = self.fun.gen_reg();
            writeln!(
                out,
                "{}{} = getelementptr i8, ptr {}, i64 16",
                indent, d2, block
            )
            .ok();
            writeln!(out, "{}store i64 {}, ptr {}", indent, sel_len, d2).ok();
            let handle = self.boxed_list_handle(out, indent, &block);
            return TypedRegister {
                name: handle,
                ty: op.obj_reg.ty.clone(),
            };
        }
        // Int/Bool vector state field → the typed gather; result is a heap
        // List handle (ptrtoint'd, like emit_heap_seq).
        let Expr::Identifier(name) = op.obj else {
            unreachable!("vector mask routing only admits state-field objects");
        };
        let fidx = *self.ctx.field_index_map.get(name).unwrap();
        let data_ptr = self.emit_state_gep(out, indent, "f", "%state", fidx);
        let n = self.vector_element_count(&op.obj_reg.ty) as i64;
        // 2026-08-07 (Phase 7): a Float (f32) vector field (`[N x float]`)
        // uses the f32 gather — the selected floats land in the List as i64
        // bit patterns, matching how heap List<Float> slots store floats.
        // Float64 (double) vectors are a hard error (no f64 gather yet).
        let is_f32 = matches!(&op.obj_reg.ty, Type::Vector(inner, _)
            if self.is_protocol_member(inner, "Float")
                && self.ctx.type_universe.as_ref()
                    .and_then(|u| inner.universe_key().and_then(|k| u.get(k)))
                    .map(|rt| rt.max_bits <= 32)
                    .unwrap_or(true));
        if is_f32 {
            let buf = self.fun.gen_reg();
            let f32sym = if i8_mask {
                "briev_mask_select_f32_i8mask"
            } else {
                "briev_mask_select_f32"
            };
            writeln!(
                out,
                "{}{} = call ptr @briev_mask_select_f32{}({}ptr {}, i64 {}, ptr {}, i64 {})",
                indent,
                buf,
                if i8_mask { "_i8mask" } else { "" },
                if self.ctx.defn_takes_state(f32sym) {
                    "ptr %state, "
                } else {
                    ""
                },
                data_ptr,
                n,
                mask_ptr,
                mask_len
            )
            .ok();
            // 2026-08-22 (Phase 6a): box `[len,f0,…]` as a tier block, same
            // as the i64 route below.
            let elem_ty = match &op.obj_reg.ty {
                Type::Vector(inner, _) => (**inner).clone(),
                _ => Type::int(),
            };
            return self.box_gather_as_tier_list(out, indent, &buf, elem_ty);
        }
        // A Float64 (double) vector is NOT an i64-slot array — routing it to
        // briev_mask_select64 would read `[N x double]` as i64s (garbage).
        // No f64 gather exists yet: hard error, no silent wrongness.
        if matches!(&op.obj_reg.ty, Type::Vector(inner, _)
            if self.is_protocol_member(inner, "Float"))
        {
            panic!("mask indexing on Float64 (double) vectors is not yet supported");
        }
        let helper = if i8_mask {
            "@briev_mask_select64_i8mask"
        } else {
            "@briev_mask_select64"
        };
        let gp = if self.ctx.defn_takes_state(&helper[1..]) {
            "ptr %state, "
        } else {
            ""
        };
        let buf = self.fun.gen_reg();
        writeln!(
            out,
            "{}{} = call ptr {}({}ptr {}, i64 {}, ptr {}, i64 {})",
            indent, buf, helper, gp, data_ptr, n, mask_ptr, mask_len
        )
        .ok();
        let elem_ty = match &op.obj_reg.ty {
            Type::Vector(inner, _) => (**inner).clone(),
            _ => Type::int(),
        };
        self.box_gather_as_tier_list(out, indent, &buf, elem_ty)
    }

    /// 2026-08-07 (Phase 7): the bits of a compile-time Boolean mask literal
    /// (`[true, false, …]`), or None if `expr` is not one.
    fn constant_bool_mask(expr: &Expr) -> Option<Vec<bool>> {
        let Expr::List(elems) = expr else {
            return None;
        };
        let mut bits = Vec::with_capacity(elems.len());
        for e in elems {
            match e {
                Expr::Bool(b) => bits.push(*b),
                _ => return None,
            }
        }
        Some(bits)
    }

    /// 2026-08-16 (slice-6 deletion, plan 2026-08-14): a TUPLE literal's heap
    /// allocation. A tuple is a heterogeneous PRODUCT (not an iterable
    /// collection) — it has no op-based replacement, so it keeps the
    /// `[len][elems]` heap layout. The former emit_heap_seq LIST path is
    /// DELETED: typed list literals construct through the collection's ops,
    /// and uncontextualized literals are a typechecker error.

    /// 2026-11-05 (H4 slice D): the AST Index arm tail (everything after the
    /// receiver register exists), extracted verbatim so the HIR native family
    /// shares ONE implementation. The dispatch reads obj/index AST shapes
    /// (mask sources, tier-2 At inlining, state fields, list layouts); only the
    /// receiver register is operand-split. Undo: inline back into
    /// emit_expr_inner's `Expr::Index` arm.

    /// 2026-11-05 (H4 slice D): the AST Slice arm tail (everything after the
    /// array register exists), extracted verbatim so the HIR native family
    /// shares ONE implementation. The dispatch reads array/bounds AST shapes
    /// (String runtime slice, vector narrowing-path notes, dynamic bounds
    /// emission); only the array register is operand-split. Undo: inline back
    /// into emit_expr_inner's `Expr::Slice` arm.
    pub(crate) fn emit_slice_with_array(
        &mut self,
        out: &mut String,
        v: &str,
        array: ExprView<'_>,
        start: Option<ExprView<'_>>,
        end: Option<ExprView<'_>>,
        stride: Option<ExprView<'_>>,
        array_reg: TypedRegister,
        indent: &str,
    ) -> TypedRegister {
        // 2026-08-13 (dynamic String slice): `s[a:b]` on a String was a
        // STUB that returned the whole array — every string.bv function
        // using a dynamic slice (replace, trim, substr, split, ...)
        // silently produced the full string (documented in BUGS.md).
        // The runtime half (briev_str_substr) has always existed; wire
        // it here. Vector slices stay on the narrowing-pass path.
        let arr_is_str = self.is_semantic_string_ident(array.identifier(), &array_reg);
        if arr_is_str {
            let sp = self.string_ptr(out, indent, &array_reg);
            let hw = format!("i{}", self.ctx.int_bits);
            let lo = match start {
                Some(s) => emit_view_expr(self, out, s, indent),
                None => {
                    let z = self.fun.gen_reg();
                    writeln!(out, "{}{} = add {} 0, 0", indent, z, hw).ok();
                    TypedRegister {
                        name: z,
                        ty: Type::int(),
                    }
                }
            };
            let hi = match end {
                Some(e) => emit_view_expr(self, out, e, indent),
                None => {
                    // 2026-11-23 (#160): an absent end is "through the end" —
                    // the string's BYTE length, not 0. This mirrors the
                    // heap-List branch below (hi absent = the length word) and
                    // the canonical door str_len_bytes (lib/std/cast_lanes.bv),
                    // which reads the length from the String header. Folding
                    // to 0 made s[a:] slice to the empty string (BUGS.md #160).
                    let len = self.fun.gen_reg();
                    let st_len = if self.ctx.defn_takes_state("str_len_bytes") {
                        "ptr %state, "
                    } else {
                        ""
                    };
                    // 2026-11-28 (RC2): the call's declared return width is the
                    // defn's ACTUAL ABI (i32 on wasm32), not a hardcoded i64 —
                    // `call i64` over `define i32 @str_len_bytes` mismatched
                    // call signatures AND fed an i64-recorded length into the
                    // substr call's i32 param (str_open_end_slice).
                    let len_ll = self.defn_call_ret_ll("str_len_bytes");
                    writeln!(
                        out,
                        "{}{} = call {} @str_len_bytes({}ptr {})",
                        indent, len, len_ll, st_len, sp
                    )
                    .ok();
                    self.fun.record_value_width(&len, &len_ll);
                    TypedRegister {
                        name: len,
                        ty: Type::int(),
                    }
                }
            };
            let _ = stride;
            let sub = self.fun.gen_reg();
            let lo_name = self.ensure_typed_value(out, indent, &hw, &lo.name, Some(lo.ty));
            let hi_name = self.ensure_typed_value(out, indent, &hw, &hi.name, Some(hi.ty));
            // 2026-09-09 (Family C): state prefix when the symbol is
            // a pure-Briev defn (all defns carry %state).
            let st_sub = if self.ctx.defn_takes_state("briev_str_substr") {
                "ptr %state, "
            } else {
                ""
            };
            writeln!(
                out,
                "{}{} = call ptr @briev_str_substr({}ptr {}, {} {}, {} {})",
                indent, sub, st_sub, sp, hw, lo_name, hw, hi_name
            )
            .ok();
            return TypedRegister {
                name: sub,
                ty: crate::ast::Type::Custom("String".to_string()),
            };
        }
        // 2026-08-22 (spec-conformance plan Phase 6b): VECTOR slices
        // over 1-D state columns lower to a real range gather — the
        // old fallthrough returned the base array, so `data[0:2]`
        // was invalid IR or silently the WHOLE column (offset lost).
        // `data[:]` / `data[...]` are the full-copy case lo=0,hi=N.
        let vec_field: Option<(usize, Type)> = match array.identifier() {
            Some(nm) => self.ctx.field_index_map.get(nm).and_then(|&fidx| {
                self.ctx.field_briev_types.get(fidx).and_then(|t| {
                    if matches!(t, Type::Vector(_, dims) if dims.len() == 1) {
                        Some((fidx, t.clone()))
                    } else {
                        None
                    }
                })
            }),
            None => None,
        };
        // 2026-11-19 (tier-list slice): a slice of a HEAP LIST local/param
        // (`list[a:b]`, `list[a:b:c]`) previously fell through to the silent
        // whole-array return — the 2026-08-22 vector bug class on the tier
        // List layout (found by the F2 fixture campaign, parity: interpreter
        // 4|1|2|9 vs native 10|0|2|2). Tier-list layout is
        // `{data_ptr @ 0, len @ 8, cap @ 16}` (slot 0 is the element-column
        // pointer — the literal builder, append and box_gather all store and
        // read it that way); the gather's `[len][elems]` output boxes
        // identically to the state-column route. Additive: the String and
        // state-Vector paths above are untouched; anything not a List still
        // falls through unchanged.
        let list_is_heap_list = matches!(&array_reg.ty, Type::Applied(n, _)
            if n == "List")
            && self
                .ctx
                .field_index_map
                .get(array.identifier().unwrap_or(""))
                .is_none();
        if list_is_heap_list {
            // 2026-11-24 (BUGS.md wasm32 width class): the expected width for the
            // adaptation is the VALUE's recorded width (a boxed i64 slot load is
            // i64; a target-width handle stays the target word).
            let hw = self.value_width_or_target_width(out, &array_reg.name);
            // block ptr from the handle (List handles are target-width ints).
            let handle = self.ensure_typed_value(
                out,
                indent,
                &hw,
                &array_reg.name,
                Some(array_reg.ty.clone()),
            );
            let block = self.fun.gen_reg();
            writeln!(
                out,
                "{}{} = inttoptr {} {} to ptr",
                indent, block, hw, handle
            )
            .ok();
            // Tier-list layout is {data_ptr @ 0, len @ 8, cap @ 16}: slot 0
            // is the element-column POINTER (the literal builder, append,
            // and box_gather all store/read it that way). n = the length at
            // slot 8; the gather takes the column address as an i64 handle.
            let len_ptr = self.fun.gen_reg();
            writeln!(
                out,
                "{}{} = getelementptr i8, ptr {}, i64 8",
                indent, len_ptr, block
            )
            .ok();
            let n_reg = self.fun.gen_reg();
            writeln!(out, "{}{} = load {}, ptr {}", indent, n_reg, hw, len_ptr).ok();
            let data = self.fun.gen_reg();
            writeln!(
                out,
                "{}{} = getelementptr i8, ptr {}, i64 0",
                indent, data, block
            )
            .ok();
            let data_p = self.fun.gen_reg();
            writeln!(out, "{}{} = load ptr, ptr {}", indent, data_p, data).ok();
            let data_h = self.fun.gen_reg();
            writeln!(out, "{}{} = ptrtoint ptr {} to i64", indent, data_h, data_p).ok();
            let lo = match start {
                Some(sx) => emit_view_expr(self, out, sx, indent),
                None => TypedRegister {
                    name: {
                        let z = self.fun.gen_reg();
                        writeln!(out, "{}{} = add {} 0, 0", indent, z, hw).ok();
                        z
                    },
                    ty: Type::int(),
                },
            };
            let hi = match end {
                Some(ex) => emit_view_expr(self, out, ex, indent),
                None => {
                    // hi absent = "through the end": the length word.
                    TypedRegister {
                        name: n_reg.clone(),
                        ty: Type::int(),
                    }
                }
            };
            let elem_ty = match &array_reg.ty {
                Type::Applied(_, args) => args.first().cloned().unwrap_or_else(Type::int),
                _ => Type::int(),
            };
            let lo_i64 = self.ensure_typed_value(out, indent, "i64", &lo.name, Some(lo.ty.clone()));
            let hi_i64 = self.ensure_typed_value(out, indent, "i64", &hi.name, Some(hi.ty.clone()));
            let n_i64 = self.ensure_typed_value(out, indent, "i64", &n_reg, Some(Type::int()));
            let gathered = if let Some(stride_expr) = stride {
                let st = emit_view_expr(self, out, stride_expr, indent);
                let st_i64 =
                    self.ensure_typed_value(out, indent, "i64", &st.name, Some(st.ty.clone()));
                let buf = self.fun.gen_reg();
                let gp = if self.ctx.defn_takes_state("briev_slice_strided64") {
                    "ptr %state, "
                } else {
                    ""
                };
                writeln!(
                    out,
                    "{}{} = call ptr @briev_slice_strided64({}i64 {}, i64 {}, i64 {}, i64 {}, i64 {})",
                    indent, buf, gp, data_h, n_i64, lo_i64, hi_i64, st_i64
                )
                .ok();
                buf
            } else {
                let buf = self.fun.gen_reg();
                let gp = if self.ctx.defn_takes_state("briev_slice_strided64") {
                    "ptr %state, "
                } else {
                    ""
                };
                writeln!(
                    out,
                    "{}{} = call ptr @briev_slice_strided64({}i64 {}, i64 {}, i64 {}, i64 {}, i64 1)",
                    indent, buf, gp, data_h, n_i64, lo_i64, hi_i64
                )
                .ok();
                buf
            };
            return self.box_gather_as_tier_list(out, indent, &gathered, elem_ty);
        }
        if let Some((fidx, vec_ty)) = vec_field {
            let n = self.vector_element_count(&vec_ty) as i64;
            let data_ptr = self.emit_state_gep(out, indent, "f", "%state", fidx);
            let is_f32 = matches!(&vec_ty, Type::Vector(inner, _)
                        if self.is_protocol_member(inner, "Float")
                            && self.ctx.type_universe.as_ref()
                                .and_then(|u| inner.universe_key().and_then(|k| u.get(k)))
                                .map(|rt| rt.max_bits <= 32)
                                .unwrap_or(true));
            if matches!(&vec_ty, Type::Vector(inner, _)
                        if self.is_protocol_member(inner, "Float") && !is_f32)
            {
                panic!("slicing on Float64 (double) vectors is not yet supported");
            }
            let lo = match start {
                Some(sx) => emit_view_expr(self, out, sx, indent),
                None => TypedRegister {
                    name: {
                        let z = self.fun.gen_reg();
                        writeln!(out, "{}{} = add i64 0, 0", indent, z).ok();
                        z
                    },
                    ty: Type::int(),
                },
            };
            let hi = match end {
                Some(ex) => emit_view_expr(self, out, ex, indent),
                None => TypedRegister {
                    name: {
                        let nn = self.fun.gen_reg();
                        writeln!(out, "{}{} = add i64 {}, 0", indent, nn, n).ok();
                        nn
                    },
                    ty: Type::int(),
                },
            };
            // 2026-10-09 (T2a, slice): STRIDED slice `data[a:b:c]` —
            // unblock the old `panic!` with a strided GATHER. A strided
            // view cannot use the contiguous tier-list layout (element i
            // is NOT at base + i*elem_bytes), so a gather that builds a
            // contiguous `[len][elems]` block with the stride baked in
            // is the correct, additive lowering. The contiguous
            // zero-copy VIEW is T2b (separate).
            if let Some(stride_expr) = stride {
                let helper = if is_f32 {
                    "@briev_slice_strided_f32"
                } else {
                    "@briev_slice_strided64"
                };
                let st = emit_view_expr(self, out, stride_expr, indent);
                // 2026-11-28 (RC1): the helper's Int params are i64 words; a
                // target-word Int arg (i32 record on wasm32) was passed raw
                // (state_column_slice). Record-first adapt per argument.
                let lo_a = self.adapt_emitted_to_width(out, indent, &lo.name, BOXED_WORD);
                let hi_a = self.adapt_emitted_to_width(out, indent, &hi.name, BOXED_WORD);
                let st_a = self.adapt_emitted_to_width(out, indent, &st.name, BOXED_WORD);
                // 2026-09-10 (Family D): state prefix for pure-Briev gathers.
                let gp = if self.ctx.defn_takes_state(&helper[1..]) {
                    "ptr %state, "
                } else {
                    ""
                };
                let buf = self.fun.gen_reg();
                writeln!(
                    out,
                    "{}{} = call ptr {}({}ptr {}, i64 {}, i64 {}, i64 {}, i64 {})",
                    indent, buf, helper, gp, data_ptr, n, lo_a, hi_a, st_a
                )
                .ok();
                let elem_ty = match &vec_ty {
                    Type::Vector(inner, _) => (**inner).clone(),
                    _ => Type::int(),
                };
                return self.box_gather_as_tier_list(out, indent, &buf, elem_ty);
            }
            // 2026-10-09 (T2b, slice/view): the CONTIGUOUS slice is a
            // ZERO-COPY VIEW into the source column (no `Alloc# +
            // Copy#`). `data[a:b]` yields a `{ base, len, len }` header
            // whose `base` points at source element `a`, so `sub[i]` =
            // `data[a+i]` with no per-iteration copy. (The copy path
            // `briev_slice_range64` is retired for the contiguous case;
            // the strided gather stays for `data[a:b:c]`.)
            return self
                .emit_contiguous_slice_view(out, indent, fidx, &data_ptr, &vec_ty, &lo, &hi, n);
        }
        if let Some(s) = start {
            emit_view_expr(self, out, s, indent);
        }
        if let Some(e) = end {
            emit_view_expr(self, out, e, indent);
        }
        if let Some(s) = stride {
            emit_view_expr(self, out, s, indent);
        }
        array_reg
    }

    /// The aggregate image a fixed-array register actually carries.
    ///
    /// A fixed array can arrive as an address (`ptr`) or as a by-value
    /// aggregate (`[N x T]`). Storage and copy sites need the value image, so
    /// load through an address and pass an aggregate through unchanged.
    /// 2026-12-23: shared by local-array binding and transient indexing; undo
    /// when every fixed-array register uniformly carries one representation.
    pub(crate) fn fixed_array_value(
        &mut self,
        out: &mut String,
        indent: &str,
        value: &TypedRegister,
        agg_ty: &str,
    ) -> String {
        self.harvest_emitted_widths(out);
        if self.fun.value_width(&value.name) != Some("ptr") {
            return value.name.clone();
        }
        let image = self.fun.gen_reg();
        writeln!(
            out,
            "{indent}{image} = load {agg_ty}, ptr {}, align 8",
            value.name
        )
        .ok();
        image
    }

    /// Store a fixed-array value image through a destination pointer.
    ///
    /// Returns `false` when `value` is not a fixed-size vector, leaving the
    /// generic field-store path untouched. 2026-12-23: shared by struct-field
    /// stores and array elements that receive another array place; undo with a
    /// uniform fixed-array value representation.
    pub(crate) fn store_fixed_array_value(
        &mut self,
        out: &mut String,
        indent: &str,
        store: FixedArrayStoreValue<'_>,
    ) -> bool {
        let Some(agg_ty) = self.vector_array_llvm_type(store.array_ty) else {
            return false;
        };
        let image = self.fixed_array_value(out, indent, store.value, &agg_ty);
        writeln!(
            out,
            "{indent}store {agg_ty} {image}, ptr {}",
            store.destination
        )
        .ok();
        true
    }

    /// Materialize a fixed-array value into its own stack slot.
    ///
    /// Local arrays are mutable places, so an array-typed binding must own
    /// storage even when its initializer was a by-value call result or an
    /// exposed aggregate address. Copying an address into a fresh slot also
    /// gives Briev's value semantics. Loop bodies defer the allocation through
    /// the existing preheader-flush channel. 2026-12-23: fixes the local-array
    /// part of BUGS.md 2026-11-30, where indexing re-materialized every read
    /// and lost writes. Undo with a uniform address representation for arrays.
    pub(crate) fn materialize_fixed_array_storage(
        &mut self,
        out: &mut String,
        indent: &str,
        value: &TypedRegister,
        array_ty: &Type,
    ) -> String {
        let Some(agg_ty) = self.vector_array_llvm_type(array_ty) else {
            return value.name.clone();
        };
        let slot = self.fun.gen_reg();
        if self.fun.defer_struct_allocas {
            self.fun
                .pending_struct_allocas
                .push(format!("  {slot} = alloca {agg_ty}, align 8"));
        } else {
            writeln!(out, "{indent}{slot} = alloca {agg_ty}, align 8").ok();
        }
        let image = self.fixed_array_value(out, indent, value, &agg_ty);
        writeln!(out, "{indent}store {agg_ty} {image}, ptr {slot}").ok();
        slot
    }

    /// A named local fixed-array binding whose register is already storage.
    ///
    /// 2026-12-23: extracted from `index_base_address` so the indexing path
    /// stays flat and the storage-marker policy lives in one place. Undo with
    /// the unified array-value representation.
    fn bound_array_storage(&mut self, out: &mut String, name: &str) -> Option<String> {
        let slot = self.fun.let_bindings.get(name)?.clone();
        let known_storage = self.fun.let_binding_allocas.contains(&slot)
            || self.fun.native_parameter_slots.contains(&slot)
            || self.fun.param_slots.values().any(|param| param == &slot);
        if known_storage {
            return Some(slot);
        }
        self.harvest_emitted_widths(out);
        (self.fun.value_width(&slot) == Some("ptr")).then_some(slot)
    }

    /// The storage address to GEP through when indexing a fixed-size array.
    ///
    /// A fixed array can arrive as an address (`ptr`) or as a by-value
    /// aggregate (`[N x T]`): locals and array fields normally name storage,
    /// while a by-value defn result (and a local bound to one) carries the
    /// aggregate value. A GEP base must be a pointer, so reuse a known
    /// identifier slot when one exists and otherwise materialize the aggregate
    /// into a stack slot. The emitted representation fact decides which form
    /// arrived, rather than the AST shape alone (Rule 26).
    ///
    /// 2026-12-23: fixes BUGS.md 2026-11-30 (`mk()[0]` emitted a GEP over
    /// `[4 x i64]`). This generalizes the 2026-12-12 identifier-only
    /// substitution, which left every by-value array result invalid. Undo:
    /// make all array values uniformly carry an address, then pass
    /// `obj_reg.name` directly at both callers.
    pub(crate) fn index_base_address(
        &mut self,
        out: &mut String,
        indent: &str,
        obj: &Expr,
        obj_reg: &TypedRegister,
    ) -> String {
        if self.vector_array_llvm_type(&obj_reg.ty).is_none() {
            return obj_reg.name.clone();
        }
        let identifier = match obj {
            Expr::Identifier(name) => Some(name),
            _ => None,
        };
        // A local identifier's binding may already be the backing slot. Use it
        // instead of the aggregate load that the ordinary identifier read
        // emitted, preserving the local's storage identity and avoiding a copy.
        if let Some(name) = identifier
            && let Some(slot) = self.bound_array_storage(out, name)
        {
            return slot;
        }
        self.harvest_emitted_widths(out);
        if self.fun.value_width(&obj_reg.name) == Some("ptr") {
            return obj_reg.name.clone();
        }
        // An aggregate value (a call result, match phi, copy, or row image)
        // cannot be a GEP base. If it is the value of a named local, persist
        // the slot in the binding so later writes and reads address the same
        // storage; a temporary expression gets a transient slot.
        if let Some(name) = identifier
            && matches!(self.fun.let_binding_types.get(name), Some(Type::Vector(..)))
        {
            let slot = self.materialize_fixed_array_storage(out, indent, obj_reg, &obj_reg.ty);
            self.fun.let_bindings.insert(name.clone(), slot.clone());
            self.fun.let_binding_allocas.insert(slot.clone());
            return slot;
        }
        // A temporary aggregate needs a real slot for the duration of this
        // access; the shared helper defers it to the loop preheader when
        // required, so the stack does not grow per iteration.
        self.materialize_fixed_array_storage(out, indent, obj_reg, &obj_reg.ty)
    }

    pub(crate) fn emit_index_with_obj(
        &mut self,
        out: &mut String,
        v: &str,
        obj: &Expr,
        index: &Expr,
        obj_reg: TypedRegister,
        indent: &str,
    ) -> TypedRegister {
        // 2026-08-07 (Phase 7): a Boolean-vector index is a MASK —
        // `data[mask]` selects the bytes at the true positions
        // (SPEC §16.5). Supported sources: a compile-time Boolean
        // list literal or a Bool[N] state field. Checked FIRST — a
        // mask must never dispatch to `op At` (a tier2 List receiver
        // with a mask literal index would otherwise inline At with the
        // mask as a scalar index). A mask list literal (`[true, false]`)
        // is a Bool vector VALUE, not a List collection, and must
        // never reach the list-literal construction path.
        let mask_source = {
            let const_bits = Self::constant_bool_mask(index);
            let field_idx = match index {
                Expr::Identifier(name) => {
                    self.ctx.field_index_map.get(name).copied().filter(|fidx| {
                        matches!(
                            self.ctx.field_briev_types.get(*fidx),
                            Some(t) if matches!(t, Type::Vector(inner, _)
                                if self.is_protocol_member(inner, "Bool"))
                        )
                    })
                }
                _ => None,
            };
            match const_bits {
                Some(bits) => Some(MaskSource::Constant(bits)),
                None => field_idx.map(MaskSource::StateField),
            }
        };
        if let Some(source) = mask_source {
            return self.emit_masked_index(
                out,
                MaskIndexOperands {
                    obj,
                    obj_reg: &obj_reg,
                    source,
                },
                indent,
            );
        }
        // 2026-08-13 (c[i] dispatches op At): a Tier-2 collection
        // (`op Count` + `op At`) index must inline the At member body —
        // the legacy struct/heap-seq paths below read a List value's
        // fields directly (`b[0]` read the `inner` slot, then fed the
        // buffer pointer to briev_char_len → garbage/crash). Same
        // dispatch foreach uses. tier2_op_collection handles identifier
        // receivers; a call-result receiver (`bytes("abc")[0]`) is
        // dispatched by its register's type.
        let recv_is_tier2 = self.tier2_op_collection(obj).is_some() || {
            let base = match &obj_reg.ty {
                Type::Custom(n) | Type::Applied(n, _) => Some(n.clone()),
                _ => None,
            };
            base.map_or(false, |b| {
                self.ctx.obj_members.get(&b).map_or(false, |members| {
                    members
                        .iter()
                        .any(|m| matches!(m, TopLevel::TypeDefOperator(d) if d.name == "At"))
                })
            })
        };
        if recv_is_tier2 {
            // 2026-08-13: inline the At member body. The member's
            // `term inner.data[i]` already unboxes String/Data elements
            // (the Index arm's String-element path inttoprts), so no
            // extra conversion here.
            // 2026-10-12 (SPEC §8.6.1 Option B): record the collection
            // binding so the inner `data[i]` load (a re-entry into this
            // Index arm with `obj = Identifier("data")`) can reconstruct
            // the fat pointer for a tagged `dyn` element — the frontend
            // decision is keyed by the binding, not the buffer field.
            let saved_dyn_coll = self.fun.current_dyn_collection.clone();
            if let crate::ast::Expr::Identifier(name) = obj {
                self.fun.current_dyn_collection = Some(name.clone());
            }
            let out_tmp = self.fun.gen_reg();
            let r = self.emit_method_call(
                out,
                &out_tmp,
                ExprView::Ast(obj),
                "At",
                ArgsView::Ast(&[index.clone()]),
                indent,
            );
            self.fun.current_dyn_collection = saved_dyn_coll;
            return r;
        }
        let idx_reg = self.emit_expr(out, index, indent);
        // 2026-08-10: clone so gep_index can take &mut self while the
        // struct_types borrow for self-array slots is live below.
        let idx_clone = idx_reg.clone();
        // 2026-08-01 (D3): a Ptr-index read returns the POINTEE type
        // (`buckets[h]` on a Ptr<List<...>> → List<...>); a heap List
        // index returns its ELEMENT type (`List<String>[i]` → String).
        // Computed early so the load path can inttoptr string elements.
        let index_elem_ty = match &obj_reg.ty {
            Type::Ptr(inner) | Type::PtrConst(inner) => (**inner).clone(),
            Type::Slice { element, .. } => (**element).clone(),
            Type::Applied(_, args) if !args.is_empty() => args[0].clone(),
            Type::Vector(inner, _) => (**inner).clone(),
            _ => Type::int(),
        };
        // 2026-07-18: SVO List indexing — removed (2026-08-15, coll
        // plan §3.5: feature_svo never enabled; coll indexes via
        // `op At`).
        // 2026-07-31 (A5): obj member `self` ARRAY slot indexing —
        // `data[i]` in a member body. GEP self + slot offset + elem.
        if let Some((self_type, self_ptr)) = self.fun.self_binding.clone() {
            if let Expr::Identifier(sname) = obj {
                // 2026-08-10: clone inner/dims so the struct_types
                // borrow is released before gep_index (which takes
                // &mut self) — the old code held s_ty across the call.
                let slot_ty: Option<(crate::ast::Type, Vec<crate::ast::Dimension>)> = self
                    .ctx
                    .struct_types
                    .get(&self_type)
                    .and_then(|f| f.iter().find(|(n, _)| n == sname))
                    .and_then(|(_, ty)| match ty {
                        Type::Vector(inner, dims) => Some(((**inner).clone(), dims.clone())),
                        _ => None,
                    });
                if let Some((inner, dims)) = slot_ty {
                    if dims.len() >= 1 {
                        let offset = self.lookup_field_offset(&self_type, sname);
                        // 2026-08-07: indexing selects a whole row.
                        // 2026-11-03: derive its stride from the same
                        // storage array used by construction; an obj
                        // element occupies a handle, not its full image.
                        // Retire with unified destination addressing.
                        let array_ty = self
                            .vector_array_llvm_type(&Type::Vector(
                                Box::new(inner.clone()),
                                dims.clone(),
                            ))
                            .unwrap_or_else(|| "i64".into());
                        let gep_idx = self.gep_index(out, indent, &idx_clone);
                        let base = self.fun.gen_reg();
                        writeln!(
                            out,
                            "{indent}{base} = getelementptr i8, ptr {self_ptr}, i64 {offset}"
                        )
                        .ok();
                        let gep = self.fun.gen_reg();
                        writeln!(out, "{indent}{gep} = getelementptr {array_ty}, ptr {base}, i64 0, i64 {gep_idx}").ok();
                        if dims.len() == 1 {
                            return self.emit_array_element_load(out, indent, &gep, &inner);
                        }
                        // A row view — the enclosing index GEPs
                        // into it (the row-view path below).
                        let _ = v;
                        return TypedRegister {
                            name: gep,
                            ty: Type::Vector(Box::new(inner.clone()), dims[1..].to_vec()),
                        };
                    }
                }
            }
        }
        // 2026-07-31 (A4): Array state-field indexing — GEP into
        // %State + scalar load. A runtime index cannot extractvalue
        // from a loaded aggregate; the whole-array load + extract
        // path below is only valid for scalar fields.
        if let Expr::Identifier(name) = obj {
            // 2026-10-01 (A1 name-capture fix): the same member-scope
            // discipline as the Identifier arm — inside a member body,
            // a bare name that is NOT a caller binding must resolve
            // through the RECEIVER (the pooled/self arms above already
            // did), never through the GLOBAL state columns. Without
            // this guard, a caller local named `data` (a global column)
            // mixed the receiver's array TYPE with the caller's slot
            // ADDRESS: `data[len - 1]` in the Stack peek gep'd the
            // caller's scalar slot as an array ("invalid getelementptr
            // indices").
            let member_scoped = self.fun.self_prefix.is_some() || self.fun.self_binding.is_some();
            let caller_scoped = self.fun.let_bindings.contains_key(name);
            let global_field_ok = !member_scoped || caller_scoped;
            if global_field_ok && let Some(&fidx) = self.ctx.field_index_map.get(name) {
                if let Type::Vector(inner, dims) = &obj_reg.ty {
                    let base = self.emit_state_gep(out, indent, "f", "%state", fidx);
                    // 2026-07-31: The GEP source type must be the
                    // %State field's real aggregate type
                    // (field_types[fidx] = "[16 x float]"), not
                    // llvm_type(Vector), which resolves to the
                    // scalar fallback.
                    let agg_ty = self
                        .ctx
                        .field_types
                        .get(fidx)
                        .cloned()
                        .unwrap_or_else(|| "i64".into());
                    if dims.len() == 1 {
                        // 1-dim field → the element.
                        let elem = self.fun.gen_reg();
                        let gep_idx = self.gep_index(out, indent, &idx_clone);
                        writeln!(
                            out,
                            "{}{} = getelementptr {}, ptr {}, i64 0, i64 {}",
                            indent, elem, agg_ty, base, gep_idx
                        )
                        .ok();
                        return self.emit_array_element_load(out, indent, &elem, inner);
                    }
                    // 2026-08-07 (Phase 7): multi-dim field
                    // (`[M x [N x T]]`) — the index selects a ROW: a
                    // ptr into the aggregate typed with the remaining
                    // dims. The enclosing index (or a whole-row use)
                    // GEPs into it.
                    let row = self.fun.gen_reg();
                    let gep_idx = self.gep_index(out, indent, &idx_clone);
                    writeln!(
                        out,
                        "{}{} = getelementptr {}, ptr {}, i64 0, i64 {}",
                        indent, row, agg_ty, base, gep_idx
                    )
                    .ok();
                    let _ = v;
                    return TypedRegister {
                        name: row,
                        ty: Type::Vector(Box::new((**inner).clone()), dims[1..].to_vec()),
                    };
                }
            }
        }
        // 2026-08-07 (Phase 7): a ROW VIEW — the register is a ptr into
        // a multi-dim aggregate (produced by indexing a multi-dim
        // field, typed Vector with the REMAINING dims). GEP into it;
        // the final dim yields the element, further dims yield a
        // sub-row. The field-identifier paths above already handled
        // whole fields; this handles a Vector-typed ROW register.
        if let Type::Vector(inner, dims) = &obj_reg.ty {
            if !dims.is_empty() {
                // 2026-08-23: struct elements require their image address,
                // not the callable pointer ABI. 2026-11-03: array storage
                // and loads now share that rule for every registered
                // inline type; scalar and object handles retain values.
                // Retire this seam with unified destination layouts.
                let agg_ty = self
                    .vector_array_llvm_type(&obj_reg.ty)
                    .unwrap_or_else(|| "i64".to_string());
                // 2026-12-12 (D2): a LOCAL fixed array's operand register
                // holds the loaded aggregate VALUE, and a GEP base must be a
                // pointer. Globals carry their address already, which is why
                // only local arrays emitted invalid IR. Index through the
                // binding slot for locals.
                let base = self.index_base_address(out, indent, obj, &obj_reg);
                let elem = self.fun.gen_reg();
                let gep_idx = self.gep_index(out, indent, &idx_clone);
                writeln!(
                    out,
                    "{}{} = getelementptr {}, ptr {}, i64 0, i64 {}",
                    indent, elem, agg_ty, base, gep_idx
                )
                .ok();
                if dims.len() == 1 {
                    return self.emit_array_element_load(out, indent, &elem, inner);
                }
                let _ = v;
                return TypedRegister {
                    name: elem,
                    ty: Type::Vector(Box::new((**inner).clone()), dims[1..].to_vec()),
                };
            }
        }
        // 2026-12-18 (#300): a collection slot stores the target-width
        // handle (i32 on wasm32), while a StaticStruct VALUE is the boxed
        // i64 word (`llvm_ret_abi_type`). Keep the loaded element on that
        // value representation so a match phi, a return, or a call boundary
        // cannot mix i32 and i64 edges. Obj/collection handles remain at the
        // target word and are unaffected.
        let mut indexed_name = v.to_string();
        // 2026-08-16 (slice-6 deletion): a bare `(1,2)` TUPLE literal
        // receiver still carries the boxed i64 handle type (Type::int)
        // — recognize it by its AST form so the 2-slot heap path still
        // applies (tuples are heap seqs with a length header). A bare
        // `Expr::List` receiver is DEAD: list literals construct
        // through the collection ops, and a bare list reaching codegen
        // is a hard error.
        let is_seq_literal = matches!(obj, Expr::Tuple(_));
        let is_raw_pointer = matches!(
            obj_reg.ty,
            Type::Ptr(_) | Type::PtrConst(_) | Type::Slice { .. }
        );
        if is_raw_pointer
            || matches!(&obj_reg.ty, Type::Applied(n, _) if n == "List")
            || is_seq_literal
        {
            // 2026-10-20 (pointer provenance): raw `Ptr<T>` reads
            // reuse one canonical `ptr` per address SSA value. The
            // fresh-inttoptr-per-access form gave the read and the
            // matching store independent provenance, so LTO could
            // hoist the read across the store. Collection handles keep
            // their own carrier conversion below.
            let ptr = if matches!(obj_reg.ty, Type::Ptr(_) | Type::PtrConst(_)) {
                self.canonical_ptr(out, indent, &obj_reg.name)
            } else if matches!(obj_reg.ty, Type::Slice { .. }) {
                let p = self.fun.gen_reg();
                writeln!(
                    out,
                    "{indent}{p} = extractvalue {} {}, 0",
                    slice_llvm_type(),
                    obj_reg.name
                )
                .ok();
                p
            } else {
                let p = self.fun.gen_reg();
                // 2026-08-11 (wasm32 obj-member fix): the Ptr/List receiver
                // handle is i{int_bits} (i32 on wasm32) — inttoptr at that
                // width, not hardcoded i64. 2026-08-12 (slice 4): a
                // COLLECTION data pointer (`inner.data`, a struct Ptr field)
                // loads/stores at i64 (the boxed-handle ABI), so inttoptr
                // at i64 when the receiver value is i64; a local Ptr handle
                // is i{int_bits}. Match the receiver register's LLVM type.
                //
                // 2026-11-28 (wasm32 width-channel completion): ask the
                // recorded width first — a boxed-handle load is i64 even when
                // the Briev type says List, so the type-derived guess is
                // wrong. The harvest + producer-side record answers it.
                let hw = self.value_width_or_target_width(out, &obj_reg.name);
                writeln!(
                    out,
                    "{}{} = inttoptr {} {} to ptr",
                    indent, p, hw, obj_reg.name
                )
                .ok();
                p
            };
            let offset = self.fun.gen_reg();
            // 2026-07-17: List/tuple types have a length header at
            // slot 0 — elements start at index 1. Raw Ptr buffers
            // (from Malloc#) have no header.
            // 2026-07-18: Check by TYPE, not expression form — non-literal
            // list identifiers also need the +1 offset.
            // 2026-07-21: Only List types have a length header at slot 0.
            // Raw Ptr<T> from Malloc# has no header — offset is the index.
            let is_list_type =
                matches!(&obj_reg.ty, Type::Applied(n, _) if n == "List") || is_seq_literal;
            // 2026-10-27: list slots are target-width handles, not
            // always 64-bit words. On wasm32 append writes i32 slots;
            // reading with an i64 stride skipped every second entry
            // (HTTP request queue corruption).
            let slot_ty = if is_list_type || is_raw_pointer {
                format!("i{}", self.ctx.int_bits)
            } else {
                "i64".to_string()
            };
            // 2026-11-28 (RC1): the SLOT spelling is the record when the
            // receiver carries one — a Ptr<Bit<8>> view over an arena handle
            // stores/loads 8-byte words, so the element slot is i64 even where
            // the target Int is i32 (arena_free_cast's `inttoptr i32 <i64>`).
            self.harvest_emitted_widths(out);
            let slot_ty = self
                .fun
                .value_llvm_ty
                .get(&ptr)
                .filter(|w| w.starts_with('i'))
                .cloned()
                .unwrap_or(slot_ty);
            let gep_idx = self.gep_index(out, indent, &idx_clone);
            if is_list_type {
                writeln!(out, "{}{} = add i64 {}, 1", indent, offset, gep_idx).ok();
            } else {
                writeln!(out, "{}{} = add i64 {}, 0", indent, offset, gep_idx).ok();
            }
            let gep = self.fun.gen_reg();
            // 2026-10-18 (fixture campaign): pointee-aware read —
            // mirrors the write side's scalar-pointee rule
            // (BUGS.md 2026-10-18). A RAW Ptr<T> buffer stores scalar
            // elements at T's native width and stride (the write side
            // GEPs <elem>); the read must GEP the same element type or
            // the strides disagree (Ptr<Float> wrote 4-byte, read
            // 8-byte — the recommender regression). List/seq slots
            // and non-scalar pointees keep the i64-carrier paths
            // below (boxed handles, fat pointers, string boxes).
            let (elem_llvm, scalar_pointee) = match &obj_reg.ty {
                Type::Ptr(inner) | Type::PtrConst(inner) => {
                    // 2026-10-25: a boxed tuple handle lowers to i32 on
                    // wasm32, but the canonical Collection slot is an
                    // 8-byte word. Classifying it as a scalar pointee
                    // made List<(...)> index with a 4-byte stride and
                    // read the padding at index 1 (strict JSON object
                    // lookup). Scalar here means a flat protocol value,
                    // never an aggregate/boxed handle.
                    let scalar = matches!(inner.as_ref(), Type::Bits(_))
                        || (self.ctx.type_universe.as_ref().map_or(false, |u| {
                            crate::type_universe::protocol_category(u, inner).map_or(false, |cat| {
                                matches!(cat.as_str(), "Int" | "UInt" | "Float" | "Bool" | "Char")
                            })
                        }) && !matches!(inner.as_ref(), Type::Tuple(_)));
                    (self.llvm_type(inner), scalar)
                }
                Type::Slice { element, .. } => {
                    let scalar = matches!(element.as_ref(), Type::Bits(_))
                        || (self.ctx.type_universe.as_ref().map_or(false, |u| {
                            crate::type_universe::protocol_category(u, element).map_or(
                                false,
                                |cat| {
                                    matches!(
                                        cat.as_str(),
                                        "Int" | "UInt" | "Float" | "Bool" | "Char"
                                    )
                                },
                            )
                        }) && !matches!(element.as_ref(), Type::Tuple(_)));
                    (self.llvm_type(element), scalar)
                }
                _ => ("i64".to_string(), false),
            };
            let raw_ptr_scalar = is_raw_pointer && !is_list_type && scalar_pointee;
            if raw_ptr_scalar {
                writeln!(
                    out,
                    "{}{} = getelementptr {}, ptr {}, i64 {}",
                    indent, gep, elem_llvm, ptr, offset
                )
                .ok();
                let vol_prefix = if self.fun.volatile_read || self.fun.volatile_raw_ptr_params {
                    "volatile "
                } else {
                    ""
                };
                writeln!(
                    out,
                    "{}{} = load {}{}, ptr {}",
                    indent, v, vol_prefix, elem_llvm, gep
                )
                .ok();
                return TypedRegister {
                    name: v.to_string(),
                    ty: index_elem_ty.clone(),
                };
            }
            writeln!(
                out,
                "{}{} = getelementptr {}, ptr {}, i64 {}",
                indent, gep, slot_ty, ptr, offset
            )
            .ok();
            // 2026-08-01 (E): `vol let` — Ptr-Index reads emit
            // `load volatile` (MMIO register arrays).
            // 2026-08-04 (compiler-in-Briev): a String element is
            // boxed in the i64 list slot — inttoptr it back to a real
            // ptr so consumers (briev_str_eq) see a pointer, matching
            // how string literals are represented.
            if self.is_string_operand(&index_elem_ty) {
                let raw = self.fun.gen_reg();
                writeln!(
                    out,
                    "{}{} = load {}{}, ptr {}",
                    indent,
                    raw,
                    if self.fun.volatile_read {
                        "volatile "
                    } else {
                        ""
                    },
                    slot_ty,
                    gep
                )
                .ok();
                writeln!(out, "{}{} = inttoptr {} {} to ptr", indent, v, slot_ty, raw).ok();
            } else if self.is_protocol_member(&index_elem_ty, "Float") {
                // 2026-08-07 (Phase 7): a Float (f32) element is
                // stored in the i64 list slot as
                // `zext(bitcast float to i32)` — invert it.
                let raw = self.fun.gen_reg();
                writeln!(
                    out,
                    "{}{} = load {}{}, ptr {}",
                    indent,
                    raw,
                    if self.fun.volatile_read {
                        "volatile "
                    } else {
                        ""
                    },
                    slot_ty,
                    gep
                )
                .ok();
                let tr = self.fun.gen_reg();
                if slot_ty == "i64" {
                    writeln!(out, "{}{} = trunc i64 {} to i32", indent, tr, raw).ok();
                } else {
                    writeln!(out, "{}{} = trunc i32 {} to i32", indent, tr, raw).ok();
                }
                writeln!(out, "{}{} = bitcast i32 {} to float", indent, v, tr).ok();
            } else if self.is_protocol_member(&index_elem_ty, "Int") {
                // 2026-08-12 (slice 4, wasm32 maze): an Int element is
                // stored as a boxed i64 handle; on wasm32 the value is
                // in the low i32 — load at the ELEMENT's native width
                // (`llvm_type(Int)` = i32 on wasm32, i64 on x86_64) so
                // the member's term return + consumers match. Loading
                // the full i64 then returning it as i32 produced
                // `%t117 defined with type 'i64' but expected 'i32'`.
                writeln!(
                    out,
                    "{}{} = load {}{}, ptr {}",
                    indent,
                    v,
                    if self.fun.volatile_read {
                        "volatile "
                    } else {
                        ""
                    },
                    self.llvm_type(&index_elem_ty),
                    gep
                )
                .ok();
            } else if self.is_tagged_dyn_element(&index_elem_ty) {
                // 2026-10-12 (SPEC §8.6.1 Option B): the element is a `dyn
                // Trait` and the enclosing collection (recorded at the
                // tier2 `op At` dispatch) is tagged (Switch form). The
                // loaded i64 is a 16-byte TAGGED BOX address `[tag,
                // payload]`; reconstruct the 24-byte fat pointer `[data,
                // tag, table]` the dispatch machinery consumes. An
                // Inline collection (no box) never reaches here — the
                // frontend decision gates it.
                let raw = self.fun.gen_reg();
                writeln!(out, "{}{} = load i64, ptr {}", indent, raw, gep).ok();
                let box_p = self.fun.gen_reg();
                self.inttoptr_word(out, indent, &box_p, &raw);
                let fat_p = self.fun.gen_reg();
                writeln!(out, "{}{} = call ptr @malloc(i64 24)", indent, fat_p).ok();
                // payload = box slot 1 → fat slot 0 (the concrete handle).
                let box_pay = self.fun.gen_reg();
                writeln!(
                    out,
                    "{}{} = getelementptr inbounds [2 x i64], ptr {}, i32 0, i32 1",
                    indent, box_pay, box_p
                )
                .ok();
                let payload_v = self.fun.gen_reg();
                writeln!(out, "{}{} = load i64, ptr {}", indent, payload_v, box_pay).ok();
                let fat_data = self.fun.gen_reg();
                writeln!(
                    out,
                    "{}{} = getelementptr inbounds [3 x i64], ptr {}, i32 0, i32 0",
                    indent, fat_data, fat_p
                )
                .ok();
                writeln!(out, "{}store i64 {}, ptr {}", indent, payload_v, fat_data).ok();
                // tag = box slot 0 → fat slot 1 (the switch discriminant).
                let box_tag = self.fun.gen_reg();
                writeln!(
                    out,
                    "{}{} = getelementptr inbounds [2 x i64], ptr {}, i32 0, i32 0",
                    indent, box_tag, box_p
                )
                .ok();
                let tag_v = self.fun.gen_reg();
                writeln!(out, "{}{} = load i64, ptr {}", indent, tag_v, box_tag).ok();
                let fat_tag = self.fun.gen_reg();
                writeln!(
                    out,
                    "{}{} = getelementptr inbounds [3 x i64], ptr {}, i32 0, i32 1",
                    indent, fat_tag, fat_p
                )
                .ok();
                writeln!(out, "{}store i64 {}, ptr {}", indent, tag_v, fat_tag).ok();
                // table slot 2: the per-trait thunk table for the tag's
                // concrete (the Vtable form loads it by tag; the Switch
                // form inlines the bodies and never reads this slot).
                let trait_name = match &index_elem_ty {
                    Type::Dyn(inner) => match inner.as_ref() {
                        Type::Custom(n) => n.clone(),
                        _ => String::new(),
                    },
                    _ => String::new(),
                };
                let concrete = self.tag_concrete_for_read(&trait_name, &tag_v);
                let thunk_table = format!("@__dyn_{}_{concrete}", trait_name);
                let fat_table = self.fun.gen_reg();
                writeln!(
                    out,
                    "{}{} = getelementptr inbounds [3 x i64], ptr {}, i32 0, i32 2",
                    indent, fat_table, fat_p
                )
                .ok();
                let table_addr = self.fun.gen_reg();
                writeln!(
                    out,
                    "{}{} = ptrtoint ptr {} to i64",
                    indent, table_addr, thunk_table
                )
                .ok();
                writeln!(out, "{}store i64 {}, ptr {}", indent, table_addr, fat_table).ok();
                writeln!(out, "{}{} = ptrtoint ptr {} to i64", indent, v, fat_p).ok();
            } else {
                // List slots carry target-width handles; native i64,
                // wasm32 i32.
                writeln!(
                    out,
                    "{}{} = load {}{}, ptr {}",
                    indent,
                    v,
                    if self.fun.volatile_read {
                        "volatile "
                    } else {
                        ""
                    },
                    slot_ty,
                    gep
                )
                .ok();
                // 2026-11-14 (#96): generic T can retain an i64
                // language carrier while this slot is i32 on wasm.
                // Forward the emitted width to subsequent stores.
                self.fun.record_value_width(v.to_string(), slot_ty.clone());
                if self.llvm_ret_abi_type(&index_elem_ty) == BOXED_WORD && slot_ty != BOXED_WORD {
                    let widened = self.fun.gen_reg();
                    writeln!(
                        out,
                        "{}{} = zext {} {} to {}",
                        indent, widened, slot_ty, v, BOXED_WORD
                    )
                    .ok();
                    self.fun
                        .record_value_width(widened.clone(), BOXED_WORD.to_string());
                    indexed_name = widened;
                }
            }
        } else if self.is_string_operand(&obj_reg.ty) {
            // 2026-10-05 (json.bv): String indexing `s[i]` — the
            // [len: i64][bytes…] layout (B0), byte i at offset 8+i,
            // zero-extended to Int (a String index yields the byte
            // code, matching std/cast_lanes byte_at). Without this a
            // String receiver fell through to `extractelement` on a
            // scalar ptr — invalid IR (`char_at` was unusable).
            let recv_llvm = self.llvm_type(&obj_reg.ty);
            let base = if recv_llvm == "ptr" {
                obj_reg.name.clone()
            } else {
                let p = self.fun.gen_reg();
                writeln!(
                    out,
                    "{}{} = inttoptr {} {} to ptr",
                    indent, p, recv_llvm, obj_reg.name
                )
                .ok();
                p
            };
            let idx_llvm = self.llvm_type(&idx_reg.ty);
            let idx64 = if idx_llvm == "i64" {
                idx_reg.name.clone()
            } else {
                let w = self.fun.gen_reg();
                writeln!(
                    out,
                    "{}{} = sext {} {} to i64",
                    indent, w, idx_llvm, idx_reg.name
                )
                .ok();
                w
            };
            let off = self.fun.gen_reg();
            writeln!(out, "{}{} = add i64 {}, 8", indent, off, idx64).ok();
            let gep = self.fun.gen_reg();
            writeln!(
                out,
                "{}{} = getelementptr i8, ptr {}, i64 {}",
                indent, gep, base, off
            )
            .ok();
            let byte = self.fun.gen_reg();
            writeln!(out, "{}{} = load i8, ptr {}", indent, byte, gep).ok();
            let hw = format!("i{}", self.ctx.int_bits);
            writeln!(out, "{}{} = zext i8 {} to {}", indent, v, byte, hw).ok();
        } else {
            writeln!(
                out,
                "{}{} = extractelement {} {}, {}",
                indent,
                v,
                self.llvm_type(&obj_reg.ty),
                obj_reg.name,
                idx_reg.name
            )
            .ok();
        }
        // 2026-08-04 (compiler-in-Briev): the element type was computed
        // early (index_elem_ty) so the load path could inttoptr string
        // elements.
        let elem_ty = index_elem_ty.clone();
        TypedRegister {
            name: indexed_name,
            ty: elem_ty,
        }
    }

    fn emit_tuple(
        &mut self,
        out: &mut String,
        v: &str,
        elems: &TupleElems<'_>,
        indent: &str,
    ) -> TypedRegister {
        // 2026-08-17 (Phase B reactor fix): a CONSTANT-element tuple literal
        // materialized inside a reactor loop body makes clang -O3 collapse the
        // post-first-statement body (the m2/m3i/m2_letget grid). Deferring the
        // WHOLE materialization (malloc, count header, element stores, ptrtoint)
        // to the loop preheader is the vA working shape — the .ll A/B relocated
        // only the mallocs and still failed; stores must leave the loop too.
        // Dynamic elements (vars, fields, calls) stay inline: their registers
        // are body-defined and cannot dominate a preheader definition.
        let const_elements = match elems {
            TupleElems::Ast(exprs) | TupleElems::Contextual(exprs, _) => {
                exprs.iter().all(is_compile_time_const)
            }
            TupleElems::Hir(items, _) => items.iter().all(is_hir_compile_time_const),
        };
        if self.fun.defer_struct_allocas && const_elements {
            let mut tmp = String::new();
            let value = self.emit_tuple_materialize(&mut tmp, v, elems, indent);
            for line in tmp.lines() {
                self.fun.pending_struct_allocas.push(line.to_string());
            }
            return value;
        }
        self.emit_tuple_materialize(out, v, elems, indent)
    }

    /// Whether the frontend proved this tuple materialization safe for a frame
    /// slot. HIR sites use the per-expression fact; AST-only seams (loop
    /// engine and inlined members) use the conservative owner-wide fact.
    fn tuple_frame_safe(&self, elems: &TupleElems<'_>) -> bool {
        let Some(owner) = self.current_reclamation_owner() else {
            return false;
        };
        match elems {
            TupleElems::Hir(_, expression) => {
                self.ctx.tuple_placements.is_frame_safe(owner, *expression)
            }
            TupleElems::Ast(_) | TupleElems::Contextual(_, _) => {
                self.ctx.tuple_placements.is_owner_frame_safe(owner)
            }
        }
    }

    /// The reclamation owner key without its destination prefix (`defn:foo`
    /// and `txn:foo` both name the source callable `foo`). The frontend's
    /// placement set is keyed by source callable + HIR expression id.
    fn current_reclamation_owner(&self) -> Option<&str> {
        self.fun
            .destination_owner
            .as_deref()
            .map(|owner| owner.split_once(':').map_or(owner, |(_, name)| name))
    }

    /// The shared tuple materialization: allocate a `(2 + count) * 8` image,
    /// store the element count header, store each element at slot i+1, and
    /// return the boxed handle (ptrtoint) in `v`. A frontend-proven
    /// non-escaping tuple uses a frame `alloca`; every other tuple keeps the
    /// heap allocation (rewritten to the region allocator later).
    fn emit_tuple_materialize(
        &mut self,
        out: &mut String,
        v: &str,
        elems: &TupleElems<'_>,
        indent: &str,
    ) -> TypedRegister {
        let frame_safe = self.tuple_frame_safe(elems);
        let count = match elems {
            TupleElems::Ast(exprs) | TupleElems::Contextual(exprs, _) => exprs.len(),
            TupleElems::Hir(items, _) => items.len(),
        };
        let total = if count == 0 { 16 } else { (2 + count) * 8 };
        let mut element_types = Vec::with_capacity(count);
        let raw = self.emit_tuple_image_alloc(out, indent, total, frame_safe);
        let hdr = self.fun.gen_reg();
        writeln!(out, "{}{} = bitcast ptr {} to ptr", indent, hdr, raw).ok();
        writeln!(out, "{}store i64 {}, ptr {}", indent, count as i64, hdr).ok();
        for i in 0..count {
            let e = match elems {
                TupleElems::Ast(exprs) => self.emit_expr(out, &exprs[i], indent),
                TupleElems::Contextual(exprs, types) => {
                    self.emit_contextual_operand(out, &exprs[i], types.get(i), indent)
                }
                TupleElems::Hir(items, _) => self
                    .emit_hir_operand(out, &items[i], indent)
                    .expect("lossless tuple element"),
            };
            // 2026-11-03 (Proof 3 condition 2): a tuple element stored as a
            // handle must not point at the producing callable's stack image,
            // which dies before the (heap) tuple image is read. Own enum
            // elements (no-op for non-enum types). Nested aggregates are
            // owned recursively by their own materializers.
            let e = self.own_enum_value(out, indent, &e);
            element_types.push(e.ty.clone());
            let slot = self.fun.gen_reg();
            writeln!(
                out,
                "{}{} = getelementptr i64, ptr {}, i64 {}",
                indent,
                slot,
                hdr,
                i + 1
            )
            .ok();
            // 2026-08-04 (compiler-in-Briev): list slots are i64 — a String
            // element (a ptr to [len][bytes]) must be ptrtoint'd before the
            // store, or `store i64 <ptr>, ptr` is invalid IR.
            let e64 = self.adapt_to_i64(out, indent, &e);
            writeln!(out, "{}store i64 {}, ptr {}", indent, e64, slot).ok();
        }
        let hw = format!("i{}", self.ctx.int_bits);
        writeln!(out, "{}{} = ptrtoint ptr {} to {}", indent, v, hdr, hw).ok();
        // 2026-08-13 (obj value ABI): the seq value is a BOXED i64 handle
        // (ptrtoint'd above), so its physical register is integer, NOT Ptr. A Ptr
        // type made the defn-call arg coercion (`param i64, reg ptr`) re-ptrtoint
        // the boxed handle, double-boxing the empty-list sentinel passed to a
        // List param. 2026-11-05: retain the semantic tuple element types;
        // llvm_type(Tuple) already derives the target-width integer handle.
        // Retire this distinction only with explicitly typed aggregate handles.
        TypedRegister {
            name: v.to_string(),
            ty: Type::Tuple(element_types),
        }
    }

    fn emit_tuple_image_alloc(
        &mut self,
        out: &mut String,
        indent: &str,
        total: usize,
        frame_safe: bool,
    ) -> String {
        let raw = self.fun.gen_reg();
        if frame_safe {
            // The source proof excludes return/global/incoming escape, opaque
            // calls and foreach-loop creation. Keep the header i64-aligned.
            writeln!(out, "{}{} = alloca i8, i64 {}, align 8", indent, raw, total).ok();
        } else {
            writeln!(out, "{}{} = call ptr @malloc(i64 {})", indent, raw, total).ok();
        }
        raw
    }

    /// 2026-07-25: Emit an integer constant. All intermediate values use i64 —
    /// narrowing is applied at the `ret` instruction.
    fn emit_int(&mut self, out: &mut String, v: &str, imm: i64, indent: &str) -> TypedRegister {
        // 2026-08-10: emit at the TARGET int width (i{int_bits}) — matching
        // llvm_type(Int) and binop_int_type(). The old hardcoded `add i64`
        // produced i64 literals that llvm_type(Int) (i32 on wasm32) and the
        // binary-op emitters treat as i32, so adapt_to_i64 emitted
        // `sext i32 <i64 reg>` — invalid IR. Char literals already used the
        // native width (emit_expr.rs Expr::Char); Int follows the same rule.
        let int_ty = format!("i{}", self.ctx.int_bits);
        writeln!(out, "{}{} = add {} 0, {}", indent, v, int_ty, imm).ok();
        TypedRegister {
            name: v.to_string(),
            ty: Type::int(),
        }
    }

    /// 2026-08-10: Widen an array-index register to i64 for GEP. An index is an
    /// Int value (i{int_bits}, i32 on wasm32) but LLVM GEP indices are i64 —
    /// the old code passed the raw i{int_bits} register, producing
    /// `getelementptr [N x i32], ptr %x, i64 0, i64 <i32 reg>` (invalid). The
    /// extension is a no-op on x86_64 (index already i64). Takes &mut self to
    /// emit; uses ctx.int_bits for the width (indices are always Int scalars),
    /// so no llvm_type lookup that could conflict with a live borrow.
    pub(crate) fn gep_index(
        &mut self,
        out: &mut String,
        indent: &str,
        idx: &TypedRegister,
    ) -> String {
        let width = format!("i{}", self.ctx.int_bits);
        if width == "i64" {
            return idx.name.clone();
        }
        // 2026-11-28 (RC1): the extension must name the operand's RECORDED
        // width, not assume the target word. A boxed i64 slot read (a GEP
        // handle loaded from a state word) arrives with an i64 record on
        // wasm32, and `sext i32 <i64>` was invalid (rehash contains-lane).
        // A record NARROWER than the declared Int is a sext as before; a
        // wider record is a trunc (GEP indices are i64; from i64 record no
        // instruction is needed at all).
        self.harvest_emitted_widths(out);
        let recorded = self.fun.value_llvm_ty.get(&idx.name).cloned();
        if recorded.as_deref() == Some("i64") {
            return idx.name.clone();
        }
        let r = self.fun.gen_reg();
        let from = recorded
            .filter(|w| w.starts_with('i'))
            .unwrap_or(width.clone());
        writeln!(out, "{}{} = sext {} {} to i64", indent, r, from, idx.name).ok();
        r
    }

    /// Emit a string literal as stack-allocated bytes + GEP.
    /// 2026-07-14: Use alloca instead of global constant to avoid placement
    /// issues (globals must be at module level, not inside functions).
    fn emit_string_literal(
        &mut self,
        out: &mut String,
        v: &str,
        bytes: &[u8],
        indent: &str,
    ) -> TypedRegister {
        // 2026-08-01 (B4): the SSO string-literal path was retired (the
        // feature flag is always off under the bits model — a String is a ptr
        // to [len][bytes]). All literals emit via the ptr representation.
        self.emit_legacy_string_literal(out, v, bytes, indent)
    }

    /// 2026-08-06 (Phase 7): emit a raw-bytes Data literal — a `[len][bytes]`
    /// constant with the EXACT bytes (`\xHH` escapes). Distinct from the
    /// string path, which lossily re-encodes bytes as UTF-8 text.
    fn emit_byte_literal(
        &mut self,
        out: &mut String,
        _v: &str,
        bytes: &[u8],
        indent: &str,
    ) -> TypedRegister {
        let si = self
            .ctx
            .byte_constants
            .iter()
            .position(|x| x == bytes)
            .unwrap_or_else(|| {
                self.ctx.byte_constants.push(bytes.to_vec());
                self.ctx.byte_constants.len() - 1
            });
        let g = format!("@bstr.{}", si);
        let str_p = self.fun.gen_reg();
        writeln!(
            out,
            "{}{} = bitcast <{{ i64, [{} x i8] }}>* {} to ptr",
            indent,
            str_p,
            bytes.len(),
            g
        )
        .ok();
        TypedRegister {
            name: str_p,
            ty: Type::Custom("Blob".into()),
        }
    }

    // 2026-07-22: Legacy string literal emission (SSO OFF).
    // Uses global @str.N constants to avoid dangling stack pointers.
    // The old alloca-based approach caused use-after-free when string
    // return values were passed to subsequent function calls.
    fn emit_legacy_string_literal(
        &mut self,
        out: &mut String,
        v: &str,
        bytes: &[u8],
        indent: &str,
    ) -> TypedRegister {
        // 2026-07-22: Emit global constant if not already defined
        let s_str = String::from_utf8_lossy(bytes);
        let si = self
            .ctx
            .string_constants
            .iter()
            .position(|x| x.as_str() == s_str)
            .unwrap_or_else(|| {
                self.ctx.string_constants.push(s_str.to_string());
                self.ctx.string_constants.len() - 1
            });
        let g = format!("@str.{}", si);
        // 2026-07-22: The handle is a pointer to the start of the struct
        // {i64 length, [N x i8] chars}, so that the runtime's briev_str_to_c
        // reads *(int64_t*)handle as the length and data at handle+8 — the
        // [len][bytes] buffer layout. Do NOT add offset — emit_load_length
        // expects the struct pointer.
        // 2026-08-01 (B0): the value register IS the pointer (a Briev String
        // value is a ptr to [len][bytes] in every type-claiming site). The
        // old ptrtoint→i64 boxing here was one arm of the split-brain; the
        // ptr is passed straight to consumers (Print#, frgn calls, state
        // adapt_to_i64 which does the ptrtoint for the i64 slot).
        let str_p = self.fun.gen_reg();
        writeln!(
            out,
            "{}{} = bitcast <{{ i64, [{} x i8] }}>* {} to ptr",
            indent,
            str_p,
            bytes.len() + 1,
            g
        )
        .ok();
        TypedRegister {
            name: str_p,
            ty: Type::string(),
        }
    }

    /// 2026-07-16: P5 — Emit a foreign function call with optional auto-meld.
    /// Derives convention extension from sig.from, checks meld compatibility,
    /// and applies identity conversion (same bit layout, meld-verified type tag).
    /// 2026-07-22: Extended to dispatch via pre-resolved ResolvedFrgn strategies.
    /// The dispatch decision (Inline vs Bridge vs Unsupported) is made during
    /// the main compilation pass, not inside the backend.
    /// Emit a struct literal: allocates stack space for the struct and
    /// stores each field at its offset.
    /// 2026-07-24: Reads StructDef from type universe for layout info.
    /// Falls back to struct_types (from registration pass) when universe unavailable.
    pub(crate) fn emit_struct_literal(
        &mut self,
        out: &mut String,
        _v: &str,
        type_name: &str,
        fields: &[(String, Expr)],
        indent: &str,
    ) -> TypedRegister {
        self.emit_struct_literal_image(out, type_name.into(), fields, indent)
    }

    pub(super) fn emit_struct_literal_image(
        &mut self,
        out: &mut String,
        key: StructImageKey<'_>,
        fields: &[(String, Expr)],
        indent: &str,
    ) -> TypedRegister {
        let const_fields = fields.iter().all(|(_, expr)| is_compile_time_const(expr));
        let type_name = key.layout;
        let alloca_reg = self.open_struct_image(out, indent, key, const_fields);

        self.emit_struct_literal_fields(
            out,
            indent,
            StructImage {
                type_name,
                fields,
                base_ptr: &alloca_reg,
            },
        );

        self.close_struct_image(out, indent, type_name, &alloca_reg)
    }

    /// 2026-11-13 (H5 phase C): HIR-native struct literal. The allocation /
    /// lifetime prologue and the field store tail are shared with the AST
    /// path; only the field-value emission differs (operand recursion instead
    /// of a reconstructed AST leaf).
    pub(super) fn emit_hir_struct_literal(
        &mut self,
        out: &mut String,
        key: StructImageKey<'_>,
        fields: &[(String, crate::hir::expr::HirExpr)],
        indent: &str,
    ) -> TypedRegister {
        let const_fields = fields
            .iter()
            .all(|(_, expr)| is_hir_compile_time_const(expr));
        let type_name = key.layout;
        let alloca_reg = self.open_struct_image(out, indent, key, const_fields);
        for (field_name, field_expr) in fields {
            self.emit_hir_struct_field_store(
                out,
                indent,
                StructSlot {
                    type_name,
                    name: field_name,
                    base_ptr: &alloca_reg,
                },
                field_expr,
            );
        }
        self.close_struct_image(out, indent, type_name, &alloca_reg)
    }

    /// Allocate (or defer) the struct image and return its pointer register.
    /// 2026-08-13 (struct value lifetime): a struct literal must live on the
    /// HEAP, not the stack. The handle (`ptrtoint`) crosses function
    /// boundaries (`term StringBuilder { ... }` from new_builder/append_*),
    /// and a stack alloca's handle dangles once the constructing function
    /// returns — the caller then reads a dead frame (append_str("") returned
    /// a builder whose buffer read garbage). State-slot/field consumers read
    /// the handle in the same function, so heap is a strict superset.
    /// 2026-08-13 (reactor fix, merged with main's heap lifetime): the
    /// allocation (heap malloc per main, so the handle survives function
    /// boundaries) is deferred to the loop PREHEADER when inside a reactor
    /// loop body (flush_pending_struct_allocas) — an allocation in the loop
    /// makes clang -O3 peel the loop and emit a bogus exit assumption (the
    /// node fires once). Elsewhere it stays inline.
    /// 2026-10-27: only constant-field literals may share one preheader
    /// allocation. A dynamic field is re-evaluated per iteration; hoisting
    /// its allocation made every list/collection entry alias the last
    /// iteration's object (`List<Item>` parsed from JSON read the final
    /// title for every element). Dynamic literals allocate per evaluation.
    fn open_struct_image(
        &mut self,
        out: &mut String,
        indent: &str,
        key: StructImageKey<'_>,
        const_fields: bool,
    ) -> String {
        let type_name = key.layout;
        let total_size = self.struct_type_size(type_name);
        let object_out_type = self
            .fun
            .object_out_type
            .as_ref()
            .and_then(|ty| ty.universe_key());
        let object_out = self.fun.object_return_context && object_out_type == Some(type_name);
        // 2026-12-14 (#196): lifetime is proved for the source literal,
        // not its substituted image key. Keep the two separate until the
        // destination plan identifies each construction by value.
        let stack_object = !object_out && self.object_literal_can_stack(key.source);
        let alloca_reg = if object_out {
            self.fun
                .object_out_slot
                .clone()
                .expect("object return context without object_out_slot")
        } else {
            self.fun.gen_reg()
        };
        self.emit_struct_image_alloc(
            out,
            indent,
            &alloca_reg,
            (total_size, object_out, stack_object, const_fields),
        );
        alloca_reg
    }

    /// The image-placement decision, split from `open_struct_image` to keep
    /// both helpers small.
    fn emit_struct_image_alloc(
        &mut self,
        out: &mut String,
        indent: &str,
        alloca_reg: &str,
        plan: (u64, bool, bool, bool),
    ) {
        let (total_size, object_out, stack_object, const_fields) = plan;
        match self.struct_image_placement(object_out, stack_object, const_fields) {
            ImagePlacement::Deferred => self.fun.pending_struct_allocas.push(format!(
                "{}  {} = call ptr @malloc(i64 {})",
                indent, alloca_reg, total_size
            )),
            ImagePlacement::Stack => {
                writeln!(
                    out,
                    "{}  {} = alloca i8, i64 {}",
                    indent, alloca_reg, total_size
                )
                .ok();
            }
            ImagePlacement::Heap => {
                writeln!(
                    out,
                    "{}  {} = call ptr @malloc(i64 {})",
                    indent, alloca_reg, total_size
                )
                .ok();
            }
            ImagePlacement::ObjectOut => {}
        }
    }

    /// Classify where a struct image lives (the caller supplied the image).
    fn struct_image_placement(
        &self,
        object_out: bool,
        stack_object: bool,
        const_fields: bool,
    ) -> ImagePlacement {
        if object_out {
            return ImagePlacement::ObjectOut;
        }
        // 2026-12-01 (#190): a struct returned through a match arm must be
        // heap-allocated — the stack frame image dies when the function
        // returns, so a `ptrtoint` handle to it would be dangling.
        if self.fun.match_arm_return_struct {
            return ImagePlacement::Heap;
        }
        if self.fun.defer_struct_allocas && const_fields {
            return ImagePlacement::Deferred;
        }
        if stack_object {
            ImagePlacement::Stack
        } else {
            ImagePlacement::Heap
        }
    }

    /// Turn a resolved struct image pointer into the value handle.
    fn close_struct_image(
        &mut self,
        out: &mut String,
        indent: &str,
        type_name: &str,
        alloca_reg: &str,
    ) -> TypedRegister {
        let result = self.fun.gen_reg();
        // 2026-11-30 (#177, wasm32): the handle width must match the width the
        // value is consumed at — the %State slot (`push_field_type`), the
        // parameter prologue, and the return ABI. A `struct` (StaticStruct) is a
        // by-value aggregate whose handle is the BOXED WORD (i64) on every
        // target; an `obj` handle is the pointer-width `i{int_bits}`. The old
        // hardcoded `i{int_bits}` was right for an obj but made a struct literal
        // an i32 handle on wasm32 while `ret i64` / the i64 state slot expected
        // i64 (`'%t6' defined with type 'i32' but expected 'i64'`). Deriving the
        // width from the same source as the return ABI keeps them in lockstep;
        // x86_64 (int_bits=64) is unchanged.
        let hw = self.llvm_ret_abi_type(&crate::ast::Type::Custom(type_name.to_string()));
        writeln!(
            out,
            "{}  {} = ptrtoint ptr {} to {}",
            indent, result, alloca_reg, hw
        )
        .ok();
        // 2026-11-13 (aggregate-arg ABI): the literal is handed out as an
        // integer handle while its Briev type is the struct/obj (whose
        // llvm_type is `ptr`). Record the emitted SSA type so an outbound call
        // converts the handle back to ptr instead of forwarding the handle
        // operand where the callee signature declares `ptr` (BUGS.md).
        self.fun.record_value_width(result.clone(), hw.clone());
        // 2026-07-24: Record the alloca pointer so &let_var on a struct-typed
        // binding retrieves the stack address, not the ptrtoint value.
        self.fun
            .struct_literal_allocas
            .insert(result.clone(), alloca_reg.to_string());
        TypedRegister {
            name: result,
            ty: crate::ast::Type::Custom(type_name.to_string()),
        }
    }

    /// Store literal fields into an already-resolved object image.
    fn emit_struct_literal_fields(
        &mut self,
        out: &mut String,
        indent: &str,
        image: StructImage<'_>,
    ) {
        for (field_name, field_expr) in image.fields {
            self.emit_struct_field_store(
                out,
                indent,
                StructField {
                    type_name: image.type_name,
                    name: field_name,
                    expr: field_expr,
                    base_ptr: image.base_ptr,
                },
            );
        }
    }

    fn emit_struct_field_store(&mut self, out: &mut String, indent: &str, field: StructField<'_>) {
        let val = self.emit_struct_field_value(out, indent, &field);
        let slot = StructSlot {
            type_name: field.type_name,
            name: field.name,
            base_ptr: field.base_ptr,
        };
        self.emit_struct_field_store_value(out, indent, slot, &val);
    }

    /// 2026-11-13 (H5 phase C): HIR-native field value + the shared store
    /// tail. Mirrors `emit_struct_field_value` (enum-context swap + one
    /// register) without an AST reconstruction.
    fn emit_hir_struct_field_store(
        &mut self,
        out: &mut String,
        indent: &str,
        slot: StructSlot<'_>,
        expr: &crate::hir::expr::HirExpr,
    ) {
        // 2026-11-23 (#156): the same declared-type contextualisation as the
        // AST path. A HIR list literal in a field position would otherwise
        // take the AST fallback inside `emit_hir_operand` and trip the bare
        // `Expr::List` guard.
        if let Some(ast) = crate::hir::to_ast::expr(expr) {
            let field = StructField {
                type_name: slot.type_name,
                name: slot.name,
                expr: &ast,
                base_ptr: slot.base_ptr,
            };
            if let Some(value) = self.emit_struct_field_list_literal(out, indent, &field) {
                self.emit_struct_field_store_value(out, indent, slot, &value);
                return;
            }
        }
        // 2026-11-01: a field constructor belongs to its declared enum, never
        // an enclosing return's enum (whose tags/capacity may differ).
        let field_enum = self
            .struct_field_type(slot.type_name, slot.name)
            .filter(|ty| self.enum_layout(ty).is_some());
        let saved = std::mem::replace(&mut self.fun.expected_enum_type, field_enum.clone());
        let mut value = self
            .emit_hir_operand(out, expr, indent)
            .expect("lossless struct field value");
        self.fun.expected_enum_type = saved;
        if let Some(ty) = field_enum {
            value.ty = ty;
        }
        self.emit_struct_field_store_value(out, indent, slot, &value);
    }

    /// Shared store tail: own/coerce the value, then GEP + the atomic /
    /// packed / regular field store.
    fn emit_struct_field_store_value(
        &mut self,
        out: &mut String,
        indent: &str,
        slot: StructSlot<'_>,
        value: &TypedRegister,
    ) {
        let val = self.own_enum_value(out, indent, value);
        let offset = self.lookup_field_offset(slot.type_name, slot.name);
        let ptr_reg = self.fun.gen_reg();
        writeln!(
            out,
            "{}  {} = getelementptr i8, ptr {}, i64 {}",
            indent, ptr_reg, slot.base_ptr, offset
        )
        .ok();
        if let Some(ordering) = self.atomic_field_ordering(slot.type_name, slot.name) {
            self.emit_struct_atomic_field(out, indent, &val, &ptr_reg, ordering);
            return;
        }
        if let Some(pf) = self.packed_field(slot.type_name, slot.name) {
            out.push_str(&self.emit_packed_field_store(indent, &ptr_reg, &pf, &val));
            return;
        }
        self.emit_struct_regular_field(out, indent, slot, &val, &ptr_reg);
    }

    fn struct_field_type(&self, type_name: &str, name: &str) -> Option<Type> {
        self.get_struct_fields(type_name)?
            .iter()
            .find(|(field, _)| field == name)
            .map(|(_, ty)| ty.clone())
    }

    fn emit_struct_field_value(
        &mut self,
        out: &mut String,
        indent: &str,
        field: &StructField<'_>,
    ) -> TypedRegister {
        // 2026-11-23 (#156): the field's value belongs to its DECLARED type.
        // A bare list literal in a field position (`Box { xs: [] }`) otherwise
        // reached codegen uncontextualised and tripped the `Expr::List` guard
        // ("a bare list literal reached codegen") — a compile crash for a
        // shape the typechecker admits. Construct it through the collection's
        // own ops, exactly as a `let xs: List<T> = [...]` binding does.
        if let Some(value) = self.emit_struct_field_list_literal(out, indent, field) {
            return value;
        }
        // 2026-11-01: a field constructor belongs to its declared enum, never
        // an enclosing return's enum (whose tags/capacity may differ). Restore
        // the outer context afterward; retire with per-expression type plans.
        let field_enum = self
            .struct_field_type(field.type_name, field.name)
            .filter(|ty| self.enum_layout(ty).is_some());
        let saved = std::mem::replace(&mut self.fun.expected_enum_type, field_enum.clone());
        let register = self.fun.gen_reg();
        let mut value = self.emit_expr_inner(out, &register, field.expr, indent);
        self.fun.expected_enum_type = saved;
        if let Some(ty) = field_enum {
            value.ty = ty;
        }
        value
    }

    /// 2026-11-23 (#156): context a struct field's bare list literal with the
    /// field's DECLARED type, through the same door a typed `let` uses
    /// (`construct_local_collection`). Returns `None` for any other shape, so
    /// every non-list field keeps its existing emission untouched.
    fn emit_struct_field_list_literal(
        &mut self,
        out: &mut String,
        indent: &str,
        field: &StructField<'_>,
    ) -> Option<TypedRegister> {
        if !matches!(field.expr, Expr::List(_)) {
            return None;
        }
        let declared = self.struct_field_type(field.type_name, field.name)?;
        self.construct_local_collection(out, indent, &declared, field.expr)
            .map(|(value, _)| value)
    }

    fn emit_struct_atomic_field(
        &mut self,
        out: &mut String,
        indent: &str,
        val: &TypedRegister,
        ptr_reg: &str,
        ordering: &str,
    ) {
        let alt = if matches!(val.ty, Type::Ptr(_)) {
            format!("i{}", self.ctx.int_bits)
        } else {
            self.llvm_type(&val.ty)
        };
        let asz = types::type_size(&val.ty, self.ctx.type_universe.as_ref()).max(1);
        let store_val = self.ensure_typed_value(out, indent, &alt, &val.name, Some(val.ty.clone()));
        writeln!(
            out,
            "{}  store atomic {} {}, ptr {} {}, align {}",
            indent, alt, store_val, ptr_reg, ordering, asz
        )
        .ok();
    }

    fn emit_struct_regular_field(
        &mut self,
        out: &mut String,
        indent: &str,
        slot: StructSlot<'_>,
        val: &TypedRegister,
        ptr_reg: &str,
    ) {
        if self.is_ptr_field(slot.type_name, slot.name)
            && (val.ty == Type::int() || matches!(val.ty, Type::Ptr(_)))
        {
            let conv = self.fun.gen_reg();
            // 2026-11-28 (RC1): the operand's spelling is its RECORD — a
            // ptr-RECORDED register (an `inttoptr`-produced handle stamped
            // Int by the cast step) is already a pointer: bitcast. The
            // hardcoded i64 re-cast `inttoptr i64 <ptr>` was arena_smoke's
            // struct-literal base field.
            if self.fun.value_llvm_ty.get(&val.name).map(|w| w == "ptr") == Some(true) {
                writeln!(
                    out,
                    "{}  {} = bitcast ptr {} to ptr",
                    indent, conv, val.name
                )
                .ok();
            } else {
                writeln!(
                    out,
                    "{}  {} = inttoptr i64 {} to ptr",
                    indent, conv, val.name
                )
                .ok();
            }
            self.fun.record_value_width(&conv, "ptr");
            writeln!(out, "{}  store ptr {}, ptr {}", indent, conv, ptr_reg).ok();
            return;
        }
        let field_ty = self
            .struct_field_type(slot.type_name, slot.name)
            .unwrap_or_else(|| val.ty.clone());
        let fty = self.llvm_type(&field_ty);
        let field_indent = format!("{indent}  ");
        if matches!(field_ty, Type::Vector(..))
            && self.store_fixed_array_value(
                out,
                &field_indent,
                FixedArrayStoreValue {
                    value: val,
                    array_ty: &field_ty,
                    destination: ptr_reg,
                },
            )
        {
            return;
        }
        let stored = self.coerce_register_value(out, indent, val, &field_ty);
        if self.emit_non_scalar_store(out, indent, (ptr_reg, &field_ty, &fty), &stored) {
            return;
        }
        writeln!(
            out,
            "{}  store {} {}, ptr {}",
            indent, fty, stored.name, ptr_reg
        )
        .ok();
    }

    /// 2027-01-02 (#356): implicit receiver slots and explicit fields share
    /// inline images, but not pointer-slot conventions. Load before storing
    /// for overlap. Fold into destination stores once both use one layout.
    pub(super) fn emit_inline_struct_store(
        &mut self,
        out: &mut String,
        indent: &str,
        target: (&str, &Type),
        value: &TypedRegister,
    ) -> bool {
        let (destination, ty) = target;
        let Some(bytes) = self.inline_struct_bytes(ty) else {
            return false;
        };
        let source = self.pointer_from_handle(out, indent, &value.name);
        let image = self.fun.gen_reg();
        writeln!(
            out,
            "{indent}{image} = load [{bytes} x i8], ptr {source}, align 1"
        )
        .ok();
        writeln!(
            out,
            "{indent}store [{bytes} x i8] {image}, ptr {destination}, align 1"
        )
        .ok();
        true
    }

    /// 2026-11-03: physical pointer slots need pointers, while aggregate slots
    /// contain an image rather than its address carrier. Load the whole image
    /// before storing to preserve overlap. Retire with unified destination stores.
    pub(super) fn emit_non_scalar_store(
        &mut self,
        out: &mut String,
        indent: &str,
        target: (&str, &Type, &str),
        value: &TypedRegister,
    ) -> bool {
        let (destination, ty, layout) = target;
        if self.emit_inline_struct_store(out, indent, (destination, ty), value) {
            return true;
        }
        if layout == "i64" && matches!(ty, Type::Ptr(_) | Type::PtrConst(_)) {
            let stored = self.adapt_to_i64(out, indent, value);
            writeln!(out, "{indent}store i64 {stored}, ptr {destination}").ok();
            return true;
        }
        if layout == "ptr" {
            let handle = self.pointer_handle_of(out, indent, value);
            let pointer = self.pointer_from_handle(out, indent, &handle);
            writeln!(out, "{indent}store ptr {pointer}, ptr {destination}").ok();
            return true;
        }
        if !layout.starts_with('{') && !layout.starts_with("<{") {
            return false;
        }
        let source = self.pointer_from_handle(out, indent, &value.name);
        let image = self.fun.gen_reg();
        writeln!(out, "{indent}{image} = load {layout}, ptr {source}").ok();
        writeln!(out, "{indent}store {layout} {image}, ptr {destination}").ok();
        true
    }

    /// 2026-07-31: `p.name` — load a struct field. The receiver register
    /// holds the struct's address (struct literals emit ptrtoint; state slots
    /// store the same address form). GEP by field offset and load.
    /// 2026-08-23 (bugfix): a struct receiver through a DEREFERENCED pointer
    /// (`(*p).field`, `(*p).member()`) is the pointer's boxed i64 address
    /// itself — the struct must NOT be loaded by value (the old by-value
    /// path emitted `load %Struct`/`load ptr` and fed a ptr into inttoptr;
    /// clang: "defined with type 'ptr' but expected 'i64'", lib/tamer/vm.ll).
    /// Returns the receiver register typed as the POINTEE so obj-key
    /// resolution proceeds unchanged. None for non-deref receivers.
    /// To undo: revert call sites to plain emit_expr_inner emission.
    pub(crate) fn deref_struct_receiver(
        &mut self,
        out: &mut String,
        indent: &str,
        recv: &Expr,
    ) -> Option<TypedRegister> {
        if let Expr::Deref(p) = recv {
            let p_reg = self.emit_expr(out, p, indent);
            let inner = match &p_reg.ty {
                Type::Ptr(inner) => (**inner).clone(),
                other => other.clone(),
            };
            return Some(TypedRegister {
                name: p_reg.name.clone(),
                ty: inner,
            });
        }
        None
    }

    /// 2026-10-08 (stabilise-for-use T1, Phase 5c) / 2026-10-09 (identity-
    /// in-value): the `dyn <Trait>` COERCION — wrap a concrete value's heap
    /// handle into the fat-pointer `{ i64 data, i64 tag, i64 table }` heap
    /// block. `data` is the concrete heap handle (threaded as the Self arg in
    /// member calls); `tag` is the concrete's per-trait index (the identity
    /// that RIDES IN THE VALUE — it survives the `dyn` flowing through a
    /// return/arg/field/phi, which the name-keyed dyn_concrete_of does not);
    /// `table` is the address of `@__dyn_<Trait>_<Concrete>` (the thunk table,
    /// the Vtable fallback). Returns the fat pointer's i64 handle typed as
    /// `dyn <Trait>`.
    pub(crate) fn coerce_to_dyn(
        &mut self,
        out: &mut String,
        v: &str,
        data_handle: &str,
        trait_name: &str,
        concrete: &str,
        tag: i64,
        indent: &str,
    ) -> TypedRegister {
        let thunk_table = format!("@__dyn_{}_{concrete}", trait_name);
        let fat_p = self.fun.gen_reg();
        writeln!(out, "{}{} = call ptr @malloc(i64 24)", indent, fat_p).ok();
        let data_slot = self.fun.gen_reg();
        writeln!(
            out,
            "{}{} = getelementptr inbounds [3 x i64], ptr {}, i32 0, i32 0",
            indent, data_slot, fat_p
        )
        .ok();
        writeln!(
            out,
            "{}  store i64 {}, ptr {}",
            indent, data_handle, data_slot
        )
        .ok();
        // 2026-10-09 (identity-in-value): the TAG slot — the concrete's identity
        // that rides in the value. Slot 1 (data=0, tag=1, table=2).
        let tag_slot = self.fun.gen_reg();
        writeln!(
            out,
            "{}{} = getelementptr inbounds [3 x i64], ptr {}, i32 0, i32 1",
            indent, tag_slot, fat_p
        )
        .ok();
        writeln!(out, "{}  store i64 {tag}, ptr {}", indent, tag_slot).ok();
        let table_slot = self.fun.gen_reg();
        writeln!(
            out,
            "{}{} = getelementptr inbounds [3 x i64], ptr {}, i32 0, i32 2",
            indent, table_slot, fat_p
        )
        .ok();
        let table_addr = self.fun.gen_reg();
        writeln!(
            out,
            "{}{} = ptrtoint ptr {} to i64",
            indent, table_addr, thunk_table
        )
        .ok();
        writeln!(
            out,
            "{}  store i64 {}, ptr {}",
            indent, table_addr, table_slot
        )
        .ok();
        let fat_handle = self.fun.gen_reg();
        writeln!(
            out,
            "{}{} = ptrtoint ptr {} to i64",
            indent, fat_handle, fat_p
        )
        .ok();
        TypedRegister {
            name: fat_handle,
            ty: Type::Dyn(Box::new(Type::Custom(trait_name.to_string()))),
        }
    }

    fn field_receiver(
        &mut self,
        out: &mut String,
        receiver: ExprView<'_>,
        indent: &str,
    ) -> TypedRegister {
        if let Some(value) = self.deref_struct_receiver_view(out, indent, receiver) {
            return value;
        }
        emit_view_expr(self, out, receiver, indent)
    }

    /// 2026-11-13 (H5 phase C): view twin of `deref_struct_receiver` — the HIR
    /// `Deref` node is probed directly, with no AST reconstruction.
    fn deref_struct_receiver_view(
        &mut self,
        out: &mut String,
        indent: &str,
        recv: ExprView<'_>,
    ) -> Option<TypedRegister> {
        let inner = match recv {
            ExprView::Ast(Expr::Deref(p)) => ExprView::Ast(p.as_ref()),
            ExprView::Hir(crate::hir::expr::HirExpr {
                kind: crate::hir::expr::HirExprKind::Deref(p),
                ..
            }) => ExprView::Hir(p.as_ref()),
            _ => return None,
        };
        let p_reg = emit_view_expr(self, out, inner, indent);
        let pointee = match &p_reg.ty {
            Type::Ptr(inner) => (**inner).clone(),
            other => other.clone(),
        };
        Some(TypedRegister {
            name: p_reg.name.clone(),
            ty: pointee,
        })
    }

    /// 2026-11-13 (H5 phase C): the complete field-access dispatch, shared by
    /// the AST and HIR arms. Shape probes read the view; the receiver emits
    /// through the view's own path. Originally `emit_expr_inner`'s
    /// `Expr::Field` arm.
    /// 2026-08-07 (object instance pools): an unpacked obj instance's member
    /// (`b.total`, `b.data`) is a top-level field slot `{recv}.{member}`. A
    /// scalar member loads the slot; an array member returns a PTR to the
    /// slot's array (typed with its Vector), so a following `[i]` indexes it
    /// via the row-view path. Checked BEFORE emitting the receiver — `b` itself
    /// has no slot (it unpacked), so emitting it would produce an undefined
    /// `@b` global.
    fn emit_pooled_field_member(
        &mut self,
        out: &mut String,
        indent: &str,
        recv: ExprView<'_>,
        field: &str,
    ) -> Option<TypedRegister> {
        let recv_name = recv.identifier()?;
        let (base, row_reg) = self.instance_prefix_for(recv_name)?;
        let slot = format!("{}.{}", base, field);
        let &idx = self.ctx.field_index_map.get(&slot)?;
        let (row, row_ty, load_ty) = self.emit_instance_column_row(out, indent, idx, &row_reg);
        if matches!(&row_ty, Type::Vector(_, _)) {
            return Some(TypedRegister {
                name: row,
                ty: row_ty,
            });
        }
        let loaded = self.fun.gen_reg();
        writeln!(out, "{}{} = load {}, ptr {}", indent, loaded, load_ty, row).ok();
        // 2026-11-28 (wasm32 width-channel completion): record the loaded
        // width so the very next consumer sees it — this is the
        // producer-side record that the harvest alone cannot provide.
        if load_ty == "i64" {
            self.fun.record_value_width(&loaded, BOXED_WORD);
        }
        Some(TypedRegister {
            name: loaded,
            ty: row_ty,
        })
    }

    fn emit_field_expression(
        &mut self,
        out: &mut String,
        recv: ExprView<'_>,
        site: (&str, &str),
        indent: &str,
    ) -> TypedRegister {
        let (v, field) = site;
        // 2026-12-09 (W1, plan 2026-12-09-hardware-closure-and-allocation.md):
        // Device field access — `uart.data` emits a volatile load at the
        // derived offset (base + field offset). The receiver is an Identifier
        // whose name matches a device declaration.
        if let ExprView::Ast(Expr::Identifier(dev_name)) = recv {
            if let Some(dev) = self.devices.get(dev_name) {
                if let Some(f) = dev.fields.iter().find(|f| f.name == *field) {
                    let addr = dev.base_address + f.offset as u64;
                    let field_ty = f.ty.clone();
                    let llvm_ty = self.llvm_type(&field_ty);
                    let ptr = self.fun.gen_reg();
                    self.inttoptr_word(out, indent, &ptr, &addr.to_string());
                    writeln!(
                        out,
                        "{}{} = load volatile {}, ptr {}, align 8",
                        indent, v, llvm_ty, ptr
                    )
                    .ok();
                    return TypedRegister {
                        name: v.to_string(),
                        ty: field_ty,
                    };
                }
            }
        }
        if let Some(value) = self.emit_pooled_field_member(out, indent, recv, field) {
            return value;
        }
        // 2026-08-23 (bugfix): `(*p).field` — route the receiver
        // through the pointer handle (deref_struct_receiver); a plain
        // emit_expr would load the struct BY VALUE here.
        let obj_reg = match self.deref_struct_receiver_view(out, indent, recv) {
            Some(r) => r,
            None => emit_view_expr(self, out, recv, indent),
        };
        // 2026-12-18 (#274): Slice is a value aggregate `{ ptr, i64 }`, not a
        // boxed struct image. Project its two words directly.
        if let Type::Slice { element, .. } = &obj_reg.ty {
            match field {
                "len" => {
                    let len = self.fun.gen_reg();
                    writeln!(
                        out,
                        "{}{} = extractvalue {} {}, 1",
                        indent,
                        len,
                        slice_llvm_type(),
                        obj_reg.name
                    )
                    .ok();
                    let want = self.llvm_type(&Type::int());
                    if want != BOXED_WORD {
                        let fit = self.fun.gen_reg();
                        writeln!(
                            out,
                            "{}{} = trunc {BOXED_WORD} {} to {}",
                            indent, fit, len, want
                        )
                        .ok();
                        return TypedRegister {
                            name: fit,
                            ty: Type::int(),
                        };
                    }
                    return TypedRegister {
                        name: len,
                        ty: Type::int(),
                    };
                }
                "data" => {
                    let raw = self.fun.gen_reg();
                    writeln!(
                        out,
                        "{}{} = extractvalue {} {}, 0",
                        indent,
                        raw,
                        slice_llvm_type(),
                        obj_reg.name
                    )
                    .ok();
                    let handle = self.fun.gen_reg();
                    let ptr_word = self.ptr_int_ty();
                    writeln!(
                        out,
                        "{}{} = ptrtoint ptr {} to {}",
                        indent, handle, raw, ptr_word
                    )
                    .ok();
                    self.fun.record_value_width(handle.clone(), ptr_word);
                    return TypedRegister {
                        name: handle,
                        ty: Type::ptr((**element).clone()),
                    };
                }
                _ => {}
            }
        }
        // 2026-08-17 (tuple correctness, plan
        // 2026-08-17-hashmap-storage-tuple-correctness.md): a NUMERIC
        // field name on a TUPLE value is a tuple ELEMENT access
        // (`t.0`/`t.1`). A tuple is a boxed i64 handle to the
        // emit_tuple `[len, e0, e1, …]` heap block; element n lives at
        // `GEP i64 slot (n+1)`. resolve_field_type (typechecker) already
        // resolves numeric names; this emits the read.
        if let Ok(n) = field.parse::<usize>() {
            if let crate::ast::Type::Tuple(ts) = &obj_reg.ty {
                let elem_ty = ts.get(n).cloned().unwrap_or_else(Type::int);
                return self.emit_tuple_element(out, indent, &obj_reg, (n, &elem_ty));
            }
        }
        // 2026-07-14: Layout field access — #fieldname triggers bit-shift/mask
        if field.starts_with('#') {
            return self.emit_layout_field_read(out, v, &obj_reg, field, indent);
        }
        // 2026-07-25: Array field access — GEP into struct for Int[N] fields.
        // Check if the field type is an array (Type::Vector with dimension).
        let field_idx = self.resolve_field_index(&obj_reg.ty, field);
        let field_ty = self.resolve_field_type(&obj_reg.ty, field);
        if let Some(Type::Vector(inner, dims)) = &field_ty {
            if !dims.is_empty() {
                // Emit GEP to get a pointer to the array field.
                // 2026-07-31 (A7): the receiver register holds the
                // struct's ADDRESS (state-slot or struct-literal), so
                // GEP the address + field offset directly — no alloca
                // spill (which treated the address as a struct value).
                // 2026-08-07: MULTI-dim — the field read returns a PTR
                // to the array (typed with the FULL Vector) so a
                // following index (`m.data[i][j]`) GEPs through the
                // row-view path.
                let obj_type = match &obj_reg.ty {
                    Type::Custom(n) => n.clone(),
                    _ => {
                        if let Some(nm) = recv.identifier() {
                            self.ctx
                                .field_index_map
                                .get(nm)
                                .and_then(|i| self.ctx.field_briev_types.get(*i))
                                .and_then(|t| match t {
                                    Type::Custom(n) => Some(n.clone()),
                                    _ => None,
                                })
                        } else {
                            None
                        }
                    }
                    .unwrap_or_else(|| "".to_string()),
                };
                let offset = self.lookup_field_offset(&obj_type, field);
                let base = self.fun.gen_reg();
                // 2026-08-11 (wasm32): obj handles are i{int_bits}.
                let hw = self.value_width_or_target_width(out, &obj_reg.name);
                writeln!(
                    out,
                    "{}{} = inttoptr {} {} to ptr",
                    indent, base, hw, obj_reg.name
                )
                .ok();
                let gep = self.fun.gen_reg();
                writeln!(
                    out,
                    "{}{} = getelementptr i8, ptr {}, i64 {}",
                    indent, gep, base, offset
                )
                .ok();
                let _ = (field_idx, inner);
                return TypedRegister {
                    name: gep,
                    ty: field_ty.clone().unwrap(),
                };
            }
        }
        // Struct field access via extractvalue (numeric index required)
        // 2026-07-31 (A7): replaced by emit_field_access — a struct
        // field's register holds the instance ADDRESS (state-slot or
        // struct-literal), so GEP-by-offset + load is the correct
        // access; extractvalue on an address is invalid IR.
        let _ = (field_idx, field_ty);
        return self.emit_field_access(out, Some(&obj_reg), recv, field, indent);
    }

    fn emit_field_access(
        &mut self,
        out: &mut String,
        evaluated: Option<&TypedRegister>,
        recv: ExprView<'_>,
        name: &str,
        indent: &str,
    ) -> TypedRegister {
        // 2026-08-26 (async Phase D): payload projection off an event wire —
        // `d.amount` where d binds Event<P>. Single choke point for every
        // Field path. The read BLOCKS inside a task segment (unready → the
        // {0,2} blocked aggregate); outside a task it traps (gate with
        //::Ready, SPEC §9.5).
        if let Some(wname) = recv.identifier() {
            let is_wire = self
                .fun
                .let_original_types
                .get(wname)
                .or_else(|| self.fun.let_binding_types.get(wname))
                .map(crate::backend::llvm::emit_stmt::is_event_type)
                .unwrap_or(false);
            if is_wire {
                if let Some(id_reg) = self.fun.let_bindings.get(wname).cloned() {
                    return self.emit_event_payload_read(out, indent, &id_reg, wname, name);
                }
            }
        }
        // 2026-08-12 (Iterable protocol, slice 2 gap 2): a POOLED instance
        // receiver (`c.count` on a top-level `let c: Counter` whose members
        // unpack into `{base}.{member}` columns) must route to the column at
        // row 0 — emitting the receiver as a box handle produces an undefined
        // `@c` global. Mirrors the member-call receiver prefix path.
        if let Some(rname) = recv.identifier() {
            if let Some((base, row_reg)) = self.instance_prefix_for(rname) {
                let slot = format!("{}.{}", base, name);
                if let Some(&idx) = self.ctx.field_index_map.get(&slot) {
                    let (row, row_ty, load_ty) =
                        self.emit_instance_column_row(out, indent, idx, &row_reg);
                    if let Some(value) = self.inline_field_handle(out, indent, &row, &row_ty) {
                        return value;
                    }
                    let loaded = self.fun.gen_reg();
                    writeln!(out, "{}{} = load {}, ptr {}", indent, loaded, load_ty, row).ok();
                    // 2026-11-28 (wasm32 width-channel completion): a column-row
                    // load is a value producer — record its width so the very
                    // next consumer's width question is answered by the
                    // emission itself, not by a type-derived guess.
                    if load_ty == "i64" {
                        self.fun.record_value_width(&loaded, BOXED_WORD);
                    }
                    return TypedRegister {
                        name: loaded,
                        ty: row_ty,
                    };
                }
                // Boxed instance (per-heap block): inttoptr the handle + GEP
                // the member byte offset.
                if let Some(offsets) = self.ctx.boxed_offsets.get(base.as_str()).cloned() {
                    if let Some((off, mty)) = offsets.get(name) {
                        // 2026-10-23 (wasm32 obj-init): a boxed obj handle is
                        // pointer-sized (`i32` on wasm32), and a pointer-typed
                        // member stores a real `ptr` slot. Both were hardcoded
                        // to the native i64 boxed-word ABI here, producing
                        // `inttoptr i64 <i32>` and an 8-byte load from a
                        // 4-byte wasm pointer slot.
                        let hw = self.value_width_or_target_width(out, &row_reg);
                        let ptr = self.fun.gen_reg();
                        writeln!(
                            out,
                            "{}{} = inttoptr {} {} to ptr",
                            indent, ptr, hw, row_reg
                        )
                        .ok();
                        let gep = self.fun.gen_reg();
                        writeln!(
                            out,
                            "{}{} = getelementptr i8, ptr {}, i64 {}",
                            indent, gep, ptr, off
                        )
                        .ok();
                        let mty = mty.clone();
                        let llvm_ty = self.llvm_type(&mty);
                        if let Some(value) = self.inline_field_handle(out, indent, &gep, &mty) {
                            return value;
                        }
                        let loaded = self.fun.gen_reg();
                        writeln!(out, "{}{} = load {}, ptr {}", indent, loaded, llvm_ty, gep).ok();
                        return TypedRegister {
                            name: loaded,
                            ty: mty.clone(),
                        };
                    }
                }
            }
        }
        // 2026-11-05: the dispatcher already evaluated ordinary receivers
        // for tuple/layout routing. Reuse that value so factory calls and
        // nested field projections execute once. Unevaluated entry paths
        // retain the pointer-aware receiver logic from 2026-08-23.
        let recv_reg = if let Some(evaluated) = evaluated {
            evaluated.clone()
        } else {
            self.field_receiver(out, recv, indent)
        };
        let type_name = match self.resolve_obj_key(&recv_reg.ty) {
            Some(n) => n,
            None => panic!(
                "field access '.{}' on non-struct type '{}' reached codegen",
                name, recv_reg.ty
            ),
        };
        let Some(fields) = self.get_struct_fields(&type_name) else {
            panic!(
                "field access '.{}': no struct layout for '{}'",
                name, type_name
            );
        };
        // 2026-11-07: share literal/store layout, including object handles.
        // The authority also preserves 2026-08-13 packed slices and union
        // overlays; a second image-size walk made reads disagree with stores.
        let offset = self.lookup_field_offset(&type_name, name);
        let mut field_ty: Option<Type> = None;
        for (fname, fty) in fields {
            if fname == name {
                field_ty = Some(fty.clone());
                break;
            }
        }
        let field_ty = field_ty.unwrap_or_else(|| {
            panic!(
                "field access '.{}': no field '{}' on '{}'",
                name, name, type_name
            )
        });
        let ptr = self.fun.gen_reg();
        let recv_llvm = self.llvm_type(&recv_reg.ty);
        let recv_hw = match recv_llvm.as_str() {
            "i8" | "i16" | "i32" | "i64" => recv_llvm.clone(),
            _ => "i64".to_string(),
        };
        // 2026-11-28 (RC1): the receiver's spelling is its RECORD — an
        // applied-type handle carrying an i64 arena/view word spelled i32 and
        // the deref emitted `inttoptr i32 <i64>` (state_column_slice,
        // slice_basics).
        self.harvest_emitted_widths(out);
        let recv_hw = self
            .fun
            .value_llvm_ty
            .get(&recv_reg.name)
            .filter(|w| w.starts_with('i') || w.as_str() == "ptr")
            .cloned()
            .unwrap_or(recv_hw);
        if recv_hw == "ptr" {
            writeln!(
                out,
                "{}  {} = bitcast ptr {} to ptr",
                indent, ptr, recv_reg.name
            )
            .ok();
        } else {
            writeln!(
                out,
                "{}  {} = inttoptr {} {} to ptr",
                indent, ptr, recv_hw, recv_reg.name
            )
            .ok();
        }
        let gep = self.fun.gen_reg();
        writeln!(
            out,
            "{}  {} = getelementptr i8, ptr {}, i64 {}",
            indent, gep, ptr, offset
        )
        .ok();
        // 2026-08-13 (Phase 5): an `atomic` field reads with an atomic load
        // (SPEC §8.2). Tried before the packed path — a whole-byte packed
        // atomic field is an atomic load of the field's LLVM type.
        if let Some(ordering) = self.atomic_field_ordering(&type_name, name) {
            let lt = if matches!(field_ty, Type::Ptr(_)) {
                format!("i{}", self.ctx.int_bits)
            } else {
                self.llvm_type(&field_ty)
            };
            let sz = types::type_size(&field_ty, self.ctx.type_universe.as_ref()).max(1);
            let val = self.fun.gen_reg();
            writeln!(
                out,
                "{}  {} = load atomic {}, ptr {} {}, align {}",
                indent, val, lt, gep, ordering, sz
            )
            .ok();
            return TypedRegister {
                name: val,
                ty: field_ty.clone(),
            };
        }
        // 2026-08-13 (pack): a packed field reads its bit-slice out of the
        // byte image (whole-byte fields = the same plain aligned load). The
        // register is typed `Bits(bits)` — its true width — so `as Int`
        // truncates/extends correctly downstream.
        if let Some(pf) = self.packed_field(&type_name, name) {
            let val = self.emit_packed_field_load(out, indent, &gep, &pf);
            return TypedRegister {
                name: val,
                ty: Type::Bits(pf.bits),
            };
        }
        // 2026-10-23 (generic collections): a Ptr-typed member is a real
        // `ptr` slot. Load it as ptr, then return the target-width integer
        // handle the rest of the collection/index machinery consumes.
        let llvm_ty = self.llvm_type(&field_ty);
        if matches!(field_ty, Type::Ptr(_)) {
            let raw = self.fun.gen_reg();
            writeln!(out, "{}  {} = load ptr, ptr {}", indent, raw, gep).ok();
            let hw = format!("i{}", self.ctx.int_bits);
            let handle = self.fun.gen_reg();
            writeln!(
                out,
                "{}  {} = ptrtoint ptr {} to {}",
                indent, handle, raw, hw
            )
            .ok();
            return TypedRegister {
                name: handle,
                ty: field_ty,
            };
        }
        // 2026-08-23 (bugfix): an ARRAY/vector field returns a POINTER to its
        // storage (row view) — loading `[4096 x i64]` by value is invalid in
        // this register model, and a following `data[i]` must GEP into the
        // storage (same contract as the instance-column path above).
        if let Type::Vector(..) = &field_ty {
            return TypedRegister {
                name: gep,
                ty: field_ty.clone(),
            };
        }
        if let Some(value) = self.inline_field_handle(out, indent, &gep, &field_ty) {
            return value;
        }
        let val = self.fun.gen_reg();
        writeln!(out, "{}  {} = load {}, ptr {}", indent, val, llvm_ty, gep).ok();
        TypedRegister {
            name: val,
            ty: field_ty,
        }
    }

    fn emit_array_element_load(
        &mut self,
        out: &mut String,
        indent: &str,
        address: &str,
        ty: &Type,
    ) -> TypedRegister {
        if let Some(value) = self.inline_field_handle(out, indent, address, ty) {
            return value;
        }
        let layout = self.array_element_llvm_type(ty);
        let loaded = self.fun.gen_reg();
        writeln!(out, "{indent}{loaded} = load {layout}, ptr {address}").ok();
        if matches!(ty, Type::Ptr(_) | Type::PtrConst(_)) && self.ctx.int_bits != 64 {
            let handle = self.fun.gen_reg();
            let opcode = if self.ctx.int_bits < 64 {
                "trunc"
            } else {
                "zext"
            };
            writeln!(
                out,
                "{indent}{handle} = {opcode} i64 {loaded} to i{}",
                self.ctx.int_bits
            )
            .ok();
            return TypedRegister {
                name: handle,
                ty: ty.clone(),
            };
        }
        TypedRegister {
            name: loaded,
            ty: ty.clone(),
        }
    }

    /// 2026-11-03: inline aggregate fields retain their storage identity for
    /// nested projection and member writes. Loading an aggregate SSA value
    /// violated the address-carrier ABI. Retire with unified destination lanes.
    fn inline_field_handle(
        &mut self,
        out: &mut String,
        indent: &str,
        address: &str,
        ty: &Type,
    ) -> Option<TypedRegister> {
        let layout = self.llvm_type(ty);
        if self.inline_struct_bytes(ty).is_none()
            && !layout.starts_with('{')
            && !layout.starts_with("<{")
        {
            return None;
        }
        let handle = self.fun.gen_reg();
        // 2026-12-07 (wasm32 re-baseline): emit the handle at the TARGET word
        // (`i{int_bits}` — i32 on wasm32) and record THAT width. A boxed i64
        // handle over a struct-typed register made the call site inttoptr it
        // where the callee declared `ptr` — but on a 32-bit target the word
        // IS the pointer width, so the handle lives at the word. `close_struct_image`
        // records the boxed word (i64) for a literal because the STATE slot and
        // the return ABI are the boxed word; a field PROJECTION has no such slot
        // or return seam in this body, so its word-width handle is what the
        // next consumer (the call argument adapter) sees and converts from.
        // Record-first (Golden Rule 26): the emitted width is the fact.
        writeln!(
            out,
            "{indent}{handle} = ptrtoint ptr {address} to i{}",
            self.ctx.int_bits
        )
        .ok();
        self.fun
            .record_value_width(&handle, format!("i{}", self.ctx.int_bits));
        Some(TypedRegister {
            name: handle,
            ty: ty.clone(),
        })
    }

    /// 2026-07-31: `x::Meta` (runtime) / `x::Meta` (compile-time).
    /// Compile-time targets emit constants (foldable); `Ptr` reuses the
    /// address-of path; `Len` emits a constant for fixed-size vectors and a
    /// clear error for dynamic receivers (Phase-1b boundary).
    /// 2026-07-31 (A5): `recv.name(args)` — inline the obj member body with
    /// `self` bound to the receiver instance's storage.
    /// 2026-08-07 (object instance pools): resolve an instance receiver's
    /// (base, pool row) — a static instance name (`b` → ("Box", "0")) or a
    /// spawned handle local (`h` → ("Counter", <row reg>)).
    pub(crate) fn instance_prefix_for(&self, name: &str) -> Option<(String, String)> {
        // 2026-09-24 (name shadowing): a LOCAL binding (defn/txn param or
        // let register) shadows a top-level pooled instance of the same name
        // — resolve the local FIRST; only a name with NO local register falls
        // through to the global pooled columns. The old global-first order
        // made `defn f(m: Int)` in a program with `let m: HashMap = N`
        // resolve `m` to the pooled columns: the call boundary boxed the
        // global instead of passing the parameter, and the state-column
        // loads landed inside a stateless body (hash_ops_idio/float_fmt
        // frac_all_digits — BUGS.md 2026-09-24).
        if let Some(reg) = self.get_local(name) {
            let base = self.fun.let_binding_types.get(name).and_then(|t| match t {
                Type::Custom(b)
                    if self.ctx.obj_members.contains_key(b)
                        || self.ctx.obj_port_wiring.contains_key(b) =>
                {
                    // 2026-08-15 (coll plan): a GROWABLE `coll obj` (`Ptr<T>`
                    // sequence) is a BOXED heap handle — never a pooled instance.
                    // Its members are the scaffolded op surface, resolved through
                    // the boxed self, not unpacked top-level columns. A FIXED
                    // `T[N]` coll may pool (the Stack shape), and the packed
                    // `T[N]` coll struct may pool too. This mirrors the
                    // List-vs-Stack split (mod.rs build_field_index).
                    if matches!(
                        self.ctx.coll_storage.get(b),
                        Some(crate::backend::llvm::coll_scaffold::CollStorage::HeapGrowable)
                    ) {
                        return None;
                    }
                    // 2026-08-16 (Phase 3a): a pool-classifiable base is only a
                    // POOLED instance when it actually unpacked into top-level
                    // `{base}.{member}` columns. A LOCAL `let f: Fixed = [..]`
                    // constructs a BOXED handle (construct_local_fixed_collection
                    // mallocs + ptrtoint); treating it as a pooled row makes the
                    // member body resolve `data` against a nonexistent `f.data`
                    // column and emit an undefined `@data` global. The unpacked
                    // case resolves AFTER the local check (no-local names fall
                    // to unpacked_instance_prefix below); this local fallback
                    // requires evidence of the columns.
                    // 2026-08-18 (BUGS.md defn-param mutation): only a SPAWN-POOL
                    // base binds its handles as pool ROWS. A defn param or boxed
                    // local of a pooled-typed obj (`defn poke(x: P) { term x.data }`
                    // — the caller boxes the value) must resolve the BOXED self,
                    // never the pooled columns; the caller passes a heap handle,
                    // not a row id. Restrict the fallback to spawn_pools bases.
                    if !self.ctx.spawn_pools.contains_key(b)
                        || !self
                            .ctx
                            .instance_slots
                            .iter()
                            .any(|slot| slot.starts_with(&format!("{}.", b)))
                    {
                        return None;
                    }
                    Some(b.clone())
                }
                _ => None,
            })?;
            return Some((base, reg));
        }
        self.unpacked_instance_prefix(name)
    }

    pub(crate) fn emit_method_call(
        &mut self,
        out: &mut String,
        v: &str,
        recv: ExprView<'_>,
        name: &str,
        args: ArgsView<'_>,
        indent: &str,
    ) -> TypedRegister {
        // 2026-10-09 (dyn derive-don't-fix, Phase B): receiver resolution
        // (instance prefix, deref, type-name recovery) is extracted to keep
        // emit_method_call flat (Praetor cognitive ≤ 15). Returns the receiver
        // register, the instance prefix (if any), and the resolved type name.
        let (recv_reg, recv_prefix, type_name) = self.resolve_method_receiver(out, indent, recv);
        // 2026-10-08 (T1, Phase 5c) / 2026-10-09 (Phase B): a `dyn <Trait>`
        // receiver dispatches by the derived cost model — Inline (the default,
        // concrete provable at the use-site) or Vtable (the fallback).
        if matches!(recv_reg.ty, Type::Dyn(_)) {
            return self.emit_dyn_method_call(
                out,
                v,
                recv,
                name,
                args,
                &recv_reg,
                recv_prefix,
                indent,
            );
        }
        let members = self
            .ctx
            .obj_members
            .get(&type_name)
            .cloned()
            .unwrap_or_default();
        // 2026-08-14 (UOL §6b.2): `a.OpName#(b)` — UFCS method form. Strip a
        // trailing `#` so the member lookup matches the op member (`op At`,
        // not a literal member named `At#`).
        let lookup_name = name.trim_end_matches('#');
        let member = members
            .iter()
            .find(|m| member_briev_name(m) == lookup_name)
            .cloned();
        let Some(member) = member else {
            // 2026-08-14 (UOL §6b): UFCS fallback — `a.f(b)` desugars to
            // `f(a, b)` when no member matches (learn-briev/00a §UFCS). For a
            // `#`-suffixed name, strip `#` and dispatch as a call (reaching the
            // generative op dispatch or a registered intrinsic); for a plain
            // name, call the top-level function with the receiver prepended.
            // The desugared `Expr::Call` is AST-shaped (documented leaf
            // exception); the HIR caller's losslessness gate makes
            // `as_ast` infallible here.
            if name.ends_with('#') {
                // 2026-08-14 (UOL §6b): keep the `#` — `a.Add#(b)` dispatches
                // through the intrinsic signature (`Add#`) or generative op
                // identity, NOT a bare top-level function named `Add`.
                let mut all = vec![recv.as_ast_leaf()];
                all.extend(args.as_ast());
                return self.emit_expr_inner(
                    out,
                    v,
                    &Expr::Call(name.to_string(), all, None),
                    indent,
                );
            }
            if self.ctx.defn_params.contains_key(name) {
                let mut all = vec![recv.as_ast_leaf()];
                all.extend(args.as_ast());
                return self.emit_user_call(out, v, name, &all, indent);
            }
            panic!(
                "method call '.{}()': no member '{}' on '{}'",
                name, name, type_name
            );
        };
        let mut arg_regs: Vec<(String, Type)> = Vec::new();
        arg_regs.extend((0..args.len()).map(|i| {
            let r = args.emit_arg(self, out, indent, i);
            (r.name, r.ty)
        }));
        self.emit_member_body(
            out,
            v,
            MemberInvocation {
                recv_reg: &recv_reg,
                type_name: &type_name,
                member: &member,
                arg_regs: &arg_regs,
                prefix: recv_prefix,
            },
            indent,
        )
    }

    /// 2026-10-09 (dyn derive-don't-fix, Phase B): resolve a method-call
    /// receiver — the receiver register, the instance prefix (if any), and the
    /// resolved type name. Extracted from emit_method_call to keep that function
    /// flat (Praetor cognitive ≤ 15).
    ///
    /// - An unpacked instance receiver (`b.set(...)`) has no slot (its members
    ///   unpacked), so emitting it would produce an undefined `@b`. The member
    ///   body resolves bare member names against the instance PREFIX; the base
    ///   obj type comes from the recorded instance Init. A SPAWNED handle local
    ///   (`h.inc()`) is a let-bound row id whose type names the obj — its
    ///   register is the pool row.
    /// - A `(*p).member()` pointer-handle receiver is dereffed
    ///   (deref_struct_receiver).
    /// - A struct-typed state field loads as i64 (its address); the struct type
    ///   is recovered from field_briev_types for member lookup.
    fn resolve_method_receiver(
        &mut self,
        out: &mut String,
        indent: &str,
        recv: ExprView<'_>,
    ) -> (TypedRegister, Option<(String, String)>, String) {
        // 2026-11-13 (H5 phase C, receiver slice): probes read the view
        // (`identifier`, deref shape) with no AST reconstruction. The
        // instance-prefix lookup is pure, so running it before any allocation
        // preserves today's register numbering; the branch helpers mirror the
        // old `recv_tmp`-first sequence exactly (see each helper).
        let recv_prefix = recv.identifier().and_then(|n| self.instance_prefix_for(n));
        let (recv_reg, mut type_name) = match &recv_prefix {
            Some((prefix, _row)) => self.resolve_instance_receiver(out, indent, prefix),
            None => {
                let recv_reg = self.resolve_evaluated_receiver(out, indent, recv);
                let type_name = self.resolve_obj_key(&recv_reg.ty).unwrap_or_default();
                (recv_reg, type_name)
            }
        };
        if type_name.is_empty() {
            type_name = self
                .recover_field_type_name(recv.identifier())
                .unwrap_or_default();
        }
        (recv_reg, recv_prefix, type_name)
    }

    /// An unpacked-instance receiver: no slot is emitted (its members are
    /// unpacked); the base obj type comes from the recorded instance Init.
    /// The wasted `recv_tmp` mirrors the old allocation order (recv_tmp
    /// before the dummy), keeping register numbering identical.
    fn resolve_instance_receiver(
        &mut self,
        out: &mut String,
        indent: &str,
        prefix: &str,
    ) -> (TypedRegister, String) {
        let base = self
            .ctx
            .obj_instance_inits
            .get(prefix)
            .map(|(b, _)| b.clone())
            .unwrap_or_else(|| prefix.to_string());
        let recv_tmp = self.fun.gen_reg();
        let _ = recv_tmp;
        let dummy = self.fun.gen_reg();
        writeln!(out, "{}{} = add i64 0, 0", indent, dummy).ok();
        (
            TypedRegister {
                name: dummy,
                ty: Type::Custom(base.clone()),
            },
            base,
        )
    }

    /// A deref or plain receiver, evaluated through its own path. The deref
    /// branch wastes `recv_tmp` first (old numbering); the plain Ast branch
    /// writes into `recv_tmp`; the plain Hir branch lets the operand path
    /// allocate its result in `recv_tmp`'s position — all three preserve the
    /// old `recv_tmp`-first sequence.
    fn resolve_evaluated_receiver(
        &mut self,
        out: &mut String,
        indent: &str,
        recv: ExprView<'_>,
    ) -> TypedRegister {
        if recv.is_deref() {
            let recv_tmp = self.fun.gen_reg();
            let _ = recv_tmp;
            return self
                .deref_struct_receiver_view(out, indent, recv)
                .expect("deref probed above");
        }
        match recv {
            ExprView::Ast(e) => {
                let recv_tmp = self.fun.gen_reg();
                self.emit_expr_inner(out, &recv_tmp, e, indent)
            }
            ExprView::Hir(h) => self
                .emit_hir_operand(out, h, indent)
                .expect("lossless method receiver (caller-gated)"),
        }
    }

    /// 2026-10-09 (dyn derive-don't-fix, Phase B): recover a struct-typed
    /// state field's Briev type from the field index (the field loads as
    /// i64; its declared type names the obj for member lookup).
    fn recover_field_type_name(&self, rname: Option<&str>) -> Option<String> {
        let rname = rname?;
        let ridx = *self.ctx.field_index_map.get(rname)?;
        match self.ctx.field_briev_types.get(ridx) {
            Some(Type::Custom(n)) => Some(n.clone()),
            _ => None,
        }
    }

    /// 2026-10-09 (dyn derive-don't-fix, Phase B): the `dyn <Trait>` dispatch
    /// cost model. The receiver is a FAT POINTER `{ i64 data, i64 table }`
    /// (the coercion site wrapped the concrete heap handle + the per-(trait,
    /// concrete) thunk table address). The dispatch form is derived:
    ///
    /// - **Inline** (the default): when the concrete is provable at the
    ///   use-site (the coercion recorded it in `ctx.dyn_concrete_of`), the
    ///   compiler INLINES the impl body directly and erases the `dyn` — no
    ///   tag, no payload move, no vtable. This is the observability principle
    ///   applied to dispatch: the receiver's payload is already where the body
    ///   needs it, so it does not move through a table. The impl body is
    ///   inlined via `emit_member_body` (the A5 self-bound member emission); the
    ///   Self receiver is the fat pointer's DATA half (the concrete heap
    ///   handle), threaded as the impl's first param.
    /// - **Vtable** (the fallback): when the concrete is NOT provable at the
    ///   use-site, the call site loads the thunk-table slot by requirement
    ///   index and indirect-calls through the loaded fn pointer. This is the
    ///   last-resort form (open concrete set / FFI boundary / strategy
    ///   keyword) — the vtable is a floor, never the ceiling.
    fn emit_dyn_method_call(
        &mut self,
        out: &mut String,
        v: &str,
        recv: ExprView<'_>,
        name: &str,
        args: ArgsView<'_>,
        recv_reg: &TypedRegister,
        recv_prefix: Option<(String, String)>,
        indent: &str,
    ) -> TypedRegister {
        let trait_name = match &recv_reg.ty {
            Type::Dyn(inner) => match inner.as_ref() {
                Type::Custom(n) => n.clone(),
                _ => panic!("dyn receiver: inner trait type expected, got {:?}", inner),
            },
            _ => unreachable!(),
        };
        // 2026-10-09 (dyn identity-in-value): the TAG rides in the value (the
        // fat pointer's slot 1). It is the identity that survives the `dyn`
        // flowing through a return/arg/field/phi — the name-keyed
        // `dyn_concrete_of` (and `dyn_concrete_tag_of`) only covers the binding
        // that created the value, not a flowed one. We read the tag from the
        // VALUE, so a flowed `dyn` still dispatches.
        //
        // Requirement slot order = the trait's declared member order
        // (declaration order — matches the interpreter).
        let slots = self
            .ctx
            .dyn_trait_slots
            .get(&trait_name)
            .cloned()
            .unwrap_or_default();
        let lookup_name = name.trim_end_matches('#');
        // The per-trait concrete registry (sorted, deterministic): tag -> concrete.
        let concrete_pairs = self
            .ctx
            .dyn_concrete_pairs
            .get(&trait_name)
            .cloned()
            .unwrap_or_default();
        let mut concretes: Vec<String> = concrete_pairs.into_iter().collect();
        concretes.sort();
        // Derive the dispatch form by the cost model (SPEC §8.6.1), by SET
        // CARDINALITY (the tag is stored in the value's memory, so it is never
        // a compile-time constant — the concrete set is the provable fact):
        //   Inline  — exactly one concrete conforms to the trait. Provable
        //             unconditionally (Phase B): inline the impl body, erase the
        //             `dyn`. No tag load, no vtable.
        //   Switch  — a small known set of concretes (2..=threshold). A `switch`
        //             on the tag (loaded from the value), each arm inlines its
        //             impl body. Cheaper than the Vtable (no indirect call).
        //   Vtable  — the fallback (the set is open/large). Load the thunk-
        //             table slot by the tag's concrete and indirect-call.
        if concretes.len() == 1 {
            let concrete = concretes[0].clone();
            let impl_key = format!("{}::{}", concrete, lookup_name);
            let member_owned: Option<crate::ast::TopLevel> =
                self.ctx.dyn_impl_member.get(&impl_key).cloned();
            if let Some(member) = member_owned.as_ref() {
                return self.emit_dyn_inline(
                    out,
                    v,
                    recv_reg,
                    &concrete,
                    member,
                    args,
                    recv_prefix,
                    indent,
                );
            }
        }
        // The tag the VALUE carries (loaded from the fat pointer's tag slot) —
        // needed only for the Switch/Vtable forms (not Inline).
        let tag_reg = self.load_dyn_tag(out, indent, recv_reg);
        // 2026-10-12 (SPEC §8.6.1 Option B): a COLLECTION-ELEMENT receiver is
        // always boxed (construction wraps every provable element in the
        // [tag, payload] box — the frontend's per-collection decision, `ctx.
        // dyn_collection_info`), so the tag is sound for ANY cardinality. The
        // dispatch is a Switch over the GLOBAL per-trait set (arm values ==
        // global tag positions; LLVM lowers a wide switch to a jump table —
        // competitive with the vtable's load + indirect call). The Vtable
        // fallback never fires for elements: resolve_dyn_concrete cannot name
        // an Index receiver's concrete (it panicked — the 5-concrete crash).
        let is_collection_element = recv.index_object_identifier().is_some_and(|n| {
            self.ctx.dyn_collection_info.contains_key(n)
                || self.fun.dyn_boxed_bindings.contains_key(n)
        });
        // Switch form: a small known set of concretes (2..=threshold) → a
        // `switch` on the tag, each arm inlines its impl body. Collection
        // elements: any cardinality (always boxed, tag always sound).
        let switch_threshold = 4;
        if concretes.len() > 1 && (concretes.len() <= switch_threshold || is_collection_element) {
            return self.emit_dyn_switch(
                out,
                v,
                recv_reg,
                &concretes,
                &lookup_name,
                args,
                recv_prefix,
                tag_reg,
                indent,
            );
        }
        if is_collection_element {
            panic!(
                "dyn collection element dispatch: trait '{}' has no registered conforming concretes \
                 (the program declares `impl` bodies for none of the element types) — \
                 add an impl for the element type or remove the dispatch",
                trait_name
            );
        }
        // Vtable form (the fallback): the set is open/large → load the
        // thunk-table slot by the tag's concrete and indirect-call.
        let concrete = self.resolve_dyn_concrete(recv, &trait_name, &concretes, &tag_reg);
        self.emit_dyn_vtable(
            out,
            v,
            &trait_name,
            &concrete,
            &lookup_name,
            &slots,
            recv_reg,
            args,
            indent,
        )
    }

    /// 2026-10-09 (dyn identity-in-value): load the TAG the `dyn` value carries
    /// (the fat pointer's slot 1) into a fresh i64 register. The tag is the
    /// concrete's per-trait index — the identity that rides in the value.
    fn load_dyn_tag(&mut self, out: &mut String, indent: &str, recv_reg: &TypedRegister) -> String {
        let fat_p = self.fun.gen_reg();
        writeln!(
            out,
            "{}{} = inttoptr i64 {} to ptr",
            indent, fat_p, recv_reg.name
        )
        .ok();
        let tag_p = self.fun.gen_reg();
        writeln!(
            out,
            "{}{} = getelementptr inbounds [3 x i64], ptr {}, i32 0, i32 1",
            indent, tag_p, fat_p
        )
        .ok();
        let tag_v = self.fun.gen_reg();
        writeln!(out, "{}{} = load i64, ptr {}", indent, tag_v, tag_p).ok();
        tag_v
    }

    /// 2026-10-09 (dyn identity-in-value): if `reg` is a constant i64, its value.
    pub(super) fn constant_value_of(&self, reg: &str) -> Option<i64> {
        let n: i64 = reg.trim_start_matches('%').parse().ok()?;
        Some(n)
    }

    /// 2026-10-09 (dyn identity-in-value): resolve the concrete type for the
    /// Vtable fallback. Prefer the name-keyed map (a fresh value's binding);
    /// else map the tag's constant value (if provable) to its concrete; else the
    /// struct-literal receiver's type name; else panic (an unresolvable open set).
    fn resolve_dyn_concrete(
        &self,
        recv: ExprView<'_>,
        trait_name: &str,
        concretes: &[String],
        tag_reg: &str,
    ) -> String {
        if let Some(rname) = recv.identifier() {
            if let Some(c) = self.ctx.dyn_concrete_of.get(rname).cloned() {
                return c;
            }
        }
        if let Some(t) = self.constant_value_of(tag_reg) {
            if let Some(c) = concretes.get(t as usize).cloned() {
                return c;
            }
        }
        if let Some(tn) = recv.struct_literal_type_name() {
            return tn.to_string();
        }
        panic!(
            "dyn receiver: cannot resolve the concrete type for member '{}.{}()'",
            trait_name, ""
        );
    }

    /// 2026-10-09 (dyn identity-in-value): the SWITCH dispatch form — the tag
    /// (loaded into `tag_reg`) is one of a small known set of concrete tags,
    /// so a `switch` on the tag dispatches, each arm inlining that concrete's
    /// impl body. The tag is the discriminator (the identity rides in the
    /// value, so a flowed `dyn` still dispatches). Cheaper than the Vtable
    /// fallback (no thunk-table load, no indirect call) for a closed small set.
    /// Arms emit in sorted concrete order (deterministic, Rule: no per-process
    /// variation).
    fn emit_dyn_switch(
        &mut self,
        out: &mut String,
        v: &str,
        recv_reg: &TypedRegister,
        concretes: &[String],
        lookup_name: &str,
        args: ArgsView<'_>,
        recv_prefix: Option<(String, String)>,
        tag_reg: String,
        indent: &str,
    ) -> TypedRegister {
        self.fun.invalidate_state_value_cache();
        // Load the fat pointer's DATA half once (the concrete heap handle) to
        // thread as the Self receiver in every arm.
        let fat_p = self.fun.gen_reg();
        writeln!(
            out,
            "{}{} = inttoptr i64 {} to ptr",
            indent, fat_p, recv_reg.name
        )
        .ok();
        let data_p = self.fun.gen_reg();
        writeln!(
            out,
            "{}{} = getelementptr inbounds [3 x i64], ptr {}, i32 0, i32 0",
            indent, data_p, fat_p
        )
        .ok();
        let data_v = self.fun.gen_reg();
        writeln!(out, "{}{} = load i64, ptr {}", indent, data_v, data_p).ok();
        // Pre-emit the call args (after the Self) once — shared by every arm
        // (SSA registers are valid in any block that dominates their def).
        let mut arg_regs: Vec<(String, Type)> = Vec::new();
        for i in 0..args.len() {
            let r = args.emit_arg(self, out, indent, i);
            arg_regs.push((r.name, r.ty));
        }
        // Labels: one per arm, plus the default and the end (phi) block.
        let mut arm_labels: Vec<String> = Vec::with_capacity(concretes.len());
        for _ in concretes {
            arm_labels.push(self.fun.next_label("dynsw"));
        }
        let default_label = self.fun.next_label("dynswd");
        let end_label = self.fun.next_label("dynswend");
        // Emit the `switch` on the tag (the discriminator — the identity rides
        // in the value). LLVM form: `switch <ty> <val>, <default> [ <cases> ]`
        // — the default label comes FIRST (with a `%`), then the cases in
        // brackets, each `i64 <tag>, label %<arm>`. Cases are NEWLINE-separated
        // (a `;` between cases is rejected by clang: "expected type"); the
        // multi-line form matches `ssa.rs:123` and `llvm-spec/06-MATCH-TO-
        // SWITCH.md:7-13`. (A default placed after the value, or a label without
        // `%`, is also rejected.)
        writeln!(
            out,
            "{}switch i64 {}, label %{} [",
            indent, tag_reg, default_label
        )
        .ok();
        for (i, _c) in concretes.iter().enumerate() {
            writeln!(out, "    i64 {i}, label %{}", arm_labels[i]).ok();
        }
        writeln!(out, "{}]", indent).ok();
        // Emit each arm: label, inline the impl body (its `term` records
        // member_result — the arm's result register), br to the end block.
        let mut arm_results: Vec<(String, String)> = Vec::new();
        for (i, concrete) in concretes.iter().enumerate() {
            self.fun.invalidate_state_value_cache();
            writeln!(out, "{}:", arm_labels[i]).ok();
            self.fun.cur_block = Some(arm_labels[i].clone());
            let impl_key = format!("{}::{}", concrete, lookup_name);
            let member_owned: Option<crate::ast::TopLevel> =
                self.ctx.dyn_impl_member.get(&impl_key).cloned();
            let member = match member_owned.as_ref() {
                Some(m) => m,
                None => {
                    // No impl body for this concrete/slot — fall through to the
                    // default (which traps). Unreachable for a well-typed program
                    // (the typechecker's coherence pass proves conformance).
                    writeln!(out, "{}  br label %{}", indent, default_label).ok();
                    continue;
                }
            };
            // The arm's arg registers: the Self (data half, typed as the
            // concrete) first, then the pre-emitted call args.
            let arm_args: Vec<(String, Type)> =
                vec![(data_v.clone(), Type::Custom(concrete.clone()))]
                    .into_iter()
                    .chain(arg_regs.iter().cloned())
                    .collect();
            // The Self is the `me` param (the fat pointer's DATA half, bound to
            // the impl's first param). prefix: None routes the body's `me`
            // through the param binding (the standard member path) — the
            // enclosing scope's `recv_prefix` is not the arm's self.
            let arm_result = self.emit_member_body(
                out,
                v,
                MemberInvocation {
                    recv_reg: &TypedRegister {
                        name: data_v.clone(),
                        ty: Type::Custom(concrete.clone()),
                    },
                    type_name: concrete,
                    member,
                    arg_regs: &arm_args,
                    prefix: None,
                },
                indent,
            );
            // emit_member_body took the arm's term value from member_result; the
            // returned register IS the arm's result. It is already percent-
            // prefixed (the `term` value's register name), so use it verbatim
            // in the phi — prefixing another `%` would yield `%%t99` (invalid
            // IR). The phi cites the register by name.
            // 2026-11-03: inline bodies can end in a new block. Phi inputs
            // must name the actual predecessor, not the switch arm entry.
            // Keep this tracking until shared CFG construction owns edges.
            let predecessor = self
                .fun
                .cur_block
                .clone()
                .unwrap_or_else(|| arm_labels[i].clone());
            arm_results.push((arm_result.name.clone(), predecessor));
            writeln!(out, "{}  br label %{}", indent, end_label).ok();
        }
        // The default arm: trap (an unresolvable tag is a soundness violation).
        // Use the runtime's declared `@llvm.trap()` (emit_toplevel.rs:639);
        // `@__briev_trap` is never declared, so referencing it is an undefined
        // value.
        writeln!(out, "{}:", default_label).ok();
        writeln!(out, "{}  call void @llvm.trap()", indent).ok();
        writeln!(out, "{}  unreachable", indent).ok();
        // The end block: phi over the arm result registers (one per arm that
        // inlined a body). The incoming block of arm i is arm_labels[i].
        // The result type is the impl's ret type (Int → i64 for the
        // Greeter-scale case). Each arm-result register is ALREADY
        // percent-prefixed (it came from gen_reg via the member body's term
        // value), so cite it verbatim — adding a `%` to the value would yield
        // `%%t99` (invalid IR). The incoming BLOCK label, however, is a bare
        // name (no `%` from next_label), so it needs a `%` prefix: `[%t94,
        // %dynsw_89]`.
        writeln!(out, "{}:", end_label).ok();
        self.fun.cur_block = Some(end_label);
        let result = self.fun.gen_reg();
        let phi_list: Vec<String> = arm_results
            .iter()
            .map(|(register, predecessor)| format!("[{}, %{}]", register, predecessor))
            .collect();
        writeln!(
            out,
            "{}{} = phi i64 {}",
            indent,
            result,
            phi_list.join(", ")
        )
        .ok();
        TypedRegister {
            name: result,
            ty: Type::int(),
        }
    }

    /// 2026-10-09 (Phase B): the INLINE dispatch form — inline the impl body
    /// directly, erase the `dyn`, no vtable. The Self receiver is the fat
    /// pointer's DATA half (the concrete heap handle), threaded as the impl's
    /// first param; the remaining args are bound to the impl's params. The
    /// body runs via `emit_member_body` (the A5 self-bound member emission).
    fn emit_dyn_inline(
        &mut self,
        out: &mut String,
        v: &str,
        recv_reg: &TypedRegister,
        concrete: &str,
        member: &crate::ast::TopLevel,
        args: ArgsView<'_>,
        recv_prefix: Option<(String, String)>,
        indent: &str,
    ) -> TypedRegister {
        // Load the fat pointer's DATA half (slot 0, the concrete heap handle)
        // to thread as the Self receiver. The fat pointer is { data, tag, table }
        // (2026-10-09 identity-in-value: the tag slot sits between).
        let fat_p = self.fun.gen_reg();
        writeln!(
            out,
            "{}{} = inttoptr i64 {} to ptr",
            indent, fat_p, recv_reg.name
        )
        .ok();
        let data_p = self.fun.gen_reg();
        writeln!(
            out,
            "{}{} = getelementptr inbounds [3 x i64], ptr {}, i32 0, i32 0",
            indent, data_p, fat_p
        )
        .ok();
        let data_v = self.fun.gen_reg();
        writeln!(out, "{}{} = load i64, ptr {}", indent, data_v, data_p).ok();
        // Build the arg register list: the Self receiver (data half) first,
        // then the call-site args, each in its Briev type.
        let self_ty = Type::Custom(concrete.to_string());
        let mut arg_regs: Vec<(String, Type)> = vec![(data_v, self_ty)];
        for i in 0..args.len() {
            let r = args.emit_arg(self, out, indent, i);
            arg_regs.push((r.name, r.ty));
        }
        // The receiver register is the fat pointer (typed as the concrete so
        // emit_member_body's self_binding + param binding thread the data half
        // as the Self arg). emit_member_body binds arg_regs[0] to the impl's
        // first param (the Self receiver) and the rest to the remaining params,
        // then inlines the body.
        let recv_reg_dyn = TypedRegister {
            name: recv_reg.name.clone(),
            ty: Type::Custom(concrete.to_string()),
        };
        self.emit_member_body(
            out,
            v,
            MemberInvocation {
                recv_reg: &recv_reg_dyn,
                type_name: concrete,
                member,
                arg_regs: &arg_regs,
                prefix: recv_prefix,
            },
            indent,
        )
    }

    /// 2026-10-08 (T1, Phase 5c) / 2026-10-09 (Phase B): the VTABLE dispatch
    /// form (the fallback). Load the thunk-table slot by requirement index and
    /// indirect-call through the loaded fn pointer, threading the fat
    /// pointer's DATA half as the Self receiver. Used when the concrete is not
    /// provable at the use-site (open concrete set / FFI boundary / strategy
    /// keyword).
    fn emit_dyn_vtable(
        &mut self,
        out: &mut String,
        v: &str,
        trait_name: &str,
        concrete: &str,
        lookup_name: &str,
        slots: &[String],
        recv_reg: &TypedRegister,
        args: ArgsView<'_>,
        indent: &str,
    ) -> TypedRegister {
        // Requirement slot index = the member's position in the trait's
        // declared slot order (declaration order — matches the interpreter).
        let slot_idx = slots
            .iter()
            .position(|s| s == lookup_name)
            .unwrap_or_else(|| {
                panic!(
                    "dyn receiver: '{}' is not a required method of trait '{}' (slots: {:?})",
                    lookup_name, trait_name, slots
                )
            });
        let thunk_table = format!("@__dyn_{}_{concrete}", trait_name);
        // The thunk fn's return type (the impl defn's ret type) — the call
        // emits `call <thunk_ret> <fn_ptr>(args)`, matching the `define`
        // line emit_dyn_thunk_fn emits (ret(params...)).
        let impl_key = format!("{}::{}", concrete, lookup_name);
        let impl_def = self.ctx.dyn_impl_bodies.get(&impl_key).cloned();
        let thunk_ret = impl_def
            .as_ref()
            .and_then(|d| {
                d.output_type.as_ref().and_then(|ot| match ot {
                    crate::ast::OutputType::Single(t) => Some(self.llvm_ret_abi_type(t)),
                    _ => None,
                })
            })
            .unwrap_or_else(|| "i64".to_string());
        // Load the table slot: `ptr %slot = getelementptr [N x ptr], <table>, i32 0, i32 <idx>`
        // then `ptr %fn = load ptr, ptr %slot` (the slot holds an opaque
        // fn pointer; the call's arg/ret types come from the thunk's
        // define line).
        let table_p = self.fun.gen_reg();
        writeln!(
            out,
            "{}{} = getelementptr inbounds [{} x ptr], ptr {}, i32 0, i32 {}",
            indent,
            table_p,
            slots.len(),
            thunk_table,
            slot_idx
        )
        .ok();
        // The slot holds a ptr (LLVM opaque function pointer). Load as ptr;
        // the indirect call's signature is resolved from the callee's
        // define line (the thunk), so a raw ptr callee + explicit ret type
        // + i64-typed args is sufficient.
        let fn_v = self.fun.gen_reg();
        writeln!(out, "{}{} = load ptr, ptr {}", indent, fn_v, table_p).ok();
        // The receiver register is the fat pointer's i64 ADDRESS. Convert
        // it to a ptr, load the DATA half (first slot, an i64 handle) to
        // thread as the Self arg.
        let fat_p = self.fun.gen_reg();
        writeln!(
            out,
            "{}{} = inttoptr i64 {} to ptr",
            indent, fat_p, recv_reg.name
        )
        .ok();
        let data_p = self.fun.gen_reg();
        writeln!(
            out,
            "{}{} = getelementptr inbounds [3 x i64], ptr {}, i32 0, i32 0",
            indent, data_p, fat_p
        )
        .ok();
        let data_v = self.fun.gen_reg();
        writeln!(out, "{}{} = load i64, ptr {}", indent, data_v, data_p).ok();
        // Emit the call args (after the Self).
        let mut arg_regs: Vec<String> = Vec::new();
        for i in 0..args.len() {
            let r = args.emit_arg(self, out, indent, i);
            // The thunk fn's params are declared in their native LLVM types
            // (i64 for Int, etc.). adapt_to_i64 the boxed scalars.
            arg_regs.push(self.adapt_to_i64(out, indent, &r));
        }
        let result = self.fun.gen_reg();
        // Annotate every arg with `i64` — the thunk's params are all i64
        // (Int → i64), and an un-annotated arg in the call is invalid IR.
        let mut all_args = vec![format!("i64 {}", data_v)];
        for a in &arg_regs {
            all_args.push(format!("i64 {}", a));
        }
        let args_str = all_args.join(", ");
        // The callee is the loaded fn pointer (a ptr); the call's ret type
        // matches the thunk's define line, and the args are i64-typed to
        // match the thunk's params.
        writeln!(
            out,
            "{}{} = call {} {}({})",
            indent, result, thunk_ret, fn_v, args_str
        )
        .ok();
        // The thunk returns the impl's ret type (i64 for Int); wrap as Int.
        TypedRegister {
            name: result,
            ty: Type::int(),
        }
    }

    /// 2026-07-31 (A5/A6): emit a member body with `self` bound to the
    /// receiver register and the given arg registers bound to the member's
    /// params. Shared by MethodCall codegen and the `<-` op dispatch
    /// (emit_strategy_member_call).
    /// 2026-08-07 (object instance pools): GEP an unpacked instance's member
    /// COLUMN at row 0 (the static instance) and return the row register, the
    /// member's Briev type (the column's dims[1..]; an empty tail means a
    /// scalar member), and the row's LLVM load type (the column's inner). A
    /// spawned instance would pass its id instead of 0.
    pub(crate) fn emit_instance_column_row(
        &mut self,
        out: &mut String,
        indent: &str,
        idx: usize,
        row_reg: &str,
    ) -> (String, Type, String) {
        let slot_ty = self
            .ctx
            .field_briev_types
            .get(idx)
            .cloned()
            .unwrap_or(Type::int());
        let col_ty = self
            .ctx
            .field_types
            .get(idx)
            .cloned()
            .unwrap_or_else(|| "i64".to_string());
        // 2026-08-09 (Phase 5): a BOXED/SPILLED instance's handle is its heap
        // block ADDRESS, not a pooled row id. When this slot's base is boxed,
        // the "column" is the per-instance block: inttoptr the handle + GEP the
        // member's byte offset, then load.
        let slot_name = self
            .ctx
            .field_index_map
            .iter()
            .find(|(_, v)| **v == idx)
            .map(|(k, _)| k.clone());
        if let Some(slot_name) = slot_name {
            if let Some((base, member)) = slot_name.split_once('.') {
                if let Some(offsets) = self.ctx.boxed_offsets.get(base).cloned() {
                    if let Some((off, mty)) = offsets.get(member) {
                        // 2026-10-23 (wasm generic collections): the boxed
                        // instance handle and `Ptr<T>` members use the target
                        // pointer width; loading a 4-byte pointer as i64 was
                        // the List construction failure.
                        let hw = self.value_width_or_target_width(out, &row_reg);
                        let ptr = self.fun.gen_reg();
                        writeln!(
                            out,
                            "{}{} = inttoptr {} {} to ptr",
                            indent, ptr, hw, row_reg
                        )
                        .ok();
                        let gep = self.fun.gen_reg();
                        writeln!(
                            out,
                            "{}{} = getelementptr i8, ptr {}, i64 {}",
                            indent, gep, ptr, off
                        )
                        .ok();
                        let llvm_ty = self.llvm_type(mty);
                        return (gep, mty.clone(), llvm_ty);
                    }
                }
            }
        }
        let base = self.emit_state_gep(out, indent, "i", "%state", idx);
        // 2026-08-07 (object instance pools): a DEPENDENT column is a heap
        // buffer — the slot holds the malloc'd buffer address. Load it, then
        // GEP the row inside the buffer (element = the member's llvm type).
        // Cloned before the call: `inttoptr_word` borrows `self` mutably, so the map
        // borrow must end first (the sibling site in emit_stmt.rs already cloned).
        let heap_elem_ty = self.ctx.heap_columns.get(&idx).cloned();
        if let Some(elem_ty) = heap_elem_ty {
            let addr = self.fun.gen_reg();
            writeln!(out, "{}{} = load i64, ptr {}", indent, addr, base).ok();
            let buf = self.fun.gen_reg();
            self.inttoptr_word(out, indent, &buf, &addr.to_string());
            let row = self.fun.gen_reg();
            writeln!(
                out,
                "{}{} = getelementptr {}, ptr {}, i64 {}",
                indent, row, elem_ty, buf, row_reg
            )
            .ok();
            let load_ty = elem_ty.clone();
            return (row, slot_ty, load_ty);
        }
        let row = self.fun.gen_reg();
        writeln!(
            out,
            "{}{} = getelementptr {}, ptr {}, i64 0, i64 {}",
            indent, row, col_ty, base, row_reg
        )
        .ok();
        let row_ty = match &slot_ty {
            Type::Vector(inner, dims) if dims.len() > 1 => {
                Type::Vector(inner.clone(), dims[1..].to_vec())
            }
            Type::Vector(inner, _) => (**inner).clone(),
            other => other.clone(),
        };
        // The load type = the column's inner (`[2 x i64]` → i64,
        // `[2 x { ptr, i64 }]` → `{ ptr, i64 }`, `[2 x float]` → float).
        let load_ty = col_ty
            .strip_prefix('[')
            .and_then(|rest| rest.split_once('x'))
            .map(|(_, t)| t.trim().trim_end_matches(']').trim().to_string())
            .unwrap_or_else(|| "i64".to_string());
        (row, row_ty, load_ty)
    }

    pub(crate) fn emit_member_body(
        &mut self,
        out: &mut String,
        v: &str,
        inv: MemberInvocation<'_>,
        indent: &str,
    ) -> TypedRegister {
        self.fun.invalidate_state_value_cache();
        let recv_reg = inv.recv_reg;
        let type_name = inv.type_name;
        let member = inv.member;
        let arg_regs = inv.arg_regs;
        let self_prefix = inv.prefix;
        // 2026-08-07 (object instance pools): an UNPACKED instance's member
        // body resolves bare member names against the instance's top-level
        // slots (`st` → `st.data`/`st.len`) via `self_prefix`. The boxed
        // address self is the fallback (self_prefix None).
        // 2026-08-08 (pool lifecycle, Phase 1d): an obj INSTANCE must never
        // reach the boxed fallback — instance_prefix_for / unpacked_instance_prefix
        // resolve every instance (top-level + spawned handles) to a prefix.
        // The boxed path is STRUCT-only (struct state-fields, struct
        // construction, non-identifier receivers). If an obj receiver ever
        // lands here, that is a retired-path regression (the member body would
        // GEP a fake boxed self instead of the pool column) — fail loudly.
        let saved_destination_owner = self.fun.destination_owner.clone();
        self.fun.destination_owner = member_destination_owner(type_name, member);
        let saved_prefix = self.fun.self_prefix.clone();
        let saved = self.fun.self_binding.clone();
        // 2026-08-13: clear the enclosing callable-txn convergence state while
        // the member body runs (see the restore below).
        let saved_ctr = self.fun.callable_txn_result.clone();
        let saved_ctpl = self.fun.callable_txn_post_label.clone();
        let saved_terminated = self.fun.terminated;
        let saved_item_post = self.fun.item_post.take();
        self.fun.callable_txn_result = None;
        self.fun.callable_txn_post_label = None;
        self.fun.terminated = false;
        if let Some((prefix, row_reg)) = &self_prefix {
            self.fun.self_prefix = Some((prefix.clone(), row_reg.clone()));
            self.fun.self_binding = None;
        } else {
            // 2026-08-08 (pool lifecycle, Phase 1d): the boxed self path is
            // legitimate ONLY for non-pool objs — stdlib collection objs
            // (List, RingBuffer, ...) are boxed struct addresses, not instance
            // pools. A genuine POOL instance (one whose members are unpacked
            // into `{base}.{member}` top-level columns) must never land here:
            // its member body would GEP a fake boxed self instead of the pool
            // column. Detect a pool base by its `{base}.`-prefixed instance
            // slots (registered by build_field_index), and fail loudly if one
            // ever reaches the boxed fallback.
            // 2026-08-18 (BUGS.md defn-param mutation): a base can BOTH pool
            // (a top-level instance) AND box (a defn param / boxed local of
            // the same type) — a boxed receiver legitimately reaches this
            // path. Only a SPAWN-POOL base is always a pooled row (its handle
            // is the row id, never a heap block): if THAT reaches the boxed
            // fallback, the pool prefix failed to resolve (regression).
            let is_pool_instance = self
                .ctx
                .spawn_pools
                .contains_key(Self::pool_base(type_name))
                && self
                    .ctx
                    .instance_slots
                    .iter()
                    .any(|slot| slot.starts_with(&format!("{}.", Self::pool_base(type_name))));
            if is_pool_instance {
                panic!(
                    "obj instance member call '.{}' on '{}' reached the retired boxed self path \
                     (instance must resolve to a pool prefix; this is a codegen regression)",
                    member_briev_name(member),
                    type_name
                );
            }
            let self_ptr = self.fun.gen_reg();
            // 2026-08-11 (housekeeping 1b fix): the boxed self HANDLE is
            // `i{int_bits}` (a wasm32 List handle is i32) — inttoptr with the
            // target's integer width, not a hardcoded i64.
            //
            // 2026-11-28 (RC1): the handle's spelling is its RECORD. That
            // comment held for tier-1 handles; boxed tier-list/slice-view
            // handles (24-byte header ABI, boxed_list_handle) are i64 words
            // on EVERY target — `inttoptr i32 <i64>` was the
            // state_column_slice/slice_basics member deref failure.
            self.harvest_emitted_widths(out);
            let iw = self
                .fun
                .value_llvm_ty
                .get(&recv_reg.name)
                .filter(|w| w.starts_with('i'))
                .cloned()
                .unwrap_or_else(|| format!("i{}", self.ctx.int_bits));
            writeln!(
                out,
                "{}{} = inttoptr {} {} to ptr",
                indent, self_ptr, iw, recv_reg.name
            )
            .ok();
            self.fun.record_value_width(&self_ptr, "ptr");
            self.fun.self_binding = Some((type_name.to_string(), self_ptr.clone()));
            // 2026-08-17 (cap column clobber): a boxed member body must never
            // inherit the ENCLOSING instance's self_prefix. The map's init
            // member runs with an outer `m` preface-style prefix; its nested
            // `let init_items: List<(K, V)> = []` (a boxed local coll) would
            // otherwise resolve the coll's hidden `cap = 16` assign as
            // `m.cap` — the MAP's cap column — overwriting `cap = 256` (the
            // hash_ops_idio 240-vs-24999995000000 divergence). Boxed members
            // resolve bare names against their OWN receiver; drop the leaking
            // prefix for the body duration (restored at the end).
            self.fun.self_prefix = None;
        }
        let saved_bindings = self.fun.let_bindings.clone();
        let saved_types = self.fun.let_binding_types.clone();
        let saved_orig = self.fun.let_original_types.clone();
        let saved_lvt = self.fun.last_val_temps.clone();
        let saved_lvt_types = self.fun.last_val_types.clone();
        // 2026-10-01 (A1 name-capture fix, plan daily-use-sweep): the
        // member body resolves in MEMBER scope — its params, its own
        // locals, and the receiver's fields (self_binding/self_prefix).
        // The CALLER's binding maps must not survive into the body: a
        // caller local named `data` (a Stack field name) captured the
        // push body's `data[len] = val` — silent wrong code (the A1
        // repro: stack push with a local `data` never stored the slot).
        // The 2026-08-17 cap-column-clobber fix removed the PREFIX leak;
        // this completes it — the BINDINGS leak is the same bug class.
        // The receiver's caller-local NAME is captured first: the
        // pregrown lookup below reverse-locates it per-NAME.
        let recv_local_name = self
            .fun
            .let_bindings
            .iter()
            .find(|(_, v)| *v == &recv_reg.name)
            .map(|(n, _)| n.clone());
        self.fun.let_bindings = std::collections::HashMap::new();
        self.fun.let_binding_types = std::collections::HashMap::new();
        self.fun.let_original_types = std::collections::HashMap::new();
        self.fun.last_val_temps = std::collections::HashMap::new();
        self.fun.last_val_types = std::collections::HashMap::new();
        // 2026-07-31 (A5d): last_val_temps must NOT leak across emissions of
        // the same node body — the reactor emits a body more than once, and a
        // stale self-slot temp from the first pass would make the second
        // pass's reads resolve to the wrong register.
        // 2026-09-24 (block-tracking truth): cur_block save/restore REMOVED
        // (third time the pendulum swung — see counter.rs init_pred latch
        // history). cur_block must always name the region the append-only
        // output buffer is actually open on; restoring the pre-call block
        // made every loop-boundary phi cite a block that never branched
        // (hash_ops_idio: latch phi [%cdm, %.cdb] while the fire-check `br`
        // physically sat in foreach.end437 → clang "PHI entries do not match
        // predecessors"). The 2026-09-08 cursor-foreach register leak it was
        // re-added for is fixed by the let_binding_allocas +
        // foreach_break_labels restores below (0342f8bd Phase 1) — those
        // stay. Cross-function leaks: cur_block = None at every function
        // start. Undo: reintroduce saved_cur_block + restore gate ONLY if a
        // new intra-function citation bug is traced to an inner end block —
        // never re-add without a failing IR test naming the bad pred.
        // 2026-09-08: save alloca tracking + break labels to prevent inner
        // foreach in cursor ops from leaking stale entries into outer scope.
        let saved_allocas = self.fun.let_binding_allocas.clone();
        let saved_break_labels = self.fun.foreach_break_labels.clone();
        let (params, body, member_post): (Vec<(String, Type)>, Vec<crate::ast::Statement>, Expr) =
            match member {
                crate::ast::TopLevel::Transaction(t) => (
                    t.parameters
                        .iter()
                        .map(|(n, ty)| (n.clone(), ty.clone()))
                        .collect(),
                    t.body.clone(),
                    t.contract.post_condition.clone(),
                ),
                crate::ast::TopLevel::Definition(d) => (
                    d.parameters
                        .iter()
                        .map(|(n, ty)| (n.clone(), ty.clone()))
                        .collect(),
                    d.body.clone(),
                    d.contract.post_condition.clone(),
                ),
                // 2026-08-12 (Iterable protocol, op-as-member): an operator member
                // emits exactly like a defn member — the body is the implementation.
                crate::ast::TopLevel::TypeDefOperator(d) => (
                    d.parameters
                        .iter()
                        .map(|(n, ty)| (n.clone(), ty.clone()))
                        .collect(),
                    d.body.clone(),
                    d.contract.post_condition.clone(),
                ),
                _ => (Vec::new(), Vec::new(), Expr::Bool(true)),
            };
        // 2026-10-16 (term-semantics plan §1): the member's own post gates
        // its bare `term;` sites (saved/restored above/below like the
        // callable-txn state).
        self.fun.item_post = Some(member_post);
        // 2026-08-12 (Iterable protocol, slice 4): substitute the member's
        // PARAM types with the collection's concrete args (`List<Int>` init's
        // `val: T` → `val: Int`) — without it a wasm32 member body bound `val`
        // as the raw generic `T`, so adapt_to_i64 couldn't widen the i32 value
        // to the i64 collection slot (`store i64 <i32>` was invalid IR). The
        // receiver type is usually a MONO key (`List<Int>`), so parse the base
        // + args from the type name.
        let (recv_base, recv_args) = match &recv_reg.ty {
            crate::ast::Type::Applied(n, a) => (n.clone(), a.clone()),
            crate::ast::Type::Custom(n) => {
                if let Some((b, rest)) = n.split_once('<') {
                    let inner = rest.trim_end_matches('>');
                    let args: Vec<crate::ast::Type> = inner
                        .split(',')
                        .filter_map(|a| {
                            let a = a.trim();
                            if a == "Int" {
                                Some(crate::ast::Type::int())
                            } else if a == "Bool" {
                                Some(crate::ast::Type::bool_())
                            } else if a == "String" {
                                Some(crate::ast::Type::string())
                            } else if a == "Float" {
                                Some(crate::ast::Type::float())
                            } else if a == "Float64" {
                                Some(crate::ast::Type::float64())
                            } else {
                                None
                            }
                        })
                        .collect();
                    (b.to_string(), args)
                } else {
                    (n.clone(), Vec::new())
                }
            }
            _ => (String::new(), Vec::new()),
        };
        let recv_type_params = self
            .ctx
            .obj_type_params
            .get(&recv_base)
            .cloned()
            .unwrap_or_default();
        let recv_subst: std::collections::HashMap<String, crate::ast::Type> = recv_type_params
            .into_iter()
            .zip(recv_args.into_iter())
            .collect();
        let params: Vec<(String, crate::ast::Type)> = params
            .into_iter()
            .map(|(n, t)| {
                (
                    n.clone(),
                    crate::typechecker::substitute_type(&t, &recv_subst),
                )
            })
            .collect();
        // 2026-10-18 (net stack L2 review, BUGS.md): EXPLICIT-receiver member —
        // parameter 0 names the receiver (`sink: ByteBuf`, the bytes.bv
        // ByteSink required-method shape). The concrete MethodCall path builds
        // arg_regs from the WRITTEN args only (the receiver rides as
        // self_binding/self_prefix for IMPLICIT members' bare field names), so
        // bind the receiver register to the first parameter and shift the
        // written args after it — the same `me: Self` prepend the dyn arms
        // and the trait-conformance path already do. Arity disambiguation
        // mirrors the typechecker's `member_receiver_offset`: prepend only
        // when the first parameter is receiver-typed AND the counts say the
        // receiver is absent (arg_regs.len() + 1 == params.len()) — implicit
        // members (params.len() == arg_regs.len()) and callers that already
        // threaded the receiver are unchanged. Before this, `b.put_u8(7)`
        // bound `sink` ← the value arg and left `val` unbound (a bare `val`
        // load fell through to an undefined global `@val`); the typechecker
        // bug fixed in PR #21 kept this path unreachable via dot, which is
        // why the codegen half hid. Pooled receivers (prefix Some) have no
        // single address to hand a param (fields live in pool columns) —
        // that combination was never expressible before; fail loudly instead
        // of binding a row id as a pointer.
        let explicit_recv_param = params
            .first()
            .map(|(_, t)| match t {
                crate::ast::Type::Custom(n) => n.as_str() == "Self" || n == &recv_base,
                crate::ast::Type::Applied(n, _) => n == &recv_base,
                _ => false,
            })
            .unwrap_or(false);
        let arg_regs: Vec<(String, Type)> =
            if explicit_recv_param && arg_regs.len() + 1 == params.len() {
                let mut with_self = Vec::with_capacity(arg_regs.len() + 1);
                if let Some((prefix, row)) = &self_prefix {
                    // 2026-10-20 (obj-globals): a POOLED receiver has no single
                    // address in its columns — materialize a box from its row
                    // and pass that handle as the explicit receiver parameter
                    // (the same value-context rule as a defn argument). This
                    // was previously an unconditional panic, which seeding a
                    // top-level instance initializer (`b1 = b0.put_u8(0)`)
                    // exposed.
                    let boxed = self.box_pooled_instance_from_row(out, indent, prefix, row);
                    with_self.push((boxed.name, boxed.ty));
                } else {
                    with_self.push((recv_reg.name.clone(), recv_reg.ty.clone()));
                }
                with_self.extend(arg_regs.iter().cloned());
                with_self
            } else {
                arg_regs.to_vec()
            };
        for (i, (reg, rty)) in arg_regs.iter().enumerate() {
            if let Some((pname, pty)) = params.get(i) {
                // 2026-08-12 (slice 4): a String arg is bound as the PTR (the
                // "String in a register is a ptr" invariant) — the member body's
                // own stores (inner.data[len] = val) box it via adapt_to_i64.
                // The previous pre-boxing here (ptrtoint at the boundary) made
                // wasm32 DOUBLE-box (the store adapts again), producing
                // `ptrtoint ptr <i64 handle>`.
                // 2026-11-03: member parameters need the same physical-width
                // coercion as ordinary calls (boxed Bool/Char are i64).
                // Keep conversion centralized; retire with uniform call ABI.
                let argument = TypedRegister {
                    name: reg.clone(),
                    ty: rty.clone(),
                };
                // A generic receiver can itself be inside an unspecialized
                // callable. Its element parameter has no concrete ABI yet.
                // Bind the operand representation instead of coercing to
                // the fallback LLVM width of the abstract parameter.
                let param_ty = match pty {
                    Type::Custom(name)
                        if self
                            .ctx
                            .obj_type_params
                            .get(&recv_base)
                            .is_some_and(|names| names.contains(name))
                            && self
                                .ctx
                                .type_universe
                                .as_ref()
                                .and_then(|u| u.get(name))
                                .is_none() =>
                    {
                        rty
                    }
                    _ => pty,
                };
                let argument = self.coerce_register_value(out, indent, &argument, param_ty);
                self.fun.let_bindings.insert(pname.clone(), argument.name);
                self.fun
                    .let_binding_types
                    .insert(pname.clone(), param_ty.clone());
                self.fun
                    .let_original_types
                    .insert(pname.clone(), param_ty.clone());
            }
            let _ = rty;
        }
        // 2026-08-15 (coll grow-on-full, plan 2026-08-15-coll-loop-guard-
        // elimination): the frontend proved this (txn, coll) can never overflow
        // (its length stays below capacity across the firing sequence), so the
        // grow guard is dead and is stripped from the inlined push. The guard
        // is the push member's FIRST statement — `if len == cap { <grow> }` —
        // identified structurally. Sound: only stripped for pairs in
        // `ctx.coll_safe_txns` (the analysis never proves without a complete
        // bound); everywhere else the guard stays. The opaque resize call was
        // the queue_drain_idio 4.00x regression — removing it restores LLVM's
        // ability to if-convert the loop.
        let txn_name = self.fun.txn_name.clone();
        let base_type = type_name.split('<').next().unwrap_or(type_name).to_string();
        let proven = self
            .ctx
            .coll_safe_txns
            .contains(&(txn_name.clone(), base_type));
        let member_is_push =
            matches!(member, crate::ast::TopLevel::Definition(d) if d.name == "push");
        // 2026-08-16 (three-track Phase 2, D2 pre-grow): a local coll whose
        // Let-site emitted a pre-loop `EnsureCap#` (its (txn, coll_name) fact
        // is in ctx.coll_pregrow) also has a dead grow guard — cap == peak
        // means the guard's `len == cap` can never fire before the last (in
        // bounds) store. The coll handle register is the VALUE the name binds
        // to (not a state-column address), so reverse-locate the receiver
        // name from the current let bindings and check the per-NAME fact —
        // keying on the coll name (not the base type) keeps two local `Q`s in
        // one txn from sharing a strip.
        // 2026-10-01 (A1): the receiver's caller-local name was captured
        // BEFORE the binding maps were cleared for the body — the map no
        // longer holds caller locals here.
        let pregrown = member_is_push
            && recv_local_name
                .as_ref()
                .is_some_and(|n| self.ctx.coll_pregrow.contains_key(&(txn_name, n.clone())));
        let mut body = body;
        if (proven || pregrown) && member_is_push && body.first().is_some_and(is_grow_guard) {
            body.remove(0);
        }
        // 2026-11-01: inline member `term` returns a value, not a transaction
        // commit. Suppress intermediate DOM publication while preserving the
        // enclosing txn identity used by analysis proofs. Restore for nesting.
        // Retire with an explicit commit-boundary plan for every inline body.
        let saved_member_context = std::mem::replace(&mut self.fun.in_inline_member, true);
        // 2026-11-03: bare member terms must leave only this inline body.
        // Scope the exit label for nesting; never inherit a reactor abort.
        // Retire when inline calls have a shared value/void return plan.
        let member_exit = format!("member.exit.{}", self.fun.gen_reg().trim_start_matches('%'));
        let saved_member_exit = self.fun.inline_member_exit.replace(member_exit.clone());
        // 2026-11-23 (#152): the inlined body's reassigned locals are not in
        // the caller's AST, so the entry-block pre-declaration cannot see them
        // — declare them here, before the body's first statement.
        let saved_reassigned_lets = self.fun.reassigned_lets.clone();
        // 2026-12-27: an inlined member owns its lexical scopes. Letting
        // its declarations enter a caller guard duplicates member slots
        // and can restore member bindings into the caller at guard exit.
        let caller_guards = std::mem::take(&mut self.fun.guard_bindings);
        self.predeclare_inline_reassigned_lets(out, &body, indent);
        crate::backend::llvm::emit_stmt::emit_statement_sequence(self, out, &body, indent);
        self.fun.guard_bindings = caller_guards;
        self.fun.reassigned_lets = saved_reassigned_lets;
        if !self.fun.terminated {
            writeln!(out, "{indent}br label %{member_exit}").ok();
        }
        writeln!(out, "{member_exit}:").ok();
        self.fun.cur_block = Some(member_exit);
        self.fun.inline_member_exit = saved_member_exit;
        self.fun.in_inline_member = saved_member_context;
        self.fun.self_binding = saved;
        self.fun.self_prefix = saved_prefix;
        self.fun.destination_owner = saved_destination_owner;
        self.fun.let_bindings = saved_bindings;
        self.fun.let_binding_types = saved_types;
        self.fun.let_original_types = saved_orig;
        self.fun.last_val_temps = saved_lvt;
        self.fun.last_val_types = saved_lvt_types;
        self.fun.invalidate_state_value_cache();
        // 2026-09-24: cur_block intentionally NOT restored — see the removal
        // rationale above (block-tracking truth). The member body's end block
        // IS the live region; subsequent statements append there and every
        // phi pred citation (latch body_final, init_pred, match arm preds)
        // stays valid.
        self.fun.let_binding_allocas = saved_allocas;
        self.fun.foreach_break_labels = saved_break_labels;
        // 2026-08-13 (member term inside a callable txn): the member body's
        // `term X` must record member_result, NOT terminate the ENCLOSING txn.
        // With callable_txn_result left set, an inlined `op At` body (`term
        // inner.data[i]`) inside join_loop stored to %result + br post +
        // terminated=true, silently dropping join_loop's own `term result`.
        self.fun.callable_txn_result = saved_ctr;
        self.fun.callable_txn_post_label = saved_ctpl;
        self.fun.terminated = saved_terminated;
        self.fun.item_post = saved_item_post;
        let _ = v;
        // 2026-08-01 (D3): a defn member's `term` value is the call's result —
        // return it (the caller binds it). Otherwise fall back to a fresh
        // void register (side-effect members like push/pop have no result).
        if let Some((rname, rty)) = self.fun.member_result.take() {
            TypedRegister {
                name: rname,
                ty: rty,
            }
        } else {
            TypedRegister {
                name: self.fun.gen_reg(),
                ty: Type::void(),
            }
        }
    }

    fn emit_reflection(
        &mut self,
        out: &mut String,
        v: &str,
        recv: ExprView<'_>,
        target: &str,
        kind: ReflectKind,
        indent: &str,
    ) -> TypedRegister {
        let _ = v;
        // 2026-08-26 (async Phase D): `wire::Ready` — runtime readiness of an
        // event port (SPEC §9.5). Checked BEFORE emitting the receiver: a
        // wire binding has no value of its own to evaluate.
        if target == "Ready" {
            if let Some(wname) = recv.identifier() {
                let is_wire = self
                    .fun
                    .let_original_types
                    .get(wname)
                    .or_else(|| self.fun.let_binding_types.get(wname))
                    .map(|t| crate::backend::llvm::emit_stmt::is_event_type(t))
                    .unwrap_or(false);
                if is_wire {
                    if let Some(id_reg) = self.fun.let_bindings.get(wname).cloned() {
                        let r = self.fun.gen_reg();
                        let events_i = self.fun.gen_reg();
                        writeln!(
                            out,
                            "{indent}{events_i} = ptrtoint ptr @__briev_events to i64"
                        )
                        .ok();
                        let st = if self.ctx.defn_takes_state("briev_event_ready_impl") {
                            "ptr %state, "
                        } else {
                            ""
                        };
                        writeln!(out, "{indent}{r} = call i64 @briev_event_ready_impl({st}i64 {events_i}, i64 {id_reg})").ok();
                        let b = self.fun.gen_reg();
                        writeln!(out, "{indent}{b} = trunc i64 {r} to i8").ok();
                        return TypedRegister {
                            name: b,
                            ty: Type::Custom("Bool".to_string()),
                        };
                    }
                }
            }
        }
        let recv_reg = emit_view_expr(self, out, recv, indent);
        match (target, kind) {
            // 2026-08-09 (Phase 12, SPEC §19.3): `feature::Available` — a
            // compile-time descriptor reflect that folds to a runtime
            // briev_symbol_available(symbol) check for an `optional frgn`. The
            // receiver is the frgn's local name; its FOREIGN symbol is what
            // gets checked (the codegen resolves it via the frgn declaration).
            ("Available", _) => {
                let symbol = match recv.identifier() {
                    Some(n) => self
                        .ctx
                        .frgn_map
                        .get(n)
                        .cloned()
                        .map(|sig| sig.name)
                        .unwrap_or_else(|| n.to_string()),
                    None => String::new(),
                };
                // Emit the symbol as a stack NUL-terminated buffer (avoid the
                // pre-collected string-global pass, which runs before bodies).
                let buf = self.fun.gen_reg();
                let sym_bytes = symbol.as_bytes();
                writeln!(
                    out,
                    "{}{} = alloca i8, i64 {}",
                    indent,
                    buf,
                    sym_bytes.len() + 1
                )
                .ok();
                for (bi, b) in sym_bytes.iter().enumerate() {
                    let gep = self.fun.gen_reg();
                    writeln!(
                        out,
                        "{}{} = getelementptr i8, ptr {}, i64 {}",
                        indent, gep, buf, bi
                    )
                    .ok();
                    writeln!(
                        out,
                        "{}  store i8 {}, ptr {}, align 1",
                        indent, *b as i8, gep
                    )
                    .ok();
                }
                let nul = self.fun.gen_reg();
                writeln!(
                    out,
                    "{}{} = getelementptr i8, ptr {}, i64 {}",
                    indent,
                    nul,
                    buf,
                    sym_bytes.len()
                )
                .ok();
                writeln!(out, "{}  store i8 0, ptr {}, align 1", indent, nul).ok();
                let r = self.fun.gen_reg();
                writeln!(
                    out,
                    "{}{} = call i64 @briev_symbol_available(ptr {})",
                    indent, r, buf
                )
                .ok();
                let b = self.fun.gen_reg();
                writeln!(out, "{}{} = trunc i64 {} to i1", indent, b, r).ok();
                let c = self.fun.gen_reg();
                writeln!(out, "{}{} = zext i1 {} to i8", indent, c, b).ok();
                TypedRegister {
                    name: c,
                    ty: Type::bool_(),
                }
            }
            ("Size", ReflectKind::CompileTime) => {
                let count = self.vector_element_count(&recv_reg.ty);
                let r = self.fun.gen_reg();
                writeln!(out, "{}{} = add i64 0, {}", indent, r, count).ok();
                TypedRegister {
                    name: self.adapt_from_i64(out, indent, &r, &Type::int()),
                    ty: Type::int(),
                }
            }
            // 2026-08-14 (Boxed Cat, iterable-protocol §10.4, tri-partite rule):
            // runtime `::Size` is DELETED — the element count of a collection
            // is an operation, so its home is the `Count#` intrinsic, not a
            // reflection target (§6a of the 2026-08-14 plan). The typechecker
            // rejects runtime `::Size` as a kind error, but a precondition
            // (elaborate_expr bypass) can still reach codegen — emit a clean
            // compile error directing to `Count#`, never the old `len`-slot
            // heuristic and never a silent fallback. `::Size` (compile-time,
            // above) keeps the vector shape.
            ("Size", _) => {
                panic!(
                    "runtime reflection 'Size' is deleted — the element count of a collection \
                     is the `Count#` intrinsic (e.g. `Count#(items)`), not a reflection target \
                     (2026-08-14 §6a)"
                )
            }
            ("Bytes", _) => {
                // 2026-08-01 (B3): `x::Bytes` on a String → the `Bytes` prop
                // default = O(1) header read (byte length is the [0] length
                // prefix of the [len][bytes] buffer). For non-strings, the
                // compile-time type size.
                if self.is_string_operand(&recv_reg.ty) {
                    let r = self.fun.gen_reg();
                    writeln!(out, "{}{} = load i64, ptr {}", indent, r, recv_reg.name).ok();
                    return TypedRegister {
                        name: self.adapt_from_i64(out, indent, &r, &Type::int()),
                        ty: Type::int(),
                    };
                }
                // 2026-10-25: ABI headers are i64, but the declared Int is
                // target-width (i32 on wasm32). Adapt before comparison.
                let resolved = self.llvm_type(&recv_reg.ty);
                let sz = resolved
                    .strip_prefix('i')
                    .and_then(|bits| bits.parse::<u64>().ok())
                    .map(|bits| bits.div_ceil(8))
                    .unwrap_or_else(|| {
                        types::type_size(&recv_reg.ty, self.ctx.type_universe.as_ref())
                    });
                let r = self.fun.gen_reg();
                writeln!(out, "{}{} = add i64 0, {}", indent, r, sz).ok();
                TypedRegister {
                    name: self.adapt_from_i64(out, indent, &r, &Type::int()),
                    ty: Type::int(),
                }
            }
            ("Alignment", _) => {
                let align = self.type_alignment(&recv_reg.ty);
                let r = self.fun.gen_reg();
                writeln!(out, "{}{} = add i64 0, {}", indent, r, align).ok();
                TypedRegister {
                    name: self.adapt_from_i64(out, indent, &r, &Type::int()),
                    ty: Type::int(),
                }
            }
            ("StorageClass", _) => {
                // 2026-12-10 (type-facts plan, SPEC §17.2; Stage 2b): compile-time
                // answer -- what the compiler made of THIS value at this point.
                // Emitted as a constant, never a load. Watching it never changes
                // what the compiler chose (plan R3).
                //
                // The arms answer "may I free this?": HeapGrowable yes, Static no,
                // InlineFixed has no separate allocation, NotMaterialized has
                // nothing to free, Unknown must not be assumed.
                //
                // 2026-12-11 (measured, not assumed): a string literal is NOT
                // bare `.rodata` — the emitter materialises a heap copy
                // (`call ptr @malloc`, strategy Malloc), so a literal correctly
                // reports HeapGrowable and the program owns it. An earlier
                // revision special-cased literals to `Static`, which made the
                // direct form disagree with a bound local and lie about the
                // allocation. The literal branch is therefore GONE.
                //
                // A call result's provenance is the callee's contract and the
                // per-value reflection cannot see it, so it says Unknown. Only
                // the remaining case consults `alloc_strategies` — which is keyed
                // by REGISTER NAME and is the Rule 26 trap, so it is consulted
                // last, never first.
                use crate::analysis::coll_storage::primordial_ownership;
                use crate::analysis::coll_storage::{Ownership, StorageClassArm};
                let owns_heap = match &recv_reg.ty {
                    Type::Custom(n) | Type::Applied(n, _) | Type::Generic(n, _) => {
                        primordial_ownership(n) == Some(Ownership::Owned) || self.is_heap_coll(n)
                    }
                    _ => false,
                };
                let from_call = match recv {
                    ExprView::Ast(crate::ast::Expr::Call(..)) => true,
                    ExprView::Hir(e) => {
                        matches!(e.kind, crate::hir::expr::HirExprKind::Call { .. })
                    }
                    _ => false,
                };
                let arm = if from_call {
                    // The callee's contract decides; the per-value reflection
                    // cannot see it here, so it says Unknown rather than guessing.
                    StorageClassArm::Unknown
                } else {
                    match self.fun.alloc_strategies.get(&recv_reg.name) {
                        Some(crate::backend::llvm::AllocStrategy::Alloca)
                        | Some(crate::backend::llvm::AllocStrategy::Inline) => {
                            StorageClassArm::InlineFixed
                        }
                        Some(_) => StorageClassArm::HeapGrowable,
                        None if !owns_heap => StorageClassArm::InlineFixed,
                        None => StorageClassArm::Static,
                    }
                };
                if std::env::var("BRIEV_SC_DEBUG").is_ok() {
                    eprintln!(
                        "[sc] reg={} ty={:?} strat={:?} call={} arm={:?}",
                        recv_reg.name,
                        recv_reg.ty,
                        self.fun.alloc_strategies.get(&recv_reg.name),
                        from_call,
                        arm
                    );
                }
                let r = self.fun.gen_reg();
                writeln!(out, "{}{} = add i64 0, {}", indent, r, arm.number()).ok();
                TypedRegister {
                    name: self.adapt_from_i64(out, indent, &r, &Type::int()),
                    ty: Type::int(),
                }
            }
            ("Ptr", _) => {
                // x::Ptr ≡ &x — reuse the address-of path.
                match recv {
                    ExprView::Ast(e) => {
                        let ptr_tmp = self.fun.gen_reg();
                        self.emit_expr_inner(
                            out,
                            &ptr_tmp,
                            &Expr::AddrOf(Box::new(e.clone())),
                            indent,
                        )
                    }
                    ExprView::Hir(h) => {
                        // Native address-of dispatch (same shape as
                        // `emit_hir_expr`'s AddrOf arm): the receiver is
                        // lossless (caller gate), so the operand path's
                        // reconstruct fallback cannot fire mid-emission.
                        let addrof = crate::hir::expr::HirExpr {
                            id: h.id,
                            span: h.span.clone(),
                            ty: None,
                            kind: crate::hir::expr::HirExprKind::AddrOf(Box::new(h.clone())),
                        };
                        self.emit_hir_operand(out, &addrof, indent)
                            .expect("lossless AddrOf receiver")
                    }
                }
            }
            ("Length", _) => match &recv_reg.ty {
                Type::Vector(_, _) => {
                    let count = self.vector_element_count(&recv_reg.ty);
                    let r = self.fun.gen_reg();
                    writeln!(out, "{}{} = add i64 0, {}", indent, r, count).ok();
                    TypedRegister {
                        name: self.adapt_from_i64(out, indent, &r, &Type::int()),
                        ty: Type::int(),
                    }
                }
                // 2026-08-12 (Iterable protocol): `x::Length` on a String is
                // the STORED byte count — the [len] header of the
                // [len][bytes] handle (O(1), no scan). The UTF8 CHARACTER
                // count is the `CharCount#` intrinsic (a computed scan; SPEC
                // §17.1/§17.3).
                ty if self.is_string_operand(ty) => {
                    let full = self.fun.gen_reg();
                    writeln!(out, "{}{} = load i64, ptr {}", indent, full, recv_reg.name).ok();
                    let hw = format!("i{}", self.ctx.int_bits);
                    let r = if hw == "i64" {
                        full
                    } else {
                        let narrow = self.fun.gen_reg();
                        writeln!(out, "{}{} = trunc i64 {} to {}", indent, narrow, full, hw).ok();
                        narrow
                    };
                    TypedRegister {
                        name: r,
                        ty: Type::int(),
                    }
                }
                // 2026-08-06 (Phase 7): `x::Length` on a Blob — the byte length
                // is the [len] header of the [len][bytes] handle (O(1), no
                // codepoint scan). Data values are ptr handles like Strings.
                ty if matches!(ty, Type::Custom(n) if n == "Blob") => {
                    let full = self.fun.gen_reg();
                    writeln!(out, "{}{} = load i64, ptr {}", indent, full, recv_reg.name).ok();
                    let hw = format!("i{}", self.ctx.int_bits);
                    let r = if hw == "i64" {
                        full
                    } else {
                        let narrow = self.fun.gen_reg();
                        writeln!(out, "{}{} = trunc i64 {} to {}", indent, narrow, full, hw).ok();
                        narrow
                    };
                    TypedRegister {
                        name: r,
                        ty: Type::int(),
                    }
                }
                // 2026-08-04 (compiler-in-Briev): a String value boxed to an
                // i64 HANDLE at a call/binding boundary (String param, frgn
                // result) is typed Custom("Int")/Int here — the physical value
                // is still the [len][bytes] pointer. Recover the semantic type
                // from the binding (the let's declared type) and inttoptr the
                // handle before the byte-header read. 2026-08-12: `::Length` is
                // the STORED byte count; `CharCount#` is the char scan.
                other if self.is_semantic_string_ident(recv.identifier(), &recv_reg) => {
                    let p = self.string_ptr(out, indent, &recv_reg);
                    let full = self.fun.gen_reg();
                    writeln!(out, "{}{} = load i64, ptr {}", indent, full, p).ok();
                    let hw = format!("i{}", self.ctx.int_bits);
                    let r = if hw == "i64" {
                        full
                    } else {
                        let narrow = self.fun.gen_reg();
                        writeln!(out, "{}{} = trunc i64 {} to {}", indent, narrow, full, hw).ok();
                        narrow
                    };
                    TypedRegister {
                        name: r,
                        ty: Type::int(),
                    }
                }
                // 2026-08-15 (coll plan §3.4.6): `x::Length` on a `coll` type
                // is the compiler-owned stored length. `coll obj`: the hidden
                // `len` slot (offset 16 of [data, cap, len]). `coll struct`
                // (fixed T[N]): the array element count N (a compile-time
                // constant). O(1), SPEC §17.1.
                other if self.is_coll_type(&recv_reg.ty) => {
                    let coll_base = match &recv_reg.ty {
                        Type::Custom(n) | Type::Applied(n, _) => n.as_str(),
                        _ => "",
                    };
                    match self.ctx.coll_storage.get(coll_base) {
                        Some(crate::backend::llvm::coll_scaffold::CollStorage::InlineFixed) => {
                            // N from the T[N] sequence member's dim.
                            let n = self.coll_fixed_length(&recv_reg.ty);
                            let r = self.fun.gen_reg();
                            writeln!(out, "{}{} = add i64 0, {}", indent, r, n).ok();
                            TypedRegister {
                                name: r,
                                ty: Type::int(),
                            }
                        }
                        _ => {
                            let p = self.fun.gen_reg();
                            let gep = self.fun.gen_reg();
                            let full = self.fun.gen_reg();
                            // Collection handles are target-width on wasm32;
                            // the hidden len slot remains an i64 header.
                            self.emit_inttoptr(out, indent, &p, &recv_reg.name);
                            writeln!(
                                out,
                                "{}{} = getelementptr i8, ptr {}, i64 16",
                                indent, gep, p
                            )
                            .ok();
                            writeln!(out, "{}{} = load i64, ptr {}", indent, full, gep).ok();
                            let r = self.adapt_from_i64(out, indent, &full, &Type::int());
                            TypedRegister {
                                name: r,
                                ty: Type::int(),
                            }
                        }
                    }
                }
                other => panic!(
                    "runtime reflection target 'Len' on '{:?}' (reg ty {:?}) has no codegen yet (Phase-1b boundary)",
                    recv, recv_reg.ty
                ),
            },
            // 2026-08-14 (boundary plan, SPEC §17.3): the `::Absolute` codegen
            // arm was REMOVED — the typechecker rejects it as an unknown
            // target (abs is the `Abs#` intrinsic). The catch-all below panics
            // if it ever reaches codegen, so no reflection emission remains.
            // 2026-08-06 (Phase 8): `x::Type` — a frozen descriptor = the
            // protocol category code (Int=0, Float=1, Bool=2, Char=3, Bits=4,
            // Product=5, Sum=6, Ref=7, Closure=8, Void=9), matching the
            // interpreter's reflect_type_code (rule #4 parity). A single
            // constant — no globals, no address acquisition.
            ("Type", _) => {
                let code = self.type_category_code(&recv_reg.ty);
                let r = self.fun.gen_reg();
                writeln!(out, "{}{} = add i64 0, {}", indent, r, code).ok();
                TypedRegister {
                    name: self.adapt_from_i64(out, indent, &r, &Type::int()),
                    ty: Type::int(),
                }
            }
            // 2026-08-14 (boundary plan): `x::Element` — a frozen descriptor =
            // the ELEMENT type's category code, folded exactly like `::Type`
            // (the typechecker already proved iterability + derived the element
            // single-source; this only materializes the code). A constant, no
            // globals, no runtime code.
            ("Element", _) => {
                let elem_ty = self.reflect_element_type(&recv_reg.ty);
                let code = self.type_category_code(&elem_ty);
                let r = self.fun.gen_reg();
                writeln!(out, "{}{} = add i64 0, {}", indent, r, code).ok();
                TypedRegister {
                    name: self.adapt_from_i64(out, indent, &r, &Type::int()),
                    ty: Type::int(),
                }
            }
            _ => panic!(
                "reflection '{}' with kind '{:?}' reached codegen without emission",
                target, kind
            ),
        }
    }

    /// Physical width of a handle register, falling back to the target word.
    ///
    /// 2026-11-24 (BUGS.md wasm32 width class): an `inttoptr` requires its
    /// declared source width to match the value exactly — an i64 box load is
    /// not implicitly narrower. Handle producers record their width
    /// (`reg_value_ll`); consult it, and keep the pre-existing target-word
    /// assumption when it is unknown, so this can only fix, never invent.
    ///
    /// 2026-11-28 (wasm32 width-channel completion): before asking the record,
    /// harvest the emitted text. The harvester is the one recorder that cannot
    /// forget — it IS the emission — so a `load i64, ptr %slot` already written
    /// into `out` is visible to the very next consumer in this body, which is
    /// exactly the ordering LLVM text guarantees (definitions precede uses).
    pub(super) fn value_width_or_target_width(&mut self, out: &str, reg: &str) -> String {
        self.harvest_emitted_widths(out);
        self.fun
            .value_llvm_ty
            .get(reg)
            .cloned()
            .unwrap_or_else(|| format!("i{}", self.ctx.int_bits))
    }

    /// Narrow a handle register to its native width before an `inttoptr`.
    ///
    /// 2026-11-24 (BUGS.md wasm32 width class): state slots are documented as
    /// i64 (`push_field_type`), so a handle read out of a slot arrives boxed
    /// while its native SSA form is the target word — and `inttoptr` requires
    /// the declared source width to MATCH the value exactly (an i64 box is not
    /// implicitly narrower). Truncate when the register was recorded wider;
    /// leave everything else untouched, so 64-bit builds and unknown registers
    /// keep their existing behaviour exactly.
    fn narrow_handle_to_target_width(
        &mut self,
        out: &mut String,
        indent: &str,
        reg: &str,
    ) -> String {
        let target = format!("i{}", self.ctx.int_bits);
        match self.fun.value_llvm_ty.get(reg).cloned() {
            Some(width) if width != target && width.starts_with('i') && target.starts_with('i') => {
                self.convert_int_width(out, indent, reg, &width, &target)
                    .unwrap_or_else(|| reg.to_string())
            }
            _ => reg.to_string(),
        }
    }

    pub(super) fn vector_element_count(&self, ty: &Type) -> u64 {
        match ty {
            Type::Vector(_, dims) => dims
                .iter()
                .map(|dim| self.vector_dimension_extent(dim).unwrap_or(1) as u64)
                .product(),
            _ => 1,
        }
    }

    /// 2026-08-06 (Phase 8): the `x::Type` frozen-descriptor category code.
    /// MUST match interpreter::reflect_type_code (rule #4 parity).
    fn type_category_code(&self, ty: &Type) -> i64 {
        if self.is_string_operand(ty) || matches!(ty, Type::Bits(_)) {
            return 4;
        }
        match ty {
            Type::Custom(n)
                if n == "Float" || n == "Float64" || n == "Double" || n == "Float32" =>
            {
                1
            }
            Type::Custom(n) if n == "Bool" || n == "UInt8" || n == "Int8" => 2,
            Type::Custom(n) if n == "Char" || n == "Byte" => 3,
            Type::Ptr(_) | Type::PtrConst(_) | Type::Slice { .. } | Type::LayoutPtr(_) => 7,
            Type::Custom(n) if self.ctx.struct_types.contains_key(n) => 5,
            _ => 0,
        }
    }

    /// 2026-08-14 (boundary plan): the ELEMENT type of a `x::Element` receiver,
    /// folded from the receiver's static type. Mirrors the typechecker's
    /// `resolve_element_type` (single-source proof form, rule #4 parity): a
    /// `String` operand → `Char` (frozen protocol fact), a Tier-2/1 type → the
    /// read op's return substituted with the concrete generic args, a vector →
    /// the inner type. The typechecker already validated iterability before
    /// codegen, so a None here is an internal inconsistency, not a user error.
    fn reflect_element_type(&self, ty: &Type) -> Type {
        use crate::ast::TopLevel;
        if self.is_string_operand(ty) {
            return Type::Custom("Char".to_string());
        }
        if let Type::Vector(inner, _) = ty {
            return (**inner).clone();
        }
        let base = match ty {
            Type::Custom(n) | Type::Applied(n, _) => n.clone(),
            _ => return Type::int(),
        };
        let members = self.ctx.obj_members.get(&base).cloned().unwrap_or_default();
        let at = members.iter().find_map(|m| match m {
            TopLevel::TypeDefOperator(d) if d.name == "At" => Some(d),
            _ => None,
        });
        let current = at.or_else(|| {
            members.iter().find_map(|m| match m {
                TopLevel::TypeDefOperator(d) if d.name == "Current" => Some(d),
                _ => None,
            })
        });
        let Some(read) = current else {
            return Type::int();
        };
        let Some(raw) = read
            .output_type
            .as_ref()
            .and_then(|o| o.all_types().into_iter().next())
        else {
            return Type::int();
        };
        let args = match ty {
            Type::Applied(_, a) => a.clone(),
            _ => Vec::new(),
        };
        let params = self
            .ctx
            .obj_type_params
            .get(&base)
            .cloned()
            .unwrap_or_default();
        let subst: std::collections::HashMap<String, Type> = params.into_iter().zip(args).collect();
        crate::typechecker::substitute_type(&raw, &subst)
    }

    /// 2026-07-31: Alignment of a type in bytes (compile-time reflection).
    fn type_alignment(&self, ty: &Type) -> u64 {
        match ty {
            Type::Ptr(_) => 8,
            Type::Vector(inner, _) => self.type_alignment(inner),
            Type::Custom(s) => match s.as_str() {
                "Int" | "Int64" | "Float64" | "String" | "Ptr" => 8,
                "Int32" | "Float" => 4,
                "Int16" => 2,
                "Int8" | "Bool" | "Char" | "Byte" => 1,
                _ => 8,
            },
            _ => 8,
        }
    }

    // 2026-07-24: Struct array list literal — detect when all elements
    // are struct literals of the same C-compatible struct type.
    fn detect_struct_list(&self, exprs: &[Expr]) -> Option<String> {
        if exprs.is_empty() {
            return None;
        }
        let mut common_type: Option<&str> = None;
        for expr in exprs {
            match expr {
                Expr::StructLiteral { type_name, .. } => match common_type {
                    None => {
                        if self.ctx.struct_types.contains_key(type_name) {
                            common_type = Some(type_name.as_str());
                        } else {
                            return None;
                        }
                    }
                    Some(t) => {
                        if type_name != t {
                            return None;
                        }
                    }
                },
                _ => return None,
            }
        }
        common_type.map(|s| s.to_string())
    }

    // 2026-07-24: Struct array list codegen — emit a contiguous stack array
    // for a list literal whose elements are all struct literals of the same
    // known struct type. Used by bridge code for C-compatible method tables.
    pub(crate) fn emit_struct_array(
        &mut self,
        out: &mut String,
        v: &str,
        exprs: &[Expr],
        elem_type_name: &str,
        indent: &str,
    ) -> TypedRegister {
        let elem_size = self.struct_type_size(elem_type_name);
        let count = exprs.len() as u64;
        let total_size = elem_size * count;

        let alloca_reg = self.fun.gen_reg();
        // 2026-08-13 (reactor fix): inside a reactor loop body the alloca is
        // deferred to the loop PREHEADER (flush_pending_struct_allocas) — an
        // alloca in the loop makes clang -O3 peel the loop and emit a bogus
        // exit assumption (the node fires once). Elsewhere it stays inline.
        if self.fun.defer_struct_allocas {
            self.fun.pending_struct_allocas.push(format!(
                "{}  {} = alloca i8, i64 {}",
                indent, alloca_reg, total_size
            ));
        } else {
            writeln!(
                out,
                "{}  {} = alloca i8, i64 {}",
                indent, alloca_reg, total_size
            )
            .ok();
        }

        for (i, expr) in exprs.iter().enumerate() {
            let Expr::StructLiteral {
                type_name,
                fields,
                specs: _,
            } = expr
            else {
                continue;
            };
            let base_offset = (i as u64) * elem_size;
            for (field_name, field_expr) in fields {
                let fr = self.fun.gen_reg();
                let val = self.emit_expr_inner(out, &fr, field_expr, indent);
                let field_offset = self.lookup_field_offset(type_name, field_name);
                let offset = base_offset + field_offset;
                let ptr_reg = self.fun.gen_reg();
                writeln!(
                    out,
                    "{}  {} = getelementptr i8, ptr {}, i64 {}",
                    indent, ptr_reg, alloca_reg, offset
                )
                .ok();
                // 2026-08-13 (Phase 5): an `atomic` array element field is
                // written with an atomic store (before the packed path).
                if let Some(ordering) = self.atomic_field_ordering(type_name, field_name) {
                    // 2026-11-28 (RC1): the slot spelling is the record when
                    // the value carries one — an i64-recorded handle in an
                    // i32-Int field store spelled i32 over an i64 register
                    // (spsc_smoke atomic field).
                    self.harvest_emitted_widths(out);
                    let alt = if let Some(w) = self
                        .fun
                        .value_llvm_ty
                        .get(&val.name)
                        .filter(|w| w.starts_with('i'))
                    {
                        w.clone()
                    } else if matches!(val.ty, Type::Ptr(_)) {
                        format!("i{}", self.ctx.int_bits)
                    } else {
                        self.llvm_type(&val.ty)
                    };
                    let asz = types::type_size(&val.ty, self.ctx.type_universe.as_ref()).max(1);
                    let store_val =
                        self.ensure_typed_value(out, indent, &alt, &val.name, Some(val.ty.clone()));
                    writeln!(
                        out,
                        "{}  store atomic {} {}, ptr {} {}, align {}",
                        indent, alt, store_val, ptr_reg, ordering, asz
                    )
                    .ok();
                    continue;
                }
                // 2026-08-13 (pack): packed elements store field bit-slices.
                if let Some(pf) = self.packed_field(type_name, field_name) {
                    out.push_str(&self.emit_packed_field_store(indent, &ptr_reg, &pf, &val));
                    continue;
                }
                if val.ty == Type::int() && self.is_ptr_field(type_name, field_name) {
                    let conv = self.fun.gen_reg();
                    writeln!(
                        out,
                        "{}  {} = inttoptr i64 {} to ptr",
                        indent, conv, val.name
                    )
                    .ok();
                    writeln!(out, "{}  store ptr {}, ptr {}", indent, conv, ptr_reg).ok();
                } else {
                    let field_ty = self
                        .struct_field_type(type_name, field_name)
                        .unwrap_or_else(|| val.ty.clone());
                    let field_indent = format!("{indent}  ");
                    if !matches!(field_ty, Type::Vector(..))
                        || !self.store_fixed_array_value(
                            out,
                            &field_indent,
                            FixedArrayStoreValue {
                                value: &val,
                                array_ty: &field_ty,
                                destination: &ptr_reg,
                            },
                        )
                    {
                        let fty = self.llvm_type(&val.ty);
                        writeln!(
                            out,
                            "{}  store {} {}, ptr {}",
                            indent, fty, val.name, ptr_reg
                        )
                        .ok();
                    }
                }
            }
        }

        let result = self.fun.gen_reg();
        let hw = format!("i{}", self.ctx.int_bits);
        writeln!(
            out,
            "{}  {} = ptrtoint ptr {} to {}",
            indent, result, alloca_reg, hw
        )
        .ok();
        self.fun
            .struct_literal_allocas
            .insert(result.clone(), alloca_reg.clone());
        TypedRegister {
            name: result,
            ty: Type::Custom(elem_type_name.to_string()),
        }
    }

    /// Look up the byte offset of a field in a struct definition.
    /// Get the fields of a struct type from the type universe or struct_types.
    /// 2026-07-24: Falls back to struct_types (registration pass) when the
    /// type universe is unavailable (common in test environments).
    pub(super) fn get_struct_fields(&self, type_name: &str) -> Option<&[(String, Type)]> {
        // 2026-08-12 (slice 4, wasm32 maze): a MONO key (`ListBuffer<Int>`)
        // must prefer the SUBSTITUTED struct_types — the universe holds the
        // generic base fields (`Ptr<T>`), which leak the raw type param into
        // wasm32 width resolution (`inner.data` resolved to `Ptr<T>`, so the
        // element width couldn't be derived and the load stayed i64).
        if type_name.contains('<') {
            return self.ctx.struct_types.get(type_name).map(|v| v.as_slice());
        }
        // Try type universe first (production path, has precise types)
        if let Some(ref u) = self.ctx.type_universe {
            if let Some(info) = u.types.get(type_name) {
                if !info.fields.is_empty() {
                    return Some(&info.fields);
                }
            }
        }
        // Fall back to struct_types (set during registration, always available)
        self.ctx.struct_types.get(type_name).map(|v| v.as_slice())
    }

    /// 2026-11-07: obj fields contain handles, not nested object images. Derive
    /// their width from the same target carrier as field loads/stores; using
    /// image bytes overlaps following fields when a nested image is smaller.
    /// Retire this distinction only when destination layouts own field storage.
    pub(crate) fn field_storage_size(&self, ty: &Type) -> u64 {
        let base = match ty {
            Type::Custom(name) | Type::Applied(name, _) => Some(name),
            _ => None,
        };
        if base.is_some_and(|name| self.ctx.obj_types.contains(name)) {
            return u64::from(self.ctx.int_bits).div_ceil(8);
        }
        types::type_size(ty, self.ctx.type_universe.as_ref())
    }

    /// The LLVM type of a STORAGE SLOT holding one value of `ty`.
    ///
    /// 2026-12-01 (issue #194): a slot is not the same question as a register.
    /// `llvm_type` answers the FFI/ABI spelling — `ptr` for a StaticStruct — but
    /// an inline aggregate's VALUE is a boxed-word handle (Golden Rule 26), so a
    /// slot declared from `llvm_type` was a pointer-shaped slot holding an
    /// integer handle, and reading it back produced a `ptr` that every consumer
    /// then tried to `inttoptr`.
    pub(crate) fn value_slot_llvm_type(&self, ty: &Type) -> String {
        if self.inline_struct_bytes(ty).is_some() {
            return crate::backend::llvm::context::BOXED_WORD.to_string();
        }
        self.llvm_type(ty)
    }

    /// Compute total byte size of a struct type from its fields.
    /// 2026-07-24: Falls back to struct_types when universe unavailable.
    /// 2026-08-13 (pack): a packed struct is bit-granular even in the fallback
    /// — Σ type_size over-counts sub-byte fields (Bits(12)+Bits(4) is 3 bytes
    /// as type_sizes, 2 bytes packed).
    pub(crate) fn struct_type_size(&self, type_name: &str) -> u64 {
        // Try type universe first
        if let Some(ref u) = self.ctx.type_universe {
            if let Some(info) = u.types.get(type_name) {
                if info.bytes > 0 {
                    return info.bytes;
                }
            }
        }
        // Fall back: compute from struct_types fields
        if self.ctx.packed_structs.contains(type_name) {
            if let Some(fields) = self.ctx.struct_types.get(type_name) {
                return crate::type_universe::packed_bytes(fields, self.ctx.type_universe.as_ref());
            }
        }
        // 2026-08-13 (Phase 6): a union's storage is its largest field.
        if self.ctx.unions.contains(type_name) {
            if let Some(fields) = self.ctx.struct_types.get(type_name) {
                return fields
                    .iter()
                    .map(|(_, ty)| self.field_storage_size(ty))
                    .max()
                    .unwrap_or(0);
            }
        }
        self.ctx
            .struct_types
            .get(type_name)
            .map(|fields| {
                fields
                    .iter()
                    .map(|(_, ty)| self.field_storage_size(ty))
                    .sum()
            })
            .unwrap_or(8)
    }

    /// 2026-07-24: Computes offsets from field types (pack=1).
    /// 2026-11-07: field_storage_size replaces image-size summation for obj
    /// handles; scalar fields retain the original type_size calculation.
    /// Previously used simplified i*8 which was wrong for mixed-size fields.
    /// 2026-08-13 (pack): a packed struct's byte offset comes from the shared
    /// packed-layout authority (`src/type_universe/packed.rs`) — Σ type_size
    /// over-counts sub-byte fields, while whole-byte packed fields land on
    /// identical offsets as before. The returned byte is where the field's
    /// covering byte region starts (`PackedField.byte`); sub-byte reads/writes
    /// slice from there.
    pub(crate) fn lookup_field_offset(&self, type_name: &str, field_name: &str) -> u64 {
        // 2026-08-13 (Phase 6): a union's fields all overlay at offset 0.
        if self.ctx.unions.contains(type_name) {
            return 0;
        }
        if self.ctx.packed_structs.contains(type_name) {
            return self
                .packed_field(type_name, field_name)
                .map_or(0, |pf| pf.byte);
        }
        if let Some(fields) = self.get_struct_fields(type_name) {
            let mut offset = 0u64;
            for (fname, ftype) in fields {
                if fname == field_name {
                    return offset;
                }
                offset += self.field_storage_size(ftype);
            }
        }
        0
    }

    /// 2026-08-13 (reactor fix): write the deferred struct-literal allocas
    /// into the output at the caller's chosen point (function entry or loop
    /// preheader). The allocas precede the buffered body textually (SSA
    /// dominance) but sit OUTSIDE any loop (clang -O3 peel hazard).
    pub(super) fn flush_pending_struct_allocas(&mut self, out: &mut String) {
        let allocas = std::mem::take(&mut self.fun.pending_struct_allocas);
        for line in allocas {
            writeln!(out, "{}", line).ok();
        }
    }

    /// 2026-08-13 (Phase 5): whether a struct field is declared `atomic`.
    /// Keyed `<type>.<field>` (registration populated the map from the
    /// parser's structured `atomic_fields` carrier). Returns the LLVM ordering
    /// string ("seq_cst", "monotonic", "acquire", "release", "acq_rel") if
    /// atomic — resolved eagerly to `&'static str` so callers never hold a
    /// borrow into `self.ctx` across mutation.
    pub(crate) fn atomic_field_ordering(
        &self,
        type_name: &str,
        field_name: &str,
    ) -> Option<&'static str> {
        self.ctx
            .atomic_fields
            .get(&format!("{}.{}", type_name, field_name))
            .map(|s| ordering_to_llvm(s))
    }

    /// 2026-08-13 (pack, layout-keywords plan Phase 2): the packed slice for
    /// one field, or None when the struct is not packed. The single authority
    /// for slice derivation (`packed_field_offsets`) consumed by every field
    /// load/store site in codegen — never recompute offsets inline.
    pub(crate) fn packed_field(
        &self,
        type_name: &str,
        field_name: &str,
    ) -> Option<crate::type_universe::PackedField> {
        if !self.ctx.packed_structs.contains(type_name) {
            return None;
        }
        let fields = self.get_struct_fields(type_name)?;
        let endian = self.struct_endian(type_name);
        let endian = endian.as_deref();
        crate::type_universe::packed_field_offsets(fields, endian, self.ctx.type_universe.as_ref())
            .into_iter()
            .find(|p| p.name == field_name)
    }

    /// 2026-08-13: the declared bit order (`spec Endian` metadata) surfaced
    /// from the registered universe. Absent or `Target` → native (the packed
    /// helper treats both as little-endian).
    pub(crate) fn struct_endian(&self, type_name: &str) -> Option<String> {
        self.ctx
            .type_universe
            .as_ref()?
            .get(type_name)
            .and_then(|r| match r.properties.get("endian") {
                Some(crate::ast::PropertyValue::Identifier(s)) => Some(s.clone()),
                _ => None,
            })
    }

    /// 2026-08-13 (pack, rule-19 validated): emit a loaded field's bit-slice
    /// from the struct byte image — covered load (i{cov*8}, align 1) → endian
    /// byte-reversal (BE only) → right-shift → truncate to i{bits}. Whole-byte
    /// fields (shift 0, bits == cov*8) reduce to a plain aligned load, so
    /// packed whole-byte structs keep the byte-offset GEP + load native path.
    /// Returns the register holding an i{bits} value. A zero-width field is
    /// padding; its read yields the i8 constant 0 (no legal i0 value exists).
    pub(crate) fn emit_packed_field_load(
        &mut self,
        out: &mut String,
        indent: &str,
        base_ptr: &str,
        pf: &crate::type_universe::PackedField,
    ) -> String {
        if pf.bits == 0 {
            let r = self.fun.gen_reg();
            writeln!(out, "{}{} = or i8 0, 0", indent, r).ok();
            return r;
        }
        let w = pf.cov * 8;
        let raw = self.fun.gen_reg();
        writeln!(
            out,
            "{}{} = load i{}, ptr {}, align 1",
            indent, raw, w, base_ptr
        )
        .ok();
        // Whole-byte field: the raw load IS the value.
        if pf.shift == 0 && pf.bits == w {
            return raw;
        }
        // Big-endian: bytes arrive little-endian from the address order; the
        // field sits at the TOP of the covered region, so mirror the bytes.
        let mut x = raw;
        if pf.endian == crate::type_universe::EndianKind::Big && pf.cov > 1 {
            x = self.emit_byte_reverse(out, indent, &x, pf.cov);
        }
        if pf.shift > 0 {
            let s = self.fun.gen_reg();
            writeln!(out, "{}{} = lshr i{} {}, {}", indent, s, w, x, pf.shift).ok();
            x = s;
        }
        let r = self.fun.gen_reg();
        writeln!(out, "{}{} = trunc i{} {} to i{}", indent, r, w, x, pf.bits).ok();
        r
    }

    /// 2026-08-13 (pack): mirror the byte order of a cov-byte integer that
    /// was loaded little-endian from address order — Big-endian fields sit at
    /// the TOP of their covered region. cov ≤ 8; a middle byte (odd cov)
    /// needs no move and is OR'd as-is.
    pub(crate) fn emit_byte_reverse(
        &mut self,
        out: &mut String,
        indent: &str,
        v: &str,
        cov: u64,
    ) -> String {
        let w = cov * 8;
        let mut acc: Option<String> = None;
        for k in 0..cov {
            let lane = self.fun.gen_reg();
            let lane_mask: u64 = 0xFFu64 << (8 * k as usize);
            writeln!(out, "{}{} = and i{} {}, {}", indent, lane, w, v, lane_mask).ok();
            let src = 8 * k as i64;
            let dst = 8 * (cov - 1 - k) as i64;
            let placed = if src == dst {
                lane
            } else {
                let s = self.fun.gen_reg();
                if src < dst {
                    writeln!(out, "{}{} = shl i{} {}, {}", indent, s, w, lane, dst - src).ok();
                } else {
                    writeln!(out, "{}{} = lshr i{} {}, {}", indent, s, w, lane, src - dst).ok();
                }
                s
            };
            acc = Some(match acc {
                None => placed,
                Some(a) => {
                    let r = self.fun.gen_reg();
                    writeln!(out, "{}{} = or i{} {}, {}", indent, r, w, a, placed).ok();
                    r
                }
            });
        }
        acc.expect("cov >= 1")
    }

    /// 2026-08-13 (pack): bit-insert store of a field value into the packed
    /// byte image at `base_ptr` (the field's covering region start). Covers
    /// whole-byte fields (plain aligned store of the adapted i{bits} value)
    /// and sub-byte fields (load-modify-store: clear the field's span in the
    /// covered integer, insert the shifted value, write back). Zero-width
    /// fields are padding — nothing to store. Returns the emitted IR block;
    /// the caller appends it to its output buffer.
    pub(crate) fn emit_packed_field_store(
        &mut self,
        indent: &str,
        base_ptr: &str,
        pf: &crate::type_universe::PackedField,
        val: &TypedRegister,
    ) -> String {
        let mut out = String::new();
        let w = pf.cov * 8;
        // Adapt the value register to the covering width i{w}: `Bits<N>` (both
        // AST forms) is i{N} (zext when N < w), an `Int` is i64 (trunc).
        let src = if let Some(n) = crate::type_universe::bits_width(&val.ty) {
            n
        } else {
            let lt = self.llvm_type(&val.ty);
            lt.trim_start_matches('i')
                .parse::<u64>()
                .unwrap_or(self.ctx.int_bits as u64)
        };
        let mut v = if src == w {
            val.name.clone()
        } else if src < w {
            let r = self.fun.gen_reg();
            writeln!(
                out,
                "{}{} = zext i{} {} to i{}",
                indent, r, src, val.name, w
            )
            .ok();
            r
        } else {
            let r = self.fun.gen_reg();
            writeln!(
                out,
                "{}{} = trunc i{} {} to i{}",
                indent, r, src, val.name, w
            )
            .ok();
            r
        };
        if pf.shift == 0 && pf.bits == w {
            writeln!(
                out,
                "{}store i{} {}, ptr {}, align 1",
                indent, w, v, base_ptr
            )
            .ok();
            return out;
        }
        if pf.bits == 0 {
            return out; // padding
        }
        // 2026-08-13: mask the value to the field's width before insertion —
        // a packed store drops the upper bits by definition (the field's
        // declared width is its value domain). This also compensates the
        // casting graph's identity `Int → Bits<N>` lane, which leaves
        // out-of-range values untruncated for sub-byte widths (BUGS.md).
        if pf.bits < 64 {
            let mask: u64 = (1u64 << pf.bits) - 1;
            let m = self.fun.gen_reg();
            writeln!(out, "{}{} = and i{} {}, {}", indent, m, w, v, mask).ok();
            v = m;
        }
        let mshift: u64 = if pf.bits == 64 {
            0u64.wrapping_sub(0) // field spans the full word — no mask holes
        } else {
            ((1u64 << pf.bits) - 1) << pf.shift
        };
        let not_mask = if w == 64 {
            !mshift
        } else {
            !mshift & ((1u64 << w) - 1)
        };
        let raw = self.fun.gen_reg();
        writeln!(
            out,
            "{}{} = load i{}, ptr {}, align 1",
            indent, raw, w, base_ptr
        )
        .ok();
        let mut region = raw;
        if pf.endian == crate::type_universe::EndianKind::Big && pf.cov > 1 {
            region = self.emit_byte_reverse(&mut out, indent, &region, pf.cov);
        }
        let cleared = self.fun.gen_reg();
        writeln!(
            out,
            "{}{} = and i{} {}, {}",
            indent, cleared, w, region, not_mask
        )
        .ok();
        let shifted = self.fun.gen_reg();
        writeln!(
            out,
            "{}{} = shl i{} {}, {}",
            indent, shifted, w, v, pf.shift
        )
        .ok();
        let merged = self.fun.gen_reg();
        writeln!(
            out,
            "{}{} = or i{} {}, {}",
            indent, merged, w, cleared, shifted
        )
        .ok();
        let mut out_val = merged;
        if pf.endian == crate::type_universe::EndianKind::Big && pf.cov > 1 {
            out_val = self.emit_byte_reverse(&mut out, indent, &out_val, pf.cov);
        }
        writeln!(
            out,
            "{}store i{} {}, ptr {}, align 1",
            indent, w, out_val, base_ptr
        )
        .ok();
        out
    }

    /// Check if a struct field has pointer type.
    fn is_ptr_field(&self, type_name: &str, field_name: &str) -> bool {
        if let Some(fields) = self.get_struct_fields(type_name) {
            for (fn_, ftype) in fields {
                if fn_ == field_name {
                    return matches!(ftype, Type::Ptr(_));
                }
            }
        }
        false
    }

    /// Emit a foreign function call with optional auto-meld.
    fn emit_frgn_call(
        &mut self,
        out: &mut String,
        v: &str,
        sig: &crate::ast::ForeignSignature,
        args: &[Expr],
        indent: &str,
    ) -> TypedRegister {
        // 2026-07-22: Look up the pre-resolved dispatch strategy.
        // Clone the dispatch enum to avoid the borrow checker issue:
        // we need to borrow self.resolved_frgns immutably and then call
        // self.emit_* which borrows self mutably.
        let dispatch = self
            .resolved_frgns
            .as_ref()
            .and_then(|m| m.get(&sig.name))
            .cloned();
        match dispatch {
            Some(crate::analysis::frgn_dispatch::ResolvedFrgn::Inline { symbol, .. }) => {
                let sym = symbol.clone();
                self.emit_direct_frgn_call(out, v, &sym, sig, args, indent)
            }
            Some(crate::analysis::frgn_dispatch::ResolvedFrgn::Bridge {
                language,
                param_paths,
                return_path,
                ..
            }) => self.emit_bridge_frgn_call(
                out,
                v,
                sig,
                args,
                &language,
                &param_paths,
                &return_path,
                indent,
            ),
            Some(crate::analysis::frgn_dispatch::ResolvedFrgn::Unsupported(msg)) => {
                // 2026-07-22: Return a zero-value for the return type.
                // The error message is logged as a backend warning.
                self.warnings
                    .push(format!("frgn '{}' unsupported: {}", sig.name, msg));
                let ret_type = sig.result_type.return_type().unwrap_or(Type::int());
                if ret_type != Type::Void {
                    let ret_llvm = self.llvm_ret_abi_type(&ret_type);
                    if ret_llvm == "ptr" {
                        // 2026-08-28 (Bug #5 family): a String-returning frgn
                        // that failed dispatch must yield the EMPTY-STRING
                        // sentinel (@str.0), never null — downstream String
                        // ops read the [len] header at offset 0, so null
                        // dereferences at the first::Length/compare/print.
                        let si = self
                            .ctx
                            .string_constants
                            .iter()
                            .position(|s| s.is_empty())
                            .unwrap_or(0);
                        writeln!(
                            out,
                            "{}  {} = bitcast <{{ i64, [1 x i8] }}>* @str.{} to ptr",
                            indent, v, si
                        )
                        .ok();
                    } else if ret_llvm == "float" {
                        writeln!(out, "{}  {} = fadd float 0.0, 0.0", indent, v).ok();
                    } else if ret_llvm == "double" {
                        writeln!(out, "{}  {} = fadd double 0.0, 0.0", indent, v).ok();
                    } else if ret_llvm.starts_with('i') && ret_llvm.len() > 1 {
                        // 2026-08-10: zero at the return type's actual width
                        // (i8 for Bool, i32/i64 for ints) — the hardcoded i64
                        // broke `ret i8 <i64 reg>` on any target where the
                        // return width is narrower.
                        writeln!(out, "{}  {} = add {} 0, 0", indent, v, ret_llvm).ok();
                    } else {
                        writeln!(out, "{}  {} = add i64 0, 0", indent, v).ok();
                    }
                    TypedRegister {
                        name: v.to_string(),
                        ty: ret_type,
                    }
                } else {
                    TypedRegister {
                        name: v.to_string(),
                        ty: Type::Void,
                    }
                }
            }
            None => {
                // 2026-07-22: Legacy path — no dispatch resolution available.
                self.emit_direct_frgn_call(out, v, &sig.name, sig, args, indent)
            }
        }
    }

    /// 2026-07-27: Coerce argument LLVM type to match declared parameter type.
    /// Emits the appropriate LLVM cast instruction (fptosi, sitofp, trunc, zext,
    /// bitcast) when the argument's SSA type differs from the parameter's LLVM type.
    /// This prevents ABI mismatches like `call i64 @__print_int(float %x)`.
    fn coerce_to_param_type(
        &mut self,
        out: &mut String,
        arg_reg: &TypedRegister,
        param_llvm_ty: &str,
        indent: &str,
    ) -> TypedRegister {
        // 2026-08-01 (C3): a boxed Float param (i64 handle boxed at defn entry)
        // has its native float cached (reg_float_cache maps boxed→native) —
        // llvm_type() reports "float" from the briev type, so src_llvm == param
        // would early-return the i64 handle. Unbox through the cache FIRST.
        if matches!(param_llvm_ty, "float" | "double") {
            if let Some(cached) = self.fun.reg_float_cache.get(&arg_reg.name) {
                return TypedRegister {
                    name: cached.clone(),
                    ty: if param_llvm_ty == "float" {
                        Type::float()
                    } else {
                        Type::float64()
                    },
                };
            }
        }
        let src_llvm = self.llvm_type(&arg_reg.ty);
        if src_llvm == param_llvm_ty {
            return arg_reg.clone();
        }
        let result = self.fun.gen_reg();
        match (src_llvm.as_str(), param_llvm_ty) {
            // float → i64: fptosi — semantic float-to-int, not bitcast
            ("float", "i64") => {
                writeln!(
                    out,
                    "{}  {} = fptosi float {} to i64",
                    indent, result, arg_reg.name
                )
                .ok();
                TypedRegister {
                    name: result,
                    ty: Type::int(),
                }
            }
            // double → i64: fptosi — semantic float-to-int, not bitcast
            ("double", "i64") => {
                writeln!(
                    out,
                    "{}  {} = fptosi double {} to i64",
                    indent, result, arg_reg.name
                )
                .ok();
                TypedRegister {
                    name: result,
                    ty: Type::int(),
                }
            }
            // i64 → float: sitofp — semantic int-to-float, not bitcast
            ("i64", "float") => {
                writeln!(
                    out,
                    "{}  {} = sitofp i64 {} to float",
                    indent, result, arg_reg.name
                )
                .ok();
                TypedRegister {
                    name: result,
                    ty: Type::float(),
                }
            }
            // i64 → double: sitofp — semantic int-to-float, not bitcast
            ("i64", "double") => {
                writeln!(
                    out,
                    "{}  {} = sitofp i64 {} to double",
                    indent, result, arg_reg.name
                )
                .ok();
                TypedRegister {
                    name: result,
                    ty: Type::float64(),
                }
            }
            // float ↔ double: fpext/fptrunc
            ("float", "double") => {
                writeln!(
                    out,
                    "{}  {} = fpext float {} to double",
                    indent, result, arg_reg.name
                )
                .ok();
                TypedRegister {
                    name: result,
                    ty: Type::float64(),
                }
            }
            ("double", "float") => {
                writeln!(
                    out,
                    "{}  {} = fptrunc double {} to float",
                    indent, result, arg_reg.name
                )
                .ok();
                TypedRegister {
                    name: result,
                    ty: Type::float(),
                }
            }
            // ptr ↔ i64: inttoptr/ptrtoint
            ("i64", "ptr") => {
                // 2026-11-28 (RC1): the operand's spelling is its RECORD —
                // an Int-typed register carrying a ptr record (an
                // `inttoptr`-produced handle fed through an Int-stamped
                // let) is ALREADY a pointer: bitcast, don't re-cast
                // (arena_smoke's box fill).
                let recorded = self.fun.value_llvm_ty.get(&arg_reg.name).cloned();
                if recorded.as_deref() == Some("ptr") {
                    writeln!(
                        out,
                        "{}  {} = bitcast ptr {} to ptr",
                        indent, result, arg_reg.name
                    )
                    .ok();
                } else {
                    writeln!(
                        out,
                        "{}  {} = inttoptr i64 {} to ptr",
                        indent, result, arg_reg.name
                    )
                    .ok();
                }
                self.fun.record_value_width(&result, "ptr");
                TypedRegister {
                    name: result,
                    ty: arg_reg.ty.clone(),
                }
            }
            ("ptr", "i64") => {
                // 2026-07-30: Ptr values are stored as i64 internally (ptrtoint
                // at function entry). The register is already i64 — no conversion
                // needed. The Briev type says Ptr but the LLVM value is i64.
                TypedRegister {
                    name: arg_reg.name.clone(),
                    ty: Type::int(),
                }
            }
            // Integer widening: i8/i16/i32 → i64 (zext for unsigned, sext for signed)
            (src, "i64") if src.starts_with('i') && src.len() > 1 => {
                let bits: u32 = src[1..].parse().unwrap_or(64);
                if bits < 64 {
                    writeln!(
                        out,
                        "{}  {} = zext {} {} to i64",
                        indent, result, src, arg_reg.name
                    )
                    .ok();
                    TypedRegister {
                        name: result,
                        ty: Type::int(),
                    }
                } else {
                    arg_reg.clone()
                }
            }
            // Integer narrowing: i64 → iN
            ("i64", dst) if dst.starts_with('i') && dst.len() > 1 => {
                writeln!(
                    out,
                    "{}  {} = trunc i64 {} to {}",
                    indent, result, arg_reg.name, dst
                )
                .ok();
                TypedRegister {
                    name: result,
                    ty: arg_reg.ty.clone(),
                }
            }
            // Fallback: use a bitcast (may still be wrong, but preserves compilation)
            _ => {
                writeln!(
                    out,
                    "{}  {} = bitcast {} {} to {}",
                    indent, result, src_llvm, arg_reg.name, param_llvm_ty
                )
                .ok();
                TypedRegister {
                    name: result,
                    ty: arg_reg.ty.clone(),
                }
            }
        }
    }

    /// 2026-08-28 (Bug #5, frgn String ABI): marshal a String-family
    /// argument to a String-family parameter of a DIFFERENT variant through
    /// the casting graph — a Briev String arg into a `CStr` param emits the
    /// `str_to_c` delta (block → NUL-terminated data pointer, zero-copy),
    /// the graph being the single source of truth for the transform. A frgn
    /// signature that talks plain C declares its boundary with the variant
    /// types (lib/glue/c.bv): `String` in a frgn signature is the Briev
    /// block ABI (what the compiler's own runtime helpers expect); C-ABI
    /// sources declare `CStr` params/returns. Returns None when the pair is
    /// not a same-category cross-variant — the caller's coercion fallbacks
    /// handle everything else.
    fn emit_frgn_variant_cast(
        &mut self,
        out: &mut String,
        indent: &str,
        arg: &TypedRegister,
        param_ty: &Type,
    ) -> Option<TypedRegister> {
        let graph = self.ctx.casting_graph.as_ref()?;
        let universe = self.ctx.type_universe.as_ref()?;
        let (src_cat, src_var) = graph.type_to_protocol(universe, &arg.ty);
        let (dst_cat, dst_var) = graph.type_to_protocol(universe, param_ty);
        if src_cat != dst_cat || src_var == dst_var {
            return None;
        }
        if src_cat != "String" {
            return None;
        }
        let conv = self.fun.gen_reg();
        self.emit_cast_path(out, &conv, arg, param_ty, indent)
    }

    /// Foreign parameter ABI types from the import boundary plan. Returns
    /// `None` when no plan exists or a value needs a conversion this path does
    /// not implement, preserving the existing coercion fallback.
    fn foreign_boundary_parameter_types(
        &self,
        name: &str,
        inputs: &[(String, Type)],
    ) -> Option<Vec<String>> {
        let boundary = self
            .ctx
            .generalized_destination_ownership
            .foreign_boundary(name)?;
        let values: Vec<&crate::analysis::destination_model::BoundaryValuePlan> = boundary
            .values
            .iter()
            .filter(|value| {
                value.role == crate::analysis::destination_model::BoundaryRole::Parameter
            })
            .collect();
        if values.len() != inputs.len() {
            return None;
        }
        values
            .iter()
            .zip(inputs)
            .map(|(value, (_, fallback_ty))| {
                if !matches!(
                    value.conversion,
                    crate::analysis::destination_model::BoundaryConversion::None
                        | crate::analysis::destination_model::BoundaryConversion::WidthConvert
                ) {
                    return None;
                }
                Some(self.llvm_type(value.ty.as_ref().unwrap_or(fallback_ty)))
            })
            .collect()
    }

    /// Foreign result ABI type from the import boundary plan. Only direct
    /// (`None` / `WidthConvert`) handoffs are consumed; protocol/marshalling
    /// paths keep the legacy ABI-derived fallback.
    fn foreign_boundary_ret_llvm_type(&self, name: &str, fallback_ty: &Type) -> Option<String> {
        let boundary = self
            .ctx
            .generalized_destination_ownership
            .foreign_boundary(name)?;
        let value = boundary
            .values
            .iter()
            .find(|value| value.role == crate::analysis::destination_model::BoundaryRole::Result)?;
        if !matches!(
            value.conversion,
            crate::analysis::destination_model::BoundaryConversion::None
                | crate::analysis::destination_model::BoundaryConversion::WidthConvert
        ) {
            return None;
        }
        Some(self.llvm_ret_abi_type(value.ty.as_ref().unwrap_or(fallback_ty)))
    }

    /// 2026-07-22: Emit a direct foreign function call (Inline path).
    /// Uses the `symbol` parameter (from `as_name` or briev_name) as the
    /// callee, applies meld extension conversion to arguments, and emits
    /// the LLVM `call` instruction.
    fn emit_direct_frgn_call(
        &mut self,
        out: &mut String,
        v: &str,
        symbol: &str,
        sig: &crate::ast::ForeignSignature,
        args: &[Expr],
        indent: &str,
    ) -> TypedRegister {
        let arg_regs: Vec<TypedRegister> = args
            .iter()
            .map(|a| self.emit_expr(out, a, indent))
            .collect();
        let _ext_str = "";
        // 2026-07-24: Convert i64 args to ptr when the frgn param expects Ptr.
        // This handles PyModule_Create2(&moduledef, ...) where &moduledef returns
        // an i64 address but the C function expects a pointer parameter.
        // 2026-08-10: also covers String/Data params — a boxed String/Data arg
        // is an i64 [len][bytes] address in SSA (boxed to Type::int() at defn
        // entry), so a ptr-typed frgn param needs `inttoptr i64`. On wasm32
        // `llvm_type(Int)` is i32, so coerce_to_param_type's ("i64","ptr") arm
        // never fires for boxed values — this explicit inttoptr is the fix.
        // 2026-08-28 (Bug #5): a String-family arg into a String-family
        // param of a DIFFERENT variant marshals through the casting graph
        // first (String → CStr = str_to_c) — see emit_frgn_variant_cast.
        let boundary_types = self.foreign_boundary_parameter_types(&sig.name, &sig.inputs);
        let final_args: Vec<TypedRegister> = arg_regs
            .iter()
            .zip(sig.inputs.iter())
            .map(|(arg, (_, param_ty))| {
                match self.emit_frgn_variant_cast(out, indent, arg, param_ty) {
                    Some(cast) => cast,
                    None => {
                        let param_is_ptr = matches!(param_ty, Type::Ptr(_))
                            || self.is_string_operand(param_ty)
                            || self.is_blob_operand(param_ty);
                        if param_is_ptr {
                            // Use the recorded LLVM width, not the Briev stamp:
                            // a global `Ptr<T>` slot loads as i64 while a
                            // direct `&value` is already ptr. canonical_ptr
                            // converts only the boxed-handle shape.
                            self.harvest_emitted_widths(out);
                            let ptr_name = self.canonical_ptr(out, indent, &arg.name);
                            if ptr_name != arg.name {
                                TypedRegister {
                                    name: ptr_name,
                                    ty: Type::Ptr(Box::new(Type::int())),
                                }
                            } else {
                                arg.clone()
                            }
                        } else {
                            arg.clone()
                        }
                    }
                }
            })
            .collect();
        // 2026-07-27: Coerce each argument to match the declared parameter type.
        // Previously used arg's own LLVM type (via self.llvm_type(&reg.ty)), which
        // produced ABI mismatches for float↔int, ptr↔i64, and integer width differences.
        // The frgn declaration specifies the expected C type; we must cast to match.
        let arg_strs: Vec<String> = final_args
            .iter()
            .zip(sig.inputs.iter())
            .enumerate()
            .map(|(index, (arg, (_, param_ty)))| {
                let param_llvm = boundary_types
                    .as_ref()
                    .and_then(|types| types.get(index))
                    .cloned()
                    .unwrap_or_else(|| self.llvm_type(param_ty));
                let coerced = self.coerce_to_param_type(out, arg, &param_llvm, indent);
                format!("{} {}", param_llvm, coerced.name)
            })
            .collect();
        let ret_type = sig.result_type.return_type().unwrap_or(Type::int());
        let call_args = arg_strs.join(", ");
        // 2026-07-19: Void-returning functions must not have a name assignment.
        // 2026-10-07 (frgn void): a result OMITTED from the signature
        // (`frgn navigate(url: String)`, no `->`) is void too — the old
        // `return_type().unwrap_or(int)` fallback emitted `call i32 @navigate`
        // against `declare void @navigate` (funcref signature mismatch; the
        // wasm backend lowers it as a trap stub). Gate on the shared
        // `ResultType::is_void` predicate the declare loop uses.
        if sig.result_type.is_void() {
            writeln!(
                out,
                "{}{}",
                indent,
                frgn_call_line(true, "", "", symbol, &call_args)
            )
            .ok();
        } else {
            let ret_llvm = self
                .foreign_boundary_ret_llvm_type(&sig.name, &ret_type)
                .unwrap_or_else(|| self.llvm_ret_abi_type(&ret_type));
            writeln!(
                out,
                "{}{}",
                indent,
                frgn_call_line(false, v, &ret_llvm, symbol, &call_args)
            )
            .ok();
        }
        // 2026-08-28 (Bug #5): the declared result type IS the ABI contract —
        // a `-> String` frgn returns a Briev block (the compiler's runtime
        // helpers), a `-> CStr` frgn returns a raw C string. No implicit
        // conversion here: the caller crosses the variant boundary with an
        // explicit cast (`v as String`), which the casting graph resolves to
        // briev_cstr_to_briev. (Void callers never read the result.)
        TypedRegister {
            name: v.to_string(),
            ty: ret_type,
        }
    }

    /// 2026-07-22: Emit a GLUE bridge foreign call (Bridge path).
    /// Applies protocol transforms to arguments, calls the foreign function
    /// through its bridge mechanism, transforms the return value, and
    /// wraps with fallback dispatch.
    fn emit_bridge_frgn_call(
        &mut self,
        out: &mut String,
        v: &str,
        sig: &crate::ast::ForeignSignature,
        args: &[Expr],
        _language: &str,
        param_paths: &[crate::analysis::frgn_dispatch::ProtocolStep],
        return_path: &Option<crate::analysis::frgn_dispatch::ProtocolStep>,
        indent: &str,
    ) -> TypedRegister {
        // 2026-07-22/2026-07-24: emit and protocol-transform the arguments
        // (extracted so this function stays within its complexity budget).
        let bridge_args = self.emit_bridge_args(out, indent, args, sig, param_paths);
        let arg_strs: Vec<String> = bridge_args
            .iter()
            .map(|reg| format!("{} {}", self.llvm_type(&reg.ty), reg.name))
            .collect();
        let ret_type = sig.result_type.return_type().unwrap_or(Type::int());
        let ret_llvm = self
            .foreign_boundary_ret_llvm_type(&sig.name, &ret_type)
            .unwrap_or_else(|| self.llvm_ret_abi_type(&ret_type));
        // 2026-10-06 (web bridge ABI fix): the bridge symbol IS the foreign
        // symbol — the generated shim provides it by that name and the declare
        // loop already declares `@<sig.name>`. The old `bridge_` prefix produced
        // `call ptr @bridge_location()` with no matching declare or shim key
        // ("use of undefined value '@bridge_location'").
        let bridge_name = sig.name.clone();
        let call_args = arg_strs.join(", ");

        // 2026-10-07 (frgn void): a result omitted from the signature
        // (`frgn navigate(url: String)`, no `->`) is VOID — the old
        // `ret_type == Type::Void` gate never saw it (omission fell back to
        // Int) and emitted `call i32 @navigate` against `declare void
        // @navigate` (funcref signature mismatch → wasm trap stub). No
        // result register, no return transform.
        writeln!(
            out,
            "{}{}",
            indent,
            frgn_call_line(
                sig.result_type.is_void(),
                v,
                &ret_llvm,
                &bridge_name,
                &call_args
            )
        )
        .ok();

        // 2026-07-22: Transform return value back to Briev type.
        // 2026-08-28 (Bug #5): without a protocol chain the declared result
        // type IS the ABI contract (String = block, CStr = raw C string);
        // the caller crosses variants with an explicit cast.
        // 2026-10-07 (frgn void): no result register exists for a void
        // call — never run the return transform off `v`.
        let final_reg = if sig.result_type.is_void() {
            v.to_string()
        } else if let Some(ret_path) = return_path {
            crate::glue::bridge::emit_protocol_chain(
                out,
                v,
                std::slice::from_ref(ret_path),
                &ret_llvm,
                &mut || self.fun.gen_reg(),
            )
            .unwrap_or_else(|_| v.to_string())
        } else {
            v.to_string()
        };

        // 2026-08-09 (Phase 12, SPEC §19.3): the `fallback` dispatch phi is
        // removed — fallback behavior uses ordinary typed control flow. The
        // call result is used directly.
        TypedRegister {
            name: final_reg,
            ty: ret_type,
        }
    }

    /// 2026-07-22/2026-07-24 (extracted 2026-10-07): emit the bridge call's
    /// argument expressions, apply the per-parameter protocol transform
    /// (`param_paths`), then convert an i64 arg to `ptr` when the frgn
    /// parameter expects a pointer. Extracted from `emit_bridge_frgn_call`
    /// to keep that function within its complexity/length budget.
    fn emit_bridge_args(
        &mut self,
        out: &mut String,
        indent: &str,
        args: &[Expr],
        sig: &crate::ast::ForeignSignature,
        param_paths: &[crate::analysis::frgn_dispatch::ProtocolStep],
    ) -> Vec<TypedRegister> {
        let mut transformed_args: Vec<TypedRegister> = Vec::new();
        for (i, arg) in args.iter().enumerate() {
            let reg = self.emit_expr(out, arg, indent);
            let path_for_arg = param_paths
                .get(i)
                .map(|p| std::slice::from_ref(p))
                .unwrap_or(&[]);
            let result_reg = crate::glue::bridge::emit_protocol_chain(
                out,
                &reg.name,
                path_for_arg,
                &self.llvm_type(&reg.ty),
                &mut || self.fun.gen_reg(),
            )
            .unwrap_or_else(|_| reg.name.clone());
            transformed_args.push(TypedRegister {
                name: result_reg,
                ty: reg.ty.clone(),
            });
        }
        transformed_args
            .iter()
            .zip(sig.inputs.iter())
            .map(|(arg, (_, param_ty))| {
                if matches!(param_ty, Type::Ptr(_)) {
                    self.harvest_emitted_widths(out);
                    let ptr_name = self.canonical_ptr(out, indent, &arg.name);
                    if ptr_name != arg.name {
                        TypedRegister {
                            name: ptr_name,
                            ty: Type::Ptr(Box::new(Type::int())),
                        }
                    } else {
                        arg.clone()
                    }
                } else {
                    arg.clone()
                }
            })
            .collect()
    }

    /// 2026-08-09 (Phase 10): `spawn defn(args)` — a TASK spawn. The reference
    /// semantic scheduler is deterministic: the task runs to completion, and
    /// its result register IS the linear handle. `await`/`free`/`keep` then
    /// operate on that handle (the handle's liveness is checked by the
    /// typechecker/ownership analysis — a silently dropped live handle errors).
    /// 2026-11-09 (H5 seam refactor): spawn arguments addressed by index,
    /// emitted through the HIR operand path or the AST leaf path. Shape probes
    /// (`ident_name`, `is_field`) answer the same questions the AST arm did.
    pub(super) fn emit_spawn_value(
        &mut self,
        out: &mut String,
        indent: &str,
        spawn: &SpawnCtx<'_>,
    ) -> TypedRegister {
        let SpawnCtx {
            type_name,
            storage,
            args,
        } = *spawn;
        if self.ctx.defn_params.contains_key(type_name) {
            return self.emit_task_spawn(out, indent, type_name, args);
        }
        if storage != crate::ast::SpawnStorage::Pooled {
            return self.emit_spawn_storage(out, indent, type_name, args);
        }
        let counter_name = format!("__spawn_next_{}", type_name);
        let Some(&counter_idx) = self.ctx.field_index_map.get(&counter_name) else {
            panic!("spawn of '{}' with no registered instance pool", type_name);
        };
        let counter = self.emit_state_gep(out, indent, "sp", "%state", counter_idx);
        let cur = self.fun.gen_reg();
        writeln!(out, "{}{} = load i64, ptr {}", indent, cur, counter).ok();
        self.emit_spawn_init(out, indent, type_name, args, &cur);
        let next = self.fun.gen_reg();
        writeln!(out, "{}{} = add i64 {}, 1", indent, next, cur).ok();
        writeln!(out, "{}store i64 {}, ptr {}", indent, next, counter).ok();
        TypedRegister {
            name: cur,
            ty: Type::Custom(type_name.to_string()),
        }
    }

    /// 2026-11-09 (H5 seam refactor): first-class closure value — heap env
    /// `[fn_ptr, cap1..capN]` plus a queued `briev_closure_N` function. The
    /// body is HIR; free vars come from the HIR walker (same order as the AST
    /// walker did).
    pub(super) fn emit_lambda_value(
        &mut self,
        out: &mut String,
        indent: &str,
        params: &[String],
        body: &crate::hir::expr::HirExpr,
    ) -> TypedRegister {
        let free_vars = crate::hir::free_vars::collect_free_vars(body, params);
        let symbol = format!("briev_closure_{}", self.ctx.pending_closures.len());
        self.ctx
            .pending_closures
            .push(crate::backend::llvm::context::PendingClosure {
                symbol: symbol.clone(),
                params: params.to_vec(),
                body: body.clone(),
                free_vars: free_vars.clone(),
            });
        let env_size = 8 * (1 + free_vars.len());
        let alloc = self.fun.gen_reg();
        writeln!(
            out,
            "{}{}_p = call ptr @malloc(i64 {})",
            indent, alloc, env_size
        )
        .ok();
        writeln!(out, "{}{} = ptrtoint ptr {}_p to i64", indent, alloc, alloc).ok();
        let env_p = self.fun.gen_reg();
        self.inttoptr_word(out, indent, &env_p, &alloc);
        let fn_reg = self.fun.gen_reg();
        writeln!(
            out,
            "{}{} = ptrtoint ptr @{} to i64",
            indent, fn_reg, symbol
        )
        .ok();
        writeln!(out, "{}store i64 {}, ptr {}", indent, fn_reg, env_p).ok();
        for (j, var) in free_vars.iter().enumerate() {
            let cap = self.emit_expr(out, &Expr::Identifier(var.clone()), indent);
            // 2026-11-03 (Proof 3 condition 2): a captured enum must own its
            // image (the env can outlive the producing frame). No-op otherwise.
            let cap = self.own_enum_value(out, indent, &cap);
            let slot = self.fun.gen_reg();
            writeln!(
                out,
                "{}{} = getelementptr i64, ptr {}, i64 {}",
                indent,
                slot,
                env_p,
                1 + j
            )
            .ok();
            writeln!(out, "{}store i64 {}, ptr {}", indent, cap.name, slot).ok();
        }
        TypedRegister {
            name: alloc,
            ty: Type::int(),
        }
    }

    /// calls it via `emit_closure_indirect_call` (the zero-capture env layout
    /// is exactly what the indirect-call machinery expects).
    /// 2026-12-02 (#202 re-disposition): a defn name passed as an argument to
    /// a function-typed parameter is lowered to the closure env-block
    /// representation — a heap block `[fn_ptr]` whose slot 0 holds a
    /// per-defn BRIDGE symbol, not the defn itself. The closure ABI is fully
    /// boxed i64 (`define i64 @briev_fnbridge_N(ptr %env, i64 %p..)`) while
    /// the defn's ABI is native widths, so the bridge (emitted by
    /// `emit_pending_defn_bridges` at module end) unboxes the args, calls
    /// the defn, and boxes the result. The i64 handle flows to the callee,
    /// which calls it via `emit_closure_indirect_call`.
    ///
    /// Scope: stateless, non-sret defns — a stateful defn's hidden `%state`
    /// prefix has no channel in the closure ABI (lambdas share the limit).
    pub(super) fn emit_defn_as_closure_value(
        &mut self,
        out: &mut String,
        indent: &str,
        defn_name: &str,
    ) -> TypedRegister {
        let symbol = format!("briev_fnbridge_{}", self.ctx.pending_defn_bridges.len());
        let param_tys = self
            .ctx
            .defn_params
            .get(defn_name)
            .cloned()
            .unwrap_or_default();
        let ret_ty = self
            .ctx
            .defn_return_types
            .get(defn_name)
            .and_then(|t| t.first())
            .cloned()
            .unwrap_or_else(Type::int);
        if self.ctx.defn_takes_state(defn_name) || self.ctx.defn_sret.contains(defn_name) {
            eprintln!(
                "warning: defn `{defn_name}` is stateful — a function value carries no state \
                 channel (the closure ABI has no hidden %state). The bridge cannot forward \
                 state; wrap the logic in a stateless defn or pass a closure instead."
            );
        }
        self.ctx
            .pending_defn_bridges
            .push(crate::backend::llvm::context::PendingDefnBridge {
                symbol: symbol.clone(),
                defn: defn_name.to_string(),
                param_tys,
                ret_ty,
            });
        let alloc = self.fun.gen_reg();
        writeln!(out, "{}{}_p = call ptr @malloc(i64 8)", indent, alloc).ok();
        writeln!(out, "{}{} = ptrtoint ptr {}_p to i64", indent, alloc, alloc).ok();
        let env_p = self.fun.gen_reg();
        self.inttoptr_word(out, indent, &env_p, &alloc);
        let fn_reg = self.fun.gen_reg();
        writeln!(
            out,
            "{}{} = ptrtoint ptr @{} to i64",
            indent, fn_reg, symbol
        )
        .ok();
        writeln!(out, "{}store i64 {}, ptr {}", indent, fn_reg, env_p).ok();
        TypedRegister {
            name: alloc,
            ty: Type::int(),
        }
    }

    pub(super) fn emit_task_spawn(
        &mut self,
        out: &mut String,
        indent: &str,
        name: &str,
        args: &SpawnArgs<'_>,
    ) -> TypedRegister {
        // 2026-08-26 (async Phase C): the task registers with the C scheduler
        // as a segmented continuation — argv block + segment-table pointer.
        // The handle is the table index (SPEC §12.2); `await` drives segments.
        let _ = indent;
        // Argv block: [8 x i64] alloca (params ≤ 6 house gate), each arg
        // adapted to the i64 slot convention defn entry uses.
        //
        // 2026-08-26 (async Phase D): an Event<T> parameter receives a WIRE
        // id. If the argument already IS a wire (an Event-typed identifier,
        // or an instance port projection), it passes through; anything else
        // is WRAPPED — a fresh event slot allocated and immediately fired
        // with the value — the compiled twin of the interpreter's
        // "plain values wrap as an already-ready event" rule (SPEC §9.5).
        let param_types: Vec<Type> = self
            .ctx
            .task_segments
            .get(name)
            .map(|(_, ps)| ps.iter().map(|(_, t)| t.clone()).collect())
            .unwrap_or_default();
        let argv = self.fun.gen_reg();
        writeln!(out, "{indent}{argv} = alloca [8 x i64], align 8").ok();
        for i in 0..args.len() {
            let wants_wire = param_types
                .get(i)
                .map(|t| crate::backend::llvm::emit_stmt::is_event_type(t))
                .unwrap_or(false);
            let val = if wants_wire {
                let wire_binding = args.ident_name(i).is_some_and(|src| {
                    self.fun
                        .let_original_types
                        .get(src)
                        .or_else(|| self.fun.let_binding_types.get(src))
                        .map(|t| crate::backend::llvm::emit_stmt::is_event_type(t))
                        .unwrap_or(false)
                });
                if wire_binding || args.is_field(i) {
                    // A wire binding passes through; an instance port
                    // projection's loaded column IS the wire id.
                    let r = args.emit_arg(self, out, indent, i);
                    self.adapt_to_i64(out, indent, &r)
                } else {
                    // Wrap: fresh slot fired with the value now.
                    let id = self.fun.gen_reg();
                    let events_i = self.fun.gen_reg();
                    writeln!(
                        out,
                        "{indent}{events_i} = ptrtoint ptr @__briev_events to i64"
                    )
                    .ok();
                    let st = self.ctx.state_prefix("briev_event_alloc_impl");
                    writeln!(
                        out,
                        "{indent}{id} = call i64 @briev_event_alloc_impl({st}i64 {events_i})"
                    )
                    .ok();
                    let vr = args.emit_arg(self, out, indent, i);
                    let payload = self.adapt_to_i64(out, indent, &vr);
                    let st = if self.ctx.defn_takes_state("briev_event_fire_impl") {
                        "ptr %state, "
                    } else {
                        ""
                    };
                    writeln!(out,
                        "{indent}call i64 @briev_event_fire_impl({st}i64 {events_i}, i64 {id}, i64 {payload})")
                    .ok();
                    id
                }
            } else {
                let reg = args.emit_arg(self, out, indent, i);
                self.adapt_to_i64(out, indent, &reg)
            };
            let slot = self.fun.gen_reg();
            writeln!(
                out,
                "{indent}{slot} = getelementptr inbounds [8 x i64], ptr {argv}, i32 0, i32 {i}"
            )
            .ok();
            writeln!(out, "{indent}store i64 {val}, ptr {slot}").ok();
        }
        let table = format!("@__task_{name}_segments");
        let nseg = self
            .ctx
            .task_segments
            .get(name)
            .map(|(segs, _)| segs.len())
            .unwrap_or(1) as i32;
        let nargs = args.len() as i32;
        let h = self.fun.gen_reg();
        let sched_i = self.fun.gen_reg();
        writeln!(
            out,
            "{indent}{sched_i} = ptrtoint ptr @__briev_sched to i64"
        )
        .ok();
        // 2026-09-23 (stateless-defn mechanism): briev_task_spawn_impl is a
        // pure scheduler defn (Alloc# over @__briev_sched — a global, not
        // %state); gate the %state arg on defn_takes_state like every other
        // defn call.
        let st = if self.ctx.defn_takes_state("briev_task_spawn_impl") {
            "ptr %state, "
        } else {
            ""
        };
        writeln!(out,
            "{indent}{h} = call i64 @briev_task_spawn_impl({st}i64 {sched_i}, ptr {table}, i64 {nseg}, i64 {nargs}, ptr {argv})")
        .ok();
        self.fun.task_handle_regs.insert(h.clone());
        TypedRegister {
            name: h,
            ty: Type::int(),
        }
    }

    /// Emit a user function call.
    /// 2026-07-17: defn functions expect (ptr %state, ...) as their first parameter.
    /// We must prepend the state pointer and adapt argument types from register
    /// types to the function's parameter types (via defn_params).
    // ── 2026-08-22 (spec-conformance Phase 3b): tagged-union ABI ─────────
    // A union value travels as an i64 handle to a 16-byte image:
    //   offset 0: i64 tag (member index within the union's declared list)
    //   offset 8: i64 payload (the member value in its boxed representation)
    // Boxing rule: every member scalar is carried as i64 — ints raw, ptrs
    // ptrtoint'd, floats bitcast. The interpreter needs none of this (its
    // values are dynamically typed); this ABI exists for LLVM only.

    /// Box `value` into a tagged handle for `union_ty`. The member index is
    /// the position of the value's type among the declared members.
    pub(super) fn wrap_union_value(
        &mut self,
        out: &mut String,
        indent: &str,
        value: &TypedRegister,
        union_ty: &Type,
    ) -> TypedRegister {
        let Type::Union(members) = union_ty else {
            return value.clone();
        };
        let Some(tag) = members.iter().position(|m| m == &value.ty) else {
            // Static typing guarantees membership; unreachable in practice —
            // carry the value untagged rather than mislabel it.
            return TypedRegister {
                name: value.name.clone(),
                ty: union_ty.clone(),
            };
        };
        let raw = self.fun.gen_reg();
        writeln!(out, "{}{} = call ptr @malloc(i64 16)", indent, raw).ok();
        let img = self.fun.gen_reg();
        writeln!(out, "{}{} = bitcast ptr {} to ptr", indent, img, raw).ok();
        let tag_slot = self.fun.gen_reg();
        writeln!(
            out,
            "{}{} = getelementptr i64, ptr {}, i64 0",
            indent, tag_slot, img
        )
        .ok();
        writeln!(out, "{}store i64 {}, ptr {}", indent, tag, tag_slot).ok();
        let val_llvm = self.llvm_type(&value.ty);
        let payload_i64 = match val_llvm.as_str() {
            "i64" => value.name.clone(),
            "ptr" => {
                let c = self.fun.gen_reg();
                writeln!(
                    out,
                    "{}{} = ptrtoint {} {} to i64",
                    indent, c, val_llvm, value.name
                )
                .ok();
                c
            }
            "double" => {
                let c = self.fun.gen_reg();
                writeln!(
                    out,
                    "{}{} = bitcast double {} to i64",
                    indent, c, value.name
                )
                .ok();
                c
            }
            "float" => {
                let c = self.fun.gen_reg();
                let w = self.fun.gen_reg();
                writeln!(out, "{}{} = bitcast float {} to i32", indent, c, value.name).ok();
                writeln!(out, "{}{} = zext i32 {} to i64", indent, w, c).ok();
                w
            }
            _ => value.name.clone(),
        };
        let payload_slot = self.fun.gen_reg();
        writeln!(
            out,
            "{}{} = getelementptr i64, ptr {}, i64 1",
            indent, payload_slot, img
        )
        .ok();
        writeln!(
            out,
            "{}store i64 {}, ptr {}",
            indent, payload_i64, payload_slot
        )
        .ok();
        let handle = self.fun.gen_reg();
        writeln!(out, "{}{} = ptrtoint ptr {} to i64", indent, handle, raw).ok();
        TypedRegister {
            name: handle,
            ty: union_ty.clone(),
        }
    }

    /// Unbox the payload of a union handle as a member-typed register.
    pub(super) fn unwrap_union_payload(
        &mut self,
        out: &mut String,
        indent: &str,
        handle: &str,
        member_ty: &Type,
    ) -> TypedRegister {
        let base = self.fun.gen_reg();
        let hw = self.value_width_or_target_width(out, &handle);
        writeln!(
            out,
            "{}{} = inttoptr {} {} to ptr",
            indent, base, hw, handle
        )
        .ok();
        let slot = self.fun.gen_reg();
        writeln!(
            out,
            "{}{} = getelementptr i64, ptr {}, i64 1",
            indent, slot, base
        )
        .ok();
        let raw = self.fun.gen_reg();
        writeln!(out, "{}{} = load i64, ptr {}", indent, raw, slot).ok();
        self.decode_boxed_payload_word(out, indent, &raw, member_ty)
    }

    /// Decode ONE boxed payload word — an i64 slot holding `adapt_to_i64`'s
    /// output — back into a register of its declared member representation. This
    /// is the inverse of construction boxing.
    ///
    /// 2026-11-30 (issue #175): a multi-field variant's payload elements were
    /// bound straight from `load i64` while typed as the declared member, so a
    /// String element reached its consumers as a raw i64 register carrying a
    /// `String` type and the next String operation emitted
    /// `ptrtoint ptr <i64>`. The single-payload binding already decoded through
    /// this logic; the multi-payload binding bypassed it. One helper, called by
    /// every payload projection, keeps a member representation unboxed
    /// identically however many siblings share its variant.
    pub(super) fn decode_boxed_payload_word(
        &mut self,
        out: &mut String,
        indent: &str,
        raw: &str,
        member_ty: &Type,
    ) -> TypedRegister {
        let llvm_ty = self.llvm_type(member_ty);
        // 2026-10-05 (json.bv): the payload slot holds an i64 box. A real ptr
        // payload is String/Blob ONLY — a struct/obj/enum handle ALSO maps to
        // `llvm_type == "ptr"` but its box IS the i64 handle (adapt_to_i64
        // passes it through). inttoptr'ing a struct handle produced
        // `inttoptr i64 <ptr>` and double-inttoptr'd field access.
        let name = if self.is_string_operand(member_ty) || self.is_blob_operand(member_ty) {
            let c = self.fun.gen_reg();
            self.inttoptr_word(out, indent, &c, raw);
            c
        } else if llvm_ty == "double" {
            let c = self.fun.gen_reg();
            writeln!(out, "{}{} = bitcast i64 {} to double", indent, c, raw).ok();
            c
        } else if llvm_ty == "float" {
            let t = self.fun.gen_reg();
            let c = self.fun.gen_reg();
            writeln!(out, "{}{} = trunc i64 {} to i32", indent, t, raw).ok();
            writeln!(out, "{}{} = bitcast i32 {} to float", indent, c, t).ok();
            c
        } else if llvm_ty == "i32" || self.is_protocol_member(member_ty, "Char") {
            // 2026-10-05 (json.bv): a Char payload is boxed i64; unbox to the
            // native i32 (a raw i64 Char fed `append_char(.., i32)`).
            let t = self.fun.gen_reg();
            writeln!(out, "{}{} = trunc i64 {} to i32", indent, t, raw).ok();
            t
        } else if llvm_ty == "i8" || self.is_protocol_member(member_ty, "Bool") {
            let t = self.fun.gen_reg();
            writeln!(out, "{}{} = trunc i64 {} to i8", indent, t, raw).ok();
            t
        } else {
            raw.to_string()
        };
        // 2026-12-18 (GAP-09): every decoded payload producer records the
        // width it ACTUALLY emitted. A static-struct/object/enum payload is a
        // boxed i64 handle even though llvm_type(struct) is "ptr"; leaving the
        // channel empty made a immediately-following stateless call marshal
        // the raw i64 as `ptr`.
        let width = if self.is_string_operand(member_ty) || self.is_blob_operand(member_ty) {
            "ptr"
        } else if llvm_ty == "double" {
            "double"
        } else if llvm_ty == "float" {
            "float"
        } else if llvm_ty == "i32" || self.is_protocol_member(member_ty, "Char") {
            "i32"
        } else if llvm_ty == "i8" || self.is_protocol_member(member_ty, "Bool") {
            "i8"
        } else {
            BOXED_WORD
        };
        self.fun.record_value_width(name.clone(), width.to_string());
        TypedRegister {
            name,
            ty: member_ty.clone(),
        }
    }

    /// Emit the i1 membership test: does the union handle carry `member_ty`?
    pub(super) fn emit_union_tag_test(
        &mut self,
        out: &mut String,
        indent: &str,
        handle: &str,
        union_ty: &Type,
        member_ty: &Type,
    ) -> String {
        let Type::Union(members) = union_ty else {
            let r = self.fun.gen_reg();
            writeln!(out, "{}{} = icmp eq i64 0, 0", indent, r).ok();
            return r;
        };
        let idx = members
            .iter()
            .position(|m| m == member_ty)
            .unwrap_or(usize::MAX);
        let base = self.fun.gen_reg();
        self.inttoptr_word(out, indent, &base, &handle);
        let slot = self.fun.gen_reg();
        writeln!(
            out,
            "{}{} = getelementptr i64, ptr {}, i64 0",
            indent, slot, base
        )
        .ok();
        let tag = self.fun.gen_reg();
        writeln!(out, "{}{} = load i64, ptr {}", indent, tag, slot).ok();
        let r = self.fun.gen_reg();
        writeln!(out, "{}{} = icmp eq i64 {}, {}", indent, r, tag, idx).ok();
        r
    }

    // ── 2026-08-23 (Phase 5d): ENUM VARIANT lowering ─────────────────────
    // An enum value uses the union tagged ABI: an i64 handle to a 16-byte
    // { i64 tag (variant index), i64 payload } image. Construction boxes;
    // match dispatch reads the tag and extracts the payload. Multi-payload
    // variants stage until tuple unboxing lands in pattern bindings.

    /// Resolve `name` to a variant constructor: (enum, tag index). Scans the
    /// type_slots registry for `__variant_{name}`; ambiguous names error —
    /// bare construction requires unique variant names.
    pub(crate) fn enum_variant_ctor(&self, name: &str) -> Option<(String, usize)> {
        self.ctx.enum_lowering.variant_ctor(name)
    }

    /// Resolve a match variant's declared payload type against the concrete
    /// scrutinee. `scrut_ty` is the enum's instance type (`Result<Frame,String>`
    /// or bare `Box`); `vname` may be qualified. Generic enum params are
    /// substituted with the scrutinee's concrete args — the same substitution
    /// `resolve_field_type` performs for struct members. 2026-10-05 (json.bv):
    /// variant bindings previously hardcoded Int.
    pub(crate) fn enum_payload_type(&self, scrut_ty: &Type, vname: &str) -> Option<Type> {
        self.ctx
            .enum_lowering
            .variant(scrut_ty, vname)?
            .payload
            .clone()
    }

    fn emit_owned_object_payload(
        &mut self,
        out: &mut String,
        indent: &str,
        scrutinee: &str,
        ty: &Type,
    ) -> TypedRegister {
        // 2026-11-01: an inline payload points inside its enum's image, which
        // may be a caller stack slot. A bound object is an owning value and
        // can escape via a return, collection or field. Copy its byte image;
        // retire the copy only with a proved non-retaining projection consumer.
        let name = object_payload_name(ty).expect("inline object payload type");
        let bytes = self.struct_type_size(name);
        let base = self.fun.gen_reg();
        let source = self.fun.gen_reg();
        let owned = self.fun.gen_reg();
        let handle = self.fun.gen_reg();
        let width = format!("i{}", self.ctx.int_bits);
        writeln!(out, "{indent}{base} = inttoptr {width} {scrutinee} to ptr").ok();
        writeln!(
            out,
            "{indent}{source} = getelementptr i64, ptr {base}, i64 1"
        )
        .ok();
        writeln!(out, "{indent}{owned} = call ptr @malloc(i64 {bytes})").ok();
        self.emit_memcpy(out, indent, &owned, &source, &bytes.to_string());
        writeln!(out, "{indent}{handle} = ptrtoint ptr {owned} to {width}").ok();
        TypedRegister {
            name: handle,
            ty: ty.clone(),
        }
    }

    /// Copy/construct a small object payload directly into the enum image.
    /// The layout planner marks an object payload inline only for internal
    /// enums; exported enums keep the boxed handle.
    fn emit_inline_object_payload(
        &mut self,
        out: &mut String,
        indent: &str,
        object: InlineObjectPayload<'_>,
    ) {
        let payload = self.fun.gen_reg();
        writeln!(
            out,
            "{}{} = getelementptr i8, ptr {}, i64 8",
            indent, payload, object.image
        )
        .ok();
        let expected_name = object.expected.and_then(object_payload_name);
        if let Expr::StructLiteral {
            type_name, fields, ..
        } = object.arg
        {
            if expected_name.is_none() || expected_name == Some(type_name.as_str()) {
                self.emit_struct_literal_fields(
                    out,
                    indent,
                    StructImage {
                        type_name,
                        fields,
                        base_ptr: &payload,
                    },
                );
                return;
            }
        }
        let value = self.emit_expr(out, object.arg, indent);
        let object_name = expected_name
            .or_else(|| object_payload_name(&value.ty))
            .unwrap_or_else(|| panic!("inline object payload without a concrete object type"));
        let handle = self.adapt_to_i64(out, indent, &value);
        let source = self.fun.gen_reg();
        self.inttoptr_word(out, indent, &source, &handle);
        let bytes = self.struct_type_size(object_name);
        assert!(
            bytes > 0 && bytes <= object.payload_words as u64 * 8,
            "inline object payload {object_name} is {bytes} bytes, image allows {}",
            object.payload_words * 8
        );
        self.emit_memcpy(out, indent, &payload, &source, &bytes.to_string());
    }

    fn emit_enum_payload(
        &mut self,
        out: &mut String,
        indent: &str,
        payload: EnumPayload<'_>,
    ) -> Option<String> {
        if payload.args.is_empty() {
            return Some("0".to_string());
        }
        let inline_object = payload
            .layout
            .and_then(|l| {
                l.variant_payload_inline_object
                    .get(payload.tag_idx)
                    .copied()
            })
            .unwrap_or(false);
        if inline_object && payload.args.len() == 1 {
            let payload_words = payload
                .layout
                .and_then(|l| l.variant_payload_words.get(payload.tag_idx).copied())
                .unwrap_or(1);
            self.emit_inline_object_payload(
                out,
                indent,
                InlineObjectPayload {
                    image: payload.image,
                    arg: &payload.args[0],
                    expected: payload.expected,
                    payload_words,
                },
            );
            return None;
        }
        let inline_enum = payload
            .layout
            .and_then(|l| l.variant_payload_inline.get(payload.tag_idx).copied())
            .unwrap_or(false);
        if inline_enum {
            return self.emit_inline_enum_payload(out, indent, payload);
        }
        self.emit_boxed_enum_payload(out, indent, payload)
    }

    fn emit_inline_enum_payload(
        &mut self,
        out: &mut String,
        indent: &str,
        payload: EnumPayload<'_>,
    ) -> Option<String> {
        let nested = self.fun.gen_reg();
        writeln!(
            out,
            "{}{} = getelementptr i64, ptr {}, i64 1",
            indent, nested, payload.image
        )
        .ok();
        let arg_is_ctor = payload.args.len() == 1
            && match &payload.args[0] {
                Expr::Call(n, _, _) => self.enum_variant_ctor(n).is_some(),
                Expr::Field(_, n) => self.enum_variant_ctor(n).is_some(),
                _ => false,
            };
        if arg_is_ctor {
            let saved_slot = self.fun.enum_construct_slot.take();
            self.fun.enum_construct_slot = Some(nested);
            let _ = self.emit_expr(out, &payload.args[0], indent);
            self.fun.enum_construct_slot = saved_slot;
            return None;
        }
        let value = self.emit_expr(out, &payload.args[0], indent);
        let nested_layout = payload
            .expected
            .and_then(|t| self.enum_layout(t))
            .or_else(|| self.enum_layout(&value.ty));
        let Some(nested_layout) = nested_layout else {
            return Some(self.adapt_to_i64(out, indent, &value));
        };
        let handle = self.adapt_to_i64(out, indent, &value);
        let source = self.fun.gen_reg();
        self.inttoptr_word(out, indent, &source, &handle);
        self.emit_word_image_copy(
            out,
            indent,
            WordImageCopy {
                source: &source,
                destination: &nested,
                words: nested_layout.image_words,
            },
        );
        None
    }

    fn emit_boxed_enum_payload(
        &mut self,
        out: &mut String,
        indent: &str,
        payload: EnumPayload<'_>,
    ) -> Option<String> {
        let value = if payload.args.len() == 1 {
            self.emit_contextual_operand(out, &payload.args[0], payload.expected, indent)
        } else {
            let tuple = self.fun.gen_reg();
            let elems = match payload.expected {
                Some(Type::Tuple(types)) => TupleElems::Contextual(payload.args, types),
                _ => TupleElems::Ast(payload.args),
            };
            self.emit_tuple(out, &tuple, &elems, indent)
        };
        // 2026-12-20: Use the emitted width; wasm32 struct payloads are emitted as i32 even when their type reports i64.
        let handle_llvm = self.emitted_operand_width(out, &value);
        let word = if matches!(handle_llvm.as_str(), "i8" | "i16" | "i32") {
            let widened = self.fun.gen_reg();
            writeln!(
                out,
                "{}{} = zext {} {} to i64",
                indent, widened, handle_llvm, value.name
            )
            .ok();
            self.fun.record_value_width(&widened, "i64");
            widened
        } else {
            self.adapt_to_i64(out, indent, &value)
        };
        Some(word)
    }

    pub(super) fn resolve_constructor_enum(&self, variant: &str) -> Option<Type> {
        self.fun
            .expected_enum_type
            .clone()
            .filter(|ty| self.ctx.enum_lowering.variant(ty, variant).is_some())
            .or_else(|| {
                self.enum_variant_ctor(variant)
                    .map(|(name, _)| Type::Custom(name))
            })
    }

    /// Emit a variant constructor: box {tag, payload} → i64 handle.
    pub(crate) fn emit_enum_construct(
        &mut self,
        out: &mut String,
        v: &str,
        tag_idx: usize,
        args: &[Expr],
        indent: &str,
    ) -> TypedRegister {
        // 2026-08-26 (Track B): SPEC §8.3 — multi-payload variants store a
        // Tuple payload. Wrap 2+ args in one tuple expression; its boxed
        // handle lands in the payload slot, and EnumVariant binding
        // sub-patterns extract elements from that image symmetrically.
        let payload_exprs: Vec<Expr> = args.to_vec();
        let _ = payload_exprs;
        // 2026-11-12: collection elements can have no ambient enum type, or
        // inherit an enclosing value's type. Resolve the constructor before
        // sizing/selecting its image so nested payload stores fit. Remove only
        // when every constructor arrives with its verified concrete destination.
        let saved_expected_enum = self.resolve_constructor_enum(v);
        let inline_slot = self.fun.enum_construct_slot.take();
        let out_used = inline_slot.is_none()
            && self.fun.enum_return_context
            && !self.fun.enum_out_busy
            && self.fun.enum_out_slot.is_some()
            && saved_expected_enum.as_ref() == self.fun.enum_out_type.as_ref();
        if out_used {
            self.fun.enum_out_busy = true;
        }
        let (raw, img) = if let Some(slot) = inline_slot {
            (slot.clone(), slot)
        } else if out_used {
            let slot = self.fun.enum_out_slot.clone().unwrap();
            (slot.clone(), slot)
        } else {
            let bytes = self.enum_image_words(saved_expected_enum.as_ref()) * 8;
            let raw = self.fun.gen_reg();
            writeln!(out, "{}{} = call ptr @malloc(i64 {})", indent, raw, bytes).ok();
            let img = self.fun.gen_reg();
            writeln!(out, "{}{} = bitcast ptr {} to ptr", indent, img, raw).ok();
            (raw, img)
        };
        let tag_slot = self.fun.gen_reg();
        writeln!(
            out,
            "{}{} = getelementptr i64, ptr {}, i64 0",
            indent, tag_slot, img
        )
        .ok();
        writeln!(out, "{}store i64 {}, ptr {}", indent, tag_idx, tag_slot).ok();

        // 2026-10-21 (B0 nested enum layout): propagate the concrete enum
        // instance to payload constructors. `Ok(TcpState.X)` sees
        // TcpState, not the generic T payload.
        // The expected type may be stale from an enclosing constructor
        // (`AdmissionError` around `OwnedOperationJob(WorkerTag)`). Only use it
        // when this variant actually belongs to that enum; otherwise resolve
        // the constructor's own enum from the plan-owned tag index.
        let payload_expected = saved_expected_enum
            .as_ref()
            .and_then(|t| self.enum_payload_type(t, v));
        if std::env::var_os("BRIEV_DIAG_ENUM_TYPE").is_some() {
            let layout = saved_expected_enum
                .as_ref()
                .and_then(|t| self.enum_layout(t));
            eprintln!(
                "diag enum: variant='{}' expected={:?} payload={:?} layout={:?}",
                v, saved_expected_enum, payload_expected, layout
            );
        }
        if payload_expected.is_some() {
            self.fun.expected_enum_type = payload_expected.clone();
        }

        // 2026-10-21 (B3 nested enum layout): a direct nested enum payload is
        // written into the outer image's payload words; the outer payload word
        // is the nested tag, not a handle. Non-constructor/variable payloads
        // still store a handle.
        let layout = saved_expected_enum
            .as_ref()
            .and_then(|t| self.enum_layout(t));
        let payload_i64 = self.emit_enum_payload(
            out,
            indent,
            EnumPayload {
                args,
                image: &img,
                expected: payload_expected.as_ref(),
                layout: layout.as_ref(),
                tag_idx,
            },
        );
        if let Some(payload_i64) = payload_i64 {
            let payload_slot = self.fun.gen_reg();
            writeln!(
                out,
                "{}{} = getelementptr i64, ptr {}, i64 1",
                indent, payload_slot, img
            )
            .ok();
            writeln!(
                out,
                "{}store i64 {}, ptr {}",
                indent, payload_i64, payload_slot
            )
            .ok();
        }
        let handle = self.fun.gen_reg();
        let hw = format!("i{}", self.ctx.int_bits);
        writeln!(out, "{}{} = ptrtoint ptr {} to {}", indent, handle, raw, hw).ok();
        self.fun.expected_enum_type = saved_expected_enum;
        if out_used {
            self.fun.enum_out_busy = false;
        }
        TypedRegister {
            name: handle,
            ty: Type::int(),
        }
    }

    /// 2026-10-13 (static trait-constrained generics, SPEC §8.6, S6-M2):
    /// monomorphize a call to a generic defn. If `name` is a registered generic
    /// defn, infer its type params' concrete bindings from the argument
    /// registers, emit (once) a specialized copy under a mangled symbol with
    /// the concrete types substituted into its params/return/body, and emit the
    /// call to that symbol. `None` when `name` is not a generic defn or the
    /// instantiation cannot be inferred — the caller falls back to the ordinary
    /// (type-erased) path. The specialization gives the body concrete parameter
    /// types so trait-method calls inside it resolve (via M1) to real members.
    fn try_emit_monomorphized_generic_call(
        &mut self,
        out: &mut String,
        v: &str,
        name: &str,
        arg_regs: &[TypedRegister],
        indent: &str,
    ) -> Option<TypedRegister> {
        let type_params = self.ctx.generic_defn_type_params.get(name).cloned()?;
        if type_params.is_empty() {
            return None;
        }
        let defn = self.ctx.generic_defns.get(name).cloned()?;
        // Infer each type param's concrete binding by unifying the declared
        // parameter types against the argument registers' concrete types.
        let mut subst: std::collections::HashMap<String, Type> = std::collections::HashMap::new();
        for (idx, (_, declared)) in defn.parameters.iter().enumerate() {
            if let Some(reg) = arg_regs.get(idx) {
                unify_generic_binding(declared, &reg.ty, &type_params, &mut subst);
            }
        }
        // Every type param must be bound to a concrete type for the
        // specialization to be meaningful; otherwise fall back.
        // 2026-10-14 (fix): the old `all(Type::Custom)` guard rejected every
        // COMPOUND concrete arg (`Result<List<String>, Int>`), so its call
        // sites fell back to the plain never-emitted name and the link
        // failed (`use of undefined value '@is_err'`, fs_smoke roundtrip).
        // Compound types now flow: mangle_specialization encodes them safely.
        let concrete: Vec<Type> = type_params
            .iter()
            .map(|param| subst.get(param).cloned())
            .collect::<Option<Vec<_>>>()?;
        let mangled = mangle_specialization(name, &concrete);
        // Enqueue the specialization once (dedup across call sites). Register
        // its ABI metadata so the call tail resolves params/return/state.
        if self
            .ctx
            .emitted_defn_specializations
            .insert(mangled.clone())
        {
            let param_tys: Vec<Type> = defn
                .parameters
                .iter()
                .map(|(_, ty)| crate::typechecker::substitute_type(ty, &subst))
                .collect();
            self.ctx.defn_params.insert(mangled.clone(), param_tys);
            let ret_tys: Vec<Type> = self
                .ctx
                .defn_return_types
                .get(name)
                .cloned()
                .unwrap_or_default()
                .iter()
                .map(|ty| crate::typechecker::substitute_type(ty, &subst))
                .collect();
            self.ctx.defn_return_types.insert(mangled.clone(), ret_tys);
            // The specialization needs state iff the base defn does OR a
            // concrete type it is specialized onto has a state-taking member.
            // 2026-10-15 (type-dependent member statefulness): the base
            // (type-agnostic) verdict cannot see that a trait default like
            // `put_cstr` resolves its bare `put_bytes` call to the concrete
            // `GrowBuf.put_bytes` (→ `grow_to_fit` → `Malloc#`, stateful) under
            // `S = GrowBuf`, while `S = ByteBuf` resolves to a stateless member.
            // So OR in whether ANY concrete binding has a stateful member — the
            // specialized body may reach it. Over-approximation (an unused but
            // threaded `%state` param) is sound and harmless; the alternative
            // of walking the specialized body to resolve exact member calls is
            // more fragile for no observable gain. See
            // export_abi::type_stateful_members.
            let base_needs = self.ctx.defn_needs_state.get(name).copied().unwrap_or(true);
            let concrete_member_stateful = concrete.iter().any(|ty| {
                concrete_type_name(ty).is_some_and(|n| self.ctx.type_stateful_members.contains(n))
            });
            let needs_state = base_needs || concrete_member_stateful;
            self.ctx
                .defn_needs_state
                .insert(mangled.clone(), needs_state);
            // A specialization is live by construction — it exists only because
            // a live call site referenced it, and it is always emitted via the
            // worklist drain. Root it so the defn-liveness IR-scan net (which
            // iterates defn_params ∖ live_defns) does not flag the emitted call.
            self.ctx.live_defns.insert(mangled.clone());
            self.ctx
                .pending_defn_specializations
                .push((mangled.clone(), name.to_string(), subst));
        }
        Some(self.finish_user_call(out, v, &mangled, arg_regs, indent))
    }

    /// 2026-10-13 (static trait-constrained generics, SPEC §8.6, S6-M1):
    /// resolve a bare free call `name(arg0, …)` to a member of `arg0`'s obj
    /// type (UFCS). `None` when `name` is a known top-level defn (never shadow
    /// one), when there are no args, or when arg0's type is not an obj
    /// providing a member `name` — the caller then emits the ordinary call.
    /// The receiver is arg0; the remaining registers are the member's value
    /// arguments. Dispatches through the same inline member path the `.m()`
    /// form uses (`prefix: None` — the boxed-self convention for a struct value).
    fn try_emit_free_call_as_member(
        &mut self,
        out: &mut String,
        v: &str,
        name: &str,
        arg_regs: &[TypedRegister],
        indent: &str,
    ) -> Option<TypedRegister> {
        if self.ctx.defn_params.contains_key(name) {
            return None; // a real top-level defn — not a UFCS member call
        }
        let (recv_reg, _rest) = arg_regs.split_first()?;
        let type_name = self.resolve_obj_key(&recv_reg.ty)?;
        let members = self
            .ctx
            .obj_members
            .get(&type_name)
            .cloned()
            .unwrap_or_default();
        let member = members
            .iter()
            .find(|m| member_briev_name(m) == name)
            .cloned()?;
        // emit_member_body binds the member's parameters POSITIONALLY from
        // arg_regs over the FULL parameter list (including the `this`/`Self`
        // receiver param). For a free call `bump(this, amount)` the arguments
        // already line up with `[this, amount]`, so pass the whole arg list;
        // arg0 doubles as the self-binding receiver via `recv_reg`.
        let member_args: Vec<(String, Type)> = arg_regs
            .iter()
            .map(|reg| (reg.name.clone(), reg.ty.clone()))
            .collect();
        let recv = recv_reg.clone();
        Some(self.emit_member_body(
            out,
            v,
            MemberInvocation {
                recv_reg: &recv,
                type_name: &type_name,
                member: &member,
                arg_regs: &member_args,
                prefix: None,
            },
            indent,
        ))
    }

    /// 2026-12-14 (#231): let initializers and call arguments compute inputs,
    /// not the enclosing return. Keep the boxed-return lifetime policy and
    /// let explicit nested terms establish their own destination. Retire when
    /// destinations travel explicitly with the result-producing operand.
    pub(super) fn with_enum_input<T>(&mut self, emit: impl FnOnce(&mut Self) -> T) -> T {
        let returning = self.fun.enum_return_context;
        if self.fun.enum_out_slot.is_some() {
            self.fun.enum_return_context = false;
        }
        let value = emit(self);
        self.fun.enum_return_context = returning;
        value
    }

    /// 2026-11-05 (H4 slice D): the user-call path, dual-fueled. `hir_args`
    /// (with the same-length `args` reconstruction) lets argument leaves emit
    /// natively via `emit_hir_operand`; `None` is the pure-AST path. Returns
    /// `None` only for `None`-hir callers — the AST path is infallible.
    pub(crate) fn emit_user_call_args(
        &mut self,
        out: &mut String,
        v: &str,
        name: &str,
        hir_args: Option<&[crate::hir::expr::HirExpr]>,
        args: &[Expr],
        indent: &str,
    ) -> Option<TypedRegister> {
        // 2026-08-06 (fix): a closure-let call goes INDIRECT through its env
        // block — load the value (env address), then the fn_ptr, then call it
        // with the env as the first (hidden) parameter. This makes the closure
        // a real first-class value (it can be passed around), replacing the
        // inline-at-call-site lowering.
        // 2026-08-14 (stdlib-cleanup): a FUNCTION-TYPED PARAM (`f: T -> U`) is
        // a closure value received from the callee — its slot holds the env
        // block address, so calls to it go indirect too. Previously a bare
        // `call @f(...)` referenced an undefined symbol (broken IR) and
        // flattened the result to Int.
        if self.fun.closure_lets.contains_key(name) {
            let reg = self.emit_closure_indirect_call(out, name, args, indent);
            self.fun.invalidate_state_value_cache();
            return Some(reg);
        }
        let is_fn_param = self
            .fun
            .let_original_types
            .get(name)
            .or_else(|| self.fun.let_binding_types.get(name))
            .map(|t| matches!(t, Type::Function(_, _)))
            .unwrap_or(false);
        if is_fn_param {
            let reg = self.emit_closure_indirect_call(out, name, args, indent);
            self.fun.invalidate_state_value_cache();
            return Some(reg);
        }
        // 2026-07-16: P5 — Check if this is a foreign function; if so, use emit_frgn_call
        // Clone the sig to avoid borrowing self.ctx while self.emit_expr needs &mut self.
        let frgn_sig = self.ctx.frgn_map.get(name).cloned();
        if let Some(sig) = frgn_sig {
            let reg = self.emit_frgn_call(out, v, &sig, args, indent);
            self.fun.invalidate_state_value_cache();
            return Some(reg);
        }
        // 2026-07-14: collect typed registers so call includes argument types
        // 2026-08-14 (Iterable protocol, slice-6 literal args): a List-literal
        // argument (`iter_map([1,2,3], f)`) whose declared param type is a
        // Tier-2 collection MUST construct through the collection's own ops
        // (`op Init`/`op InsertAt`) — never the stale `[len][elems]` heap-seq
        // layout from emit_heap_seq. The adapter reads it back via `op Count`/
        // `op At`, which expect `[data@0, cap@1, len@2]`; a heap-seq literal
        // segfaulted in iter_map_loop (length read from slot 0 = data ptr).
        // Mirrors the typed-local-let path (emit_stmt.rs:363-377).
        let arg_regs: Vec<TypedRegister> = {
            let fn_params = self.ctx.defn_params.get(name).cloned();
            args.iter()
                .enumerate()
                .map(|(i, a)| -> Option<TypedRegister> {
                    if let Some(reg) = self.try_emit_contextual_literal(
                        out,
                        a,
                        fn_params.as_ref().and_then(|p| p.get(i)),
                        indent,
                    ) {
                        return Some(reg);
                    }
                    // 2026-08-18 (BUGS.md defn-param mutation): a POOLED
                    // INSTANCE used as a VALUE (a defn argument) has no scalar
                    // register — its fields live in the state's pooled columns
                    // and the identifier arm would emit an undefined `@name`
                    // global. BOX it (malloc + copy the columns) so the callee
                    // receives a real handle and its member mutations persist.
                    // 2026-09-24 (name shadowing): only a name with NO local
                    // register takes this path — a defn param/let of the same
                    // name shadows the top-level instance (box_pooled in a
                    // stateless body emitted %state GEPs; and the callee got
                    // the global instead of the argument — BUGS.md 2026-09-24).
                    if let crate::ast::Expr::Identifier(arg_name) = a {
                        if self.get_local(arg_name).is_none()
                            && self.unpacked_instance_prefix(arg_name).is_some()
                        {
                            if let Some(reg) = self.box_pooled_instance_value(out, indent, arg_name)
                            {
                                return Some(reg);
                            }
                        }
                    }
                    // 2026-12-02 (#202 re-disposition): a DEFN NAME passed as
                    // an argument at a function-typed parameter position
                    // (`apply1(inc, 5)`) is lowered to the env-block
                    // representation a lambda produces — a heap `[fn_ptr]`
                    // block whose slot 0 holds the defn's symbol. The callee
                    // receives an i64 handle and calls it through the same
                    // indirect-closure machinery (`emit_closure_indirect_call`);
                    // a zero-capture defn closure and a lambda share the
                    // layout. A LOCAL of the same name (a let-bound closure
                    // value) is NOT taken here — its register already holds
                    // the env address and the normal marshaling applies.
                    if let crate::ast::Expr::Identifier(arg_name) = a {
                        let param_ty = fn_params.as_ref().and_then(|p| p.get(i));
                        if matches!(param_ty, Some(Type::Function(_, _)))
                            && self.get_local(arg_name).is_none()
                            && self.ctx.defn_params.contains_key(arg_name)
                        {
                            return Some(self.emit_defn_as_closure_value(out, indent, arg_name));
                        }
                    }
                    // 2026-10-23 (nested enum layout): an enum-typed
                    // argument inherits the callee parameter's concrete type,
                    // so nested constructors choose the same inline image the
                    // callee's match lowering will read.
                    let saved_expected = self.fun.expected_enum_type.clone();
                    if let Some(pt) = fn_params.as_ref().and_then(|p| p.get(i)) {
                        if self.enum_layout(pt).is_some() {
                            self.fun.expected_enum_type = Some(pt.clone());
                        }
                    }
                    // The call's own preallocated image is also unavailable
                    // to its arguments. Restore it even on a declined HIR path.
                    let destination = self.fun.sret_call_slot.take();
                    // 2026-12-23: a direct float literal passed to a
                    // declared-width parameter (`take_d(0.1)`) must be encoded
                    // at that width in one step. The parameter type is known
                    // here; `adapt_arg_to_param` below only widens an
                    // already-rounded register, which cannot recover a
                    // binary64 decimal from a binary32 hop.
                    self.fun.pending_float_width = None;
                    if let Some(pt) = fn_params.as_ref().and_then(|p| p.get(i)) {
                        self.prime_float_literal_width(Some(pt), a);
                    }
                    let emitted = self.with_enum_input(|backend| match hir_args {
                        Some(h) => backend.emit_hir_operand(out, &h[i], indent),
                        None => Some(backend.emit_expr(out, a, indent)),
                    });
                    self.fun.pending_float_width = None;
                    self.fun.sret_call_slot = destination;
                    self.fun.expected_enum_type = saved_expected;
                    let emitted = emitted?;
                    // 2026-08-22 (Phase 3b): a member flowing into a
                    // structural-sum parameter is boxed into the tagged
                    // union representation at the boundary.
                    if let Some(pt) = fn_params.as_ref().and_then(|p| p.get(i)) {
                        if matches!(pt, Type::Union(_)) && *pt != emitted.ty {
                            return Some(self.wrap_union_value(out, indent, &emitted, pt));
                        }
                    }
                    // 2026-11-19 (literal coercion ABI): the typechecker
                    // ADMITS a Decimal literal at a Float parameter
                    // (`try_coerce_via_parse` — `fround(7)` is designed to
                    // work), which is a promise that the emitter must keep:
                    // convert the argument to the declared representation
                    // instead of passing the integer bits into a float
                    // parameter. Without this the emitted module carries
                    // `call float @f(i64 %lit)` against `define float @f(float)`,
                    // which the emitted-module check rejects — the program
                    // cannot run at all. Same question, one owner: the
                    // declared parameter type.
                    if let Some(pt) = fn_params.as_ref().and_then(|p| p.get(i)) {
                        if let Some(conv) = self.adapt_arg_to_param(out, indent, &emitted, pt) {
                            return Some(conv);
                        }
                    }
                    Some(emitted)
                })
                .collect::<Option<Vec<_>>>()?
        };
        // 2026-12-18 (GAP-09): argument expressions have finished emitting.
        // Harvest their widths once, before either call-marshaling branch.
        // The stateful branch used to harvest inside its per-argument loop,
        // while the stateless branch relied on unrelated intervening statements
        // to populate the channel; a match-bound struct payload then reached a
        // stateless call as `call i32 @useS(ptr %t)` with %t defined i64.
        self.harvest_emitted_widths(out);
        // 2026-10-13 (static trait-constrained generics, SPEC §8.6, S6-M2):
        // a trait-bounded generic defn (`bump_twice<T: Counter>`) is emitted
        // ONCE type-erased, so inside its body `this: T` and a trait call on
        // it dangles (`@bump` undefined). Specialize per concrete instantiation
        // instead: infer the concrete type args from the argument registers,
        // emit (once) a monomorphized copy whose params carry the concrete
        // types, and call that specialization. Inside the specialization `this`
        // is the concrete type, so M1 (below) resolves the trait method.
        if let Some(reg) = self.try_emit_monomorphized_generic_call(out, v, name, &arg_regs, indent)
        {
            self.fun.invalidate_state_value_cache();
            return Some(reg);
        }
        // 2026-10-13 (static trait-constrained generics, SPEC §8.6, S6-M1):
        // free-call UFCS. A bare call `name(a, …)` that is NOT a top-level
        // defn, whose first argument's concrete type is an obj providing a
        // member `name`, dispatches to that member (the receiver is arg0) —
        // the same inline path the `.m()` method form uses, and the same UFCS
        // the typechecker applies. This is what resolves `bump(this, amount)`
        // inside a monomorphized trait-generic body (`this: Tally`).
        if let Some(reg) = self.try_emit_free_call_as_member(out, v, name, &arg_regs, indent) {
            self.fun.invalidate_state_value_cache();
            return Some(reg);
        }
        Some(self.finish_user_call(out, v, name, &arg_regs, indent))
    }

    /// 2026-10-23 (tail-loop lowering): turn a direct self-call in a lowered
    /// defn into the loop backedge. Every parameter slot holds one i64 word;
    /// a carrier parameter additionally receives an ownership copy of the
    /// nested image before its stable handle is installed.
    fn try_emit_tail_loop_backedge(
        &mut self,
        out: &mut String,
        name: &str,
        arg_regs: &[TypedRegister],
        indent: &str,
    ) -> Option<TypedRegister> {
        self.fun.invalidate_state_value_cache();
        let v = self.fun.gen_reg();
        if self.fun.tail_loop_fn.as_deref() != Some(name) {
            return None;
        }
        let header = self.fun.tail_loop_header.clone()?;
        let slots = self.fun.tail_param_slots.clone();
        if slots.len() != arg_regs.len() {
            return None;
        }
        let param_tys = self.ctx.defn_params.get(name).cloned()?;
        let carriers = self
            .ctx
            .generalized_destination_ownership
            .recursive_carrier_obligations(name);
        let mut carrier_slots = std::collections::HashMap::new();
        for carrier in carriers {
            let Some(hidden) = self.fun.carrier_params.get(&carrier.param_index).cloned() else {
                continue;
            };
            let words = param_tys
                .get(carrier.param_index)
                .map(|ty| self.enum_image_words(Some(ty)))
                .unwrap_or(2);
            carrier_slots.insert(carrier.param_index, (hidden, words));
        }
        // 2026-11-16 (M2 tail-loop owned destruction): the arguments are already
        // evaluated into `arg_regs`, so the previous value in each owned slot is
        // dead here. The `first` bit skips iteration 1: that value came from the
        // caller and is not this frame's to free.
        self.emit_tail_owned_slot_release(out, indent);
        for (index, reg) in arg_regs.iter().enumerate() {
            let Some((_, slot)) = slots.get(index) else {
                return None;
            };
            let value = self.adapt_to_i64(out, indent, reg);
            if let Some((hidden, words)) = carrier_slots.get(&index).cloned() {
                let src = self.fun.gen_reg();
                self.inttoptr_word(out, indent, &src, &value);
                self.emit_word_image_copy(
                    out,
                    indent,
                    WordImageCopy {
                        source: &src,
                        destination: &hidden,
                        words,
                    },
                );
                let handle = self.fun.gen_reg();
                writeln!(out, "{}{} = ptrtoint ptr {} to i64", indent, handle, hidden).ok();
                writeln!(out, "{}store i64 {}, ptr {}", indent, handle, slot).ok();
            } else {
                writeln!(out, "{}store i64 {}, ptr {}", indent, value, slot).ok();
            }
        }
        writeln!(out, "{}br label %{}", indent, header).ok();
        self.fun.cur_block = Some(header);
        self.fun.terminated = true;
        self.fun.tail_loop_backedge = true;
        self.fun.invalidate_state_value_cache();
        let ty = self
            .ctx
            .defn_return_types
            .get(name)
            .and_then(|types| types.first().cloned())
            .unwrap_or_else(Type::int);
        Some(TypedRegister {
            name: v.to_string(),
            ty,
        })
    }

    /// 2026-11-16 (M2 tail-loop owned destruction): release the loop-carried
    /// owned storage the backedge is about to overwrite.
    ///
    /// The frontend records an owned slot only when every call site hands over
    /// a value this frame owns (an inline fresh allocation, never the caller's
    /// own storage), so the value in the slot is dead here — from the first
    /// backedge on — and this frame is its owner. The value is bound under the
    /// parameter's own name while the shared release lane runs, so the arena
    /// skip (String) and the `coll_destroy` availability gate (List) apply
    /// unchanged instead of being re-derived here.
    fn emit_tail_owned_slot_release(&mut self, out: &mut String, indent: &str) {
        self.emit_tail_owned_releases(out, indent, false)
    }

    /// 2026-11-16 (M2 tail-loop owned destruction): the exit side of the same
    /// release. When the base case returns a value of its own, the loop's last
    /// slot value has no owner and must be freed here; when the base case hands
    /// the slot value to the caller it must not be.
    ///
    /// `ret_reg` is the register being returned. A slot whose parameter binding
    /// IS that register is being handed to the caller, so it is skipped — a
    /// backend-side guard that holds even if the frontend's `exit_transfers`
    /// verdict is wrong, which is the difference between a leak and a
    /// use-after-free.
    pub(super) fn emit_tail_owned_exit_release(
        &mut self,
        out: &mut String,
        indent: &str,
        ret_reg: &str,
    ) {
        let owned: Vec<crate::backend::llvm::context::TailOwnedSlot> = self
            .fun
            .tail_owned_slots
            .iter()
            .filter(|os| !os.exit_transfers)
            .filter(|os| self.fun.let_bindings.get(&os.param).map(String::as_str) != Some(ret_reg))
            .cloned()
            .collect();
        self.emit_tail_owned_releases_of(out, indent, owned, true)
    }

    /// Shared body of the backedge and exit owned-slot releases.
    fn emit_tail_owned_releases(&mut self, out: &mut String, indent: &str, at_exit: bool) {
        let owned: Vec<crate::backend::llvm::context::TailOwnedSlot> =
            self.fun.tail_owned_slots.clone();
        self.emit_tail_owned_releases_of(out, indent, owned, at_exit)
    }

    /// Destructor emission for one batch of owned slots; `at_exit` only decides
    /// whether the `first` bit is cleared.
    fn emit_tail_owned_releases_of(
        &mut self,
        out: &mut String,
        indent: &str,
        owned: Vec<crate::backend::llvm::context::TailOwnedSlot>,
        at_exit: bool,
    ) {
        if owned.is_empty() {
            return;
        }
        self.fun.invalidate_state_value_cache();
        let param_tys = self
            .fun
            .tail_loop_fn
            .clone()
            .and_then(|n| self.ctx.defn_params.get(&n).cloned())
            .unwrap_or_default();
        for os in owned {
            // A `first` bit exists only where the caller's value is not the
            // loop's to free: skip both the free and, at the backedge, mark the
            // slot transferred to the loop.
            let skip = os.flag.as_ref().map(|flag| {
                let first = self.fun.gen_reg();
                writeln!(out, "{indent}{first} = load i1, ptr {flag}").ok();
                if !at_exit {
                    writeln!(out, "{indent}store i1 false, ptr {flag}").ok();
                }
                let frees = self.fun.next_reg_with_prefix("tore");
                let keep = self.fun.next_reg_with_prefix("tokp");
                writeln!(out, "{indent}br i1 {first}, label {keep}, label {frees}").ok();
                // `next_reg_with_prefix` returns the `%name` form for
                // references; a label DEFINITION carries no `%`.
                writeln!(out, "{}:", frees.trim_start_matches('%')).ok();
                keep
            });
            let raw = self.fun.gen_reg();
            writeln!(out, "{indent}{raw} = load i64, ptr {}", os.slot).ok();
            let ty = param_tys.get(os.index).cloned().unwrap_or_else(Type::int);
            let native = if self.tail_loop_binding_is_i64(&ty) {
                raw
            } else {
                self.adapt_from_i64(out, indent, &raw, &ty)
            };
            let saved = self.fun.let_bindings.insert(os.param.clone(), native);
            super::emit_hir_stmt::emit_release_owned_statement(
                self, out, os.storage, &os.param, indent,
            );
            match saved {
                Some(binding) => {
                    self.fun.let_bindings.insert(os.param.clone(), binding);
                }
                None => {
                    self.fun.let_bindings.remove(&os.param);
                }
            }
            if let Some(keep) = skip {
                writeln!(out, "{indent}br label {keep}").ok();
                writeln!(out, "{}:", keep.trim_start_matches('%')).ok();
            }
        }
        self.fun.invalidate_state_value_cache();
    }

    /// 2026-10-27: enum/Result handles use target-width call ABI even when
    /// the generic type's fallback `llvm_type` is i64.
    fn call_param_llvm_type(&self, ty: &Type) -> String {
        match ty {
            Type::Custom(n) | Type::Applied(n, _) if self.is_enum_type_name(n) => {
                format!("i{}", self.ctx.int_bits)
            }
            _ => self.llvm_type(ty),
        }
    }

    /// 2026-10-13 (refactor for S6): the ABI-adapting call tail of
    /// `emit_user_call`, keyed by `callee`. Shared by the ordinary user-call
    /// path and the monomorphized-generic path (which passes the specialized
    /// symbol). Builds the argument list with %state threading and
    /// ptr/i64 marshalling from the callee's registered `defn_params`, then
    /// emits `call @callee`.
    /// 2026-11-05 (H4 slice D): HIR call dispatch — mirrors the AST Call arm
    /// (intrinsic / enum variant / struct constructor / user call). User
    /// calls emit their arguments through the dual-fueled loop, so covered
    /// leaves emit natively. `ast_args` must be the lossless reconstruction
    /// of `hir_args` (the caller guards reconstructibility BEFORE emission —
    /// the shared loop emits one argument at a time, and a mid-loop fallback
    /// would double-emit).
    pub(crate) fn emit_call_hir(
        &mut self,
        out: &mut String,
        v: &str,
        name: &str,
        hir_args: &[crate::hir::expr::HirExpr],
        ast_args: &[Expr],
        site: crate::backend::llvm::intrinsics::IntrinsicSite,
        indent: &str,
    ) -> Option<TypedRegister> {
        if name.ends_with('#') {
            self.fun.invalidate_state_value_cache();
            let reg = self.emit_intrinsic_call_dispatch(out, v, name, ast_args, site, indent);
            self.fun.invalidate_state_value_cache();
            return Some(reg);
        }
        if let Some((_enum_name, tag_idx)) = self.enum_variant_ctor(name) {
            let reg = self.emit_enum_construct(out, name, tag_idx, ast_args, indent);
            self.fun.invalidate_state_value_cache();
            return Some(reg);
        }
        if self.ctx.struct_types.contains_key(name) {
            let fields: Vec<(String, Expr)> = self
                .ctx
                .struct_types
                .get(name)
                .cloned()
                .unwrap_or_default()
                .iter()
                .enumerate()
                .map(|(i, (fname, _))| {
                    let value = ast_args.get(i).cloned().unwrap_or_else(|| Expr::Decimal(0));
                    (fname.clone(), value)
                })
                .collect();
            let reg = self.emit_struct_literal(out, v, name, &fields, indent);
            self.fun.invalidate_state_value_cache();
            return Some(reg);
        }
        self.emit_user_call_args(out, v, name, Some(hir_args), ast_args, indent)
    }

    /// Pure-AST wrapper (infallible): every existing caller.
    pub(super) fn emit_user_call(
        &mut self,
        out: &mut String,
        v: &str,
        name: &str,
        args: &[Expr],
        indent: &str,
    ) -> TypedRegister {
        self.emit_user_call_args(out, v, name, None, args, indent)
            .expect("AST argument emission is infallible")
    }

    fn resolve_sret_destination(&mut self, name: &str, out: &mut String, indent: &str) -> String {
        // 2026-11-23 (#157): the BOUND let's own slot wins. A
        // tail-recursive body's hoisted `%hsret{i}` belongs to its
        // SELF-call; using it for a different sret callee made two
        // `let a = f(..)` / `let b = f(..)` bindings write the same
        // slot, so the second result overwrote the first (both
        // unwraps read the later value). The per-let slot is exact.
        if let Some(slot) = &self.fun.sret_call_slot {
            return slot.clone();
        }
        if let Some(slot) = self.fun.hoisted_sret_params.get(name) {
            return slot.clone();
        }
        // 2026-12-14 (#231): a payload call cannot overwrite the constructor
        // already filling the caller image. Retire with explicit destinations.
        if self.fun.enum_return_context && !self.fun.enum_out_busy {
            if let Some(slot) = &self.fun.enum_out_slot {
                return slot.clone();
            }
        }
        // 2026-12-18: a BOXED enum-returning function that returns an
        // sret callee must return a heap box, not a pointer into its own
        // frame. This escape check must precede entry-slot pooling:
        // otherwise the pooled alloca becomes the returned handle and
        // dangles after return (host_ipv4 -> parse_dotted_quad in the HTTP
        // client). Sret functions use %enum_out above.
        if self.fun.enum_return_context && self.fun.enum_out_slot.is_none() {
            let slot = self.fun.next_reg_with_prefix("esrt");
            let words = self.enum_image_words_for_defn(name);
            writeln!(
                out,
                "{indent}{slot} = call ptr @malloc({BOXED_WORD} {})",
                words * 8
            )
            .ok();
            return slot;
        }
        if let Some(slot) = self.take_sret_entry_slot(name) {
            return slot;
        }
        let slot = self.fun.next_reg_with_prefix("esrt");
        let words = self.enum_image_words_for_defn(name);
        writeln!(
            out,
            "{indent}{slot} = alloca {BOXED_WORD}, {BOXED_WORD} {words}"
        )
        .ok();
        slot
    }

    fn state_field_index_for_global_node(&self, node: crate::hir::ids::NodeId) -> Option<usize> {
        let name = self
            .hir_global_nodes
            .iter()
            .find_map(|(name, declaration)| (*declaration == node).then_some(name))?;
        self.ctx.field_index_map.get(name).copied()
    }

    /// PE-2 second consumer: after a direct call, invalidate exactly the
    /// cached state loads the settled effect summary says the callee may
    /// read, write or escape. Unknown calls, unproven summaries, unknown
    /// accesses, transitive parameter accesses and pointer-parameter aliasing
    /// clear all entries.
    fn invalidate_state_loads_after_call(&mut self, callee: &str) {
        use crate::hir::{FactStatus, MemoryAccess};
        // Mangled generic specializations are not represented by the
        // un-specialized HIR summary. Keep them opaque rather than inheriting
        // a type-parameter-insensitive base summary.
        let Some(def_id) = self.hir_top_level_defn_ids.get(callee).copied() else {
            self.fun.invalidate_state_value_cache();
            return;
        };
        let summary = match self.hir_fact_layer.effect_summary_for_callable(def_id) {
            FactStatus::Proven(summary) => summary.clone(),
            _ => {
                self.fun.invalidate_state_value_cache();
                return;
            }
        };
        if summary.may_escape || !summary.unknown_effect_sites.is_empty() {
            self.fun.invalidate_state_value_cache();
            return;
        }
        let pointer_params = self
            .hir_pointer_param_indices
            .get(&def_id)
            .cloned()
            .unwrap_or_default();
        let mut touched = Vec::new();
        for access in summary.reads.iter().chain(summary.writes.iter()) {
            match access {
                MemoryAccess::Global { declaration } => {
                    let Some(idx) = self.state_field_index_for_global_node(*declaration) else {
                        self.fun.invalidate_state_value_cache();
                        return;
                    };
                    touched.push(idx);
                }
                MemoryAccess::Param { callable, index } => {
                    // A transitive callee's parameter index is not in this
                    // callee's parameter list. We cannot map it back to the
                    // caller's arguments here, so clear everything.
                    if *callable != def_id || pointer_params.contains(index) {
                        self.fun.invalidate_state_value_cache();
                        return;
                    }
                }
                MemoryAccess::Local { .. } => {}
                MemoryAccess::Unknown => {
                    self.fun.invalidate_state_value_cache();
                    return;
                }
            }
        }
        for idx in touched {
            self.fun.invalidate_state_value_field(idx);
        }
    }

    fn finish_user_call(
        &mut self,
        out: &mut String,
        v: &str,
        callee: &str,
        arg_regs: &[TypedRegister],
        indent: &str,
    ) -> TypedRegister {
        let name = callee;
        if self.fun.tail_loop_fn.as_deref() == Some(name) && self.fun.tail_loop_header.is_some() {
            if let Some(reg) = self.try_emit_tail_loop_backedge(out, name, arg_regs, indent) {
                self.fun.invalidate_state_value_cache();
                return reg;
            }
        }
        // 2026-07-17: Look up defn parameter types for type adaptation.
        let defn_param_tys = self.ctx.defn_params.get(name).cloned();
        let is_defn = defn_param_tys.is_some();
        let mut call_args: Vec<String> = Vec::new();
        // 2026-09-23 (stateless-defn mechanism): a defn is called with the
        // hidden `%state` ONLY when it transitively needs state. Stateless
        // helpers (cstr doors over Load#/Alloc#, arithmetic lanes) are
        // emitted without the state param and called without it — gating on
        // defn_takes_state instead of bare defn_params membership keeps the
        // ABI consistent (previously every defn call passed %state).
        let takes_state = is_defn && self.ctx.defn_takes_state(name);
        let takes_plain = is_defn && self.plain_context_active() && self.ctx.defn_takes_plain(name);
        let takes_sret = is_defn && self.ctx.defn_sret.contains(name);
        let takes_object_sret = is_defn && self.ctx.defn_object_sret.contains(name);
        let hoisted = self.ctx.defn_hoisted_sret.get(name).cloned();
        let carriers = self
            .ctx
            .generalized_destination_ownership
            .recursive_carrier_obligations(name);
        let mut carrier_replace: std::collections::HashSet<usize> =
            std::collections::HashSet::new();
        let has_hidden = takes_state
            || takes_plain
            || takes_sret
            || takes_object_sret
            || hoisted.is_some()
            || !carriers.is_empty();
        if has_hidden {
            // The call prefix must match emit_definition's signature order:
            // state, plain, enum_out, object_out, hoisted sret slots, carriers,
            // then the user parameters. Hoisted slots used to be appended
            // before state, so a non-self call to a tail-recursive sret defn
            // shifted every argument and wrote its enum result through %state.
            if takes_state {
                call_args.push("ptr %state".to_string());
            }
            if takes_plain {
                let p = self.emit_plain_ptr_value(out, indent);
                call_args.push(format!("ptr {}", p));
            }
            if takes_sret {
                let slot = self.resolve_sret_destination(name, out, indent);
                call_args.push(format!("ptr {}", slot));
            }
            if takes_object_sret {
                let slot = self
                    .fun
                    .object_sret_call_slot
                    .clone()
                    .or_else(|| self.take_sret_entry_slot(name))
                    .unwrap_or_else(|| {
                        let slot = self.fun.next_reg_with_prefix("osrt");
                        let bytes = self.object_image_bytes_for_defn(name);
                        writeln!(out, "{}{} = alloca i8, i64 {}", indent, slot, bytes).ok();
                        slot
                    });
                call_args.push(format!("ptr {}", slot));
            }
            // 2026-10-21 (TCO-safe sret): hoisted slots are a separate hidden
            // prefix and apply even when the recursive defn needs no
            // state/plain/sret parameter.
            if let Some(callees) = hoisted.as_ref() {
                let self_call = self.fun.tail_loop_fn.as_deref() == Some(name);
                for callee in callees {
                    let slot = if self_call {
                        self.fun
                            .hoisted_sret_params
                            .get(callee)
                            .cloned()
                            .unwrap_or_else(|| "%hsret0".to_string())
                    } else {
                        let s = self.fun.next_reg_with_prefix("hsrt");
                        let words = self.enum_image_words_for_defn(callee);
                        writeln!(out, "{}{} = alloca i64, i64 {}", indent, s, words).ok();
                        s
                    };
                    call_args.push(format!("ptr {}", slot));
                }
            }
            // 2026-10-21 (nested carrier slots): loop-carried inline nested
            // state uses caller/recursive stable storage. At the ownership
            // boundary, copy the temporary nested image into the carrier;
            // unchanged carrier args pass the carrier directly.
            if !carriers.is_empty() {
                let self_call = self.fun.tail_loop_fn.as_deref() == Some(name);
                for carrier in &carriers {
                    let Some(arg) = arg_regs.get(carrier.param_index) else {
                        continue;
                    };
                    if !self_call {
                        let words = self
                            .ctx
                            .defn_params
                            .get(name)
                            .and_then(|tys| tys.get(carrier.param_index))
                            .map(|ty| self.enum_image_words(Some(ty)))
                            .unwrap_or(2);
                        let slot = self.fun.gen_reg();
                        writeln!(out, "{}{} = alloca i64, i64 {}", indent, slot, words).ok();
                        call_args.push(format!("ptr {}", slot));
                        continue;
                    }
                    let Some(hidden) = self.fun.carrier_params.get(&carrier.param_index).cloned()
                    else {
                        continue;
                    };
                    let original = format!("%arg{}", carrier.param_index);
                    if arg.name == original {
                        call_args.push(format!("ptr {}", hidden));
                        carrier_replace.insert(carrier.param_index);
                        continue;
                    }
                    let words = self
                        .ctx
                        .defn_params
                        .get(name)
                        .and_then(|tys| tys.get(carrier.param_index))
                        .map(|ty| self.enum_image_words(Some(ty)))
                        .unwrap_or(2);
                    let src = self.fun.gen_reg();
                    self.inttoptr_word(out, indent, &src, &arg.name);
                    self.emit_word_image_copy(
                        out,
                        indent,
                        WordImageCopy {
                            source: &src,
                            destination: &hidden,
                            words,
                        },
                    );
                    call_args.push(format!("ptr {}", hidden));
                    carrier_replace.insert(carrier.param_index);
                }
            }
            let param_tys = defn_param_tys.as_ref().unwrap();
            for (i, reg) in arg_regs.iter().enumerate() {
                // 2026-10-21 (nested carrier slots): in a recursive self-call,
                // the loop-carried argument *is* the carrier slot.
                if let Some(hidden) = self.fun.carrier_params.get(&i) {
                    call_args.push(format!("ptr {}", hidden));
                    continue;
                }
                if carrier_replace.contains(&i) {
                    continue;
                }
                // 2026-11-28 (obj_globals regression): harvest before reading,
                // and prefer THIS body's record. The any-epoch `.get()` answered
                // with a stale ptr fact from an earlier body that reused the
                // register name — an Int literal (`16` for buf_new's cap) then
                // marshaled as `ptrtoint ptr <i64>` (the fp_cast arm's
                // value_llvm_ty and this arm's reg_is_ptr both trusted it).
                self.harvest_emitted_widths(out);
                let value_llvm_ty = self
                    .fun
                    .value_llvm_ty
                    .get_current(&reg.name)
                    .cloned()
                    .or_else(|| self.fun.value_llvm_ty.get(&reg.name).cloned())
                    .unwrap_or_else(|| self.llvm_type(&reg.ty));
                // A boxed Bool/Char parameter is an i64 SSA register, but the
                // callee's native ABI parameter is i8/i32 on wasm32. Unbox at
                // the call boundary instead of forwarding the i64 register.
                let original_boxed = self
                    .fun
                    .let_bindings
                    .iter()
                    .find(|(_, value)| *value == &reg.name)
                    .and_then(|(binding, _)| self.fun.let_original_types.get(binding))
                    .map(|ty| self.is_boxed_int_type(ty))
                    .unwrap_or(false);
                if (self.fun.boxed_scalar_regs.contains(&reg.name) || original_boxed)
                    && reg.name.starts_with("%ac")
                {
                    let dst = param_tys
                        .get(i)
                        .map(|pt| self.llvm_type(pt))
                        .unwrap_or_else(|| value_llvm_ty.to_string());
                    if dst != "i64" && dst.starts_with('i') {
                        let conv = self.fun.gen_reg();
                        writeln!(
                            out,
                            "{}{} = trunc i64 {} to {}",
                            indent, conv, reg.name, dst
                        )
                        .ok();
                        call_args.push(format!("{} {}", dst, conv));
                        continue;
                    }
                }
                // 2026-07-17: Get the function's expected parameter type.
                // If available, use llvm_type() to determine the expected
                // LLVM type and insert conversions (i64 → ptr for String/Data).
                let param_llvm_ty = param_tys
                    .get(i)
                    .map(|pt| self.llvm_type(pt))
                    .unwrap_or_else(|| value_llvm_ty.to_string());
                // 2026-07-30: Ptr values are stored as i64 internally (ptrtoint at
                // function entry). Convert back to LLVM ptr when the function expects
                // ptr but the register's Briev type is Ptr (meaning it's an i64 handle).
                // 2026-08-14 (stdlib-cleanup): Type::Function is the same storage
                // convention — a closure VALUE is an i64 env-block handle, and a
                // fn-typed param is ptrtoint'd to i64 at defn entry, so marshaling
                // it into a later fn-typed param must inttoptr again (the 2026-08-03
                // host-callback ABI kept llvm_type(Function)="ptr").
                // 2026-11-22 (issues #153/#154/#155): a FLOAT argument at a
                // different width than the declared parameter. The two are
                // one numeric domain (the typechecker admits a Float-category
                // value at a Float-category parameter), so the call MUST land
                // the declared width — `pow10d_small(22, 1.0)` passed a
                // binary32 literal into a `Float64` slot, the callee read the
                // f32 pattern as a double, and the resulting garbage drove a
                // division-by-zero guard into `llvm.trap`. Same rule as the
                // term-return and cast-step sites: fp_cast_op decides.
                if let Some(op) = super::fp_cast_op(&value_llvm_ty, &param_llvm_ty) {
                    let conv = self.fun.gen_reg();
                    writeln!(
                        out,
                        "{}{} = {} {} {} to {}",
                        indent, conv, op, value_llvm_ty, reg.name, param_llvm_ty
                    )
                    .ok();
                    call_args.push(format!("{} {}", param_llvm_ty, conv));
                    continue;
                }
                // 2026-12-23: an array place (a struct field or local slot)
                // reaches a by-value array parameter as `ptr`; the callee's
                // parameter ABI is the aggregate image. Load it at the call
                // boundary instead of forwarding a pointer as an aggregate.
                if matches!(reg.ty, Type::Vector(..)) && param_llvm_ty.starts_with('[') {
                    let image = self.fixed_array_value(out, indent, reg, &param_llvm_ty);
                    call_args.push(format!("{param_llvm_ty} {image}"));
                    continue;
                }
                if param_llvm_ty == "ptr"
                    && value_llvm_ty == "i64"
                    && matches!(reg.ty, Type::Ptr(_))
                {
                    // 2026-10-21 (pointer provenance): marshal a raw Ptr
                    // argument through the SAME canonical ptr used by its
                    // index/deref accesses. A fresh inttoptr per call gave two
                    // sibling defns independent provenance, so LTO could hoist
                    // a load across the store on clang 18.
                    let conv = self.canonical_ptr(out, indent, &reg.name);
                    call_args.push(format!("ptr {}", conv));
                } else if param_llvm_ty == "ptr"
                    && (value_llvm_ty == "i64"
                        || matches!(reg.ty, Type::Ptr(_))
                        || matches!(reg.ty, Type::Function(_, _)))
                {
                    let conv = self.fun.gen_reg();
                    self.inttoptr_word(out, indent, &conv, &reg.name);
                    call_args.push(format!("ptr {}", conv));
                } else if param_llvm_ty == "i64" && value_llvm_ty == "ptr" {
                    let conv = self.fun.gen_reg();
                    writeln!(out, "{}{} = ptrtoint ptr {} to i64", indent, conv, reg.name).ok();
                    call_args.push(format!("i64 {}", conv));
                } else {
                    call_args.push(format!("{} {}", value_llvm_ty, reg.name));
                }
            }
        } else {
            for (i, reg) in arg_regs.iter().enumerate() {
                // 2026-10-21 (nested carrier slots): recursive self-calls can
                // take the hidden-prefix path as non-defn when generic/type
                // metadata is absent; loop-carried args use the carrier.
                if let Some(hidden) = self.fun.carrier_params.get(&i) {
                    call_args.push(format!("ptr {}", hidden));
                    continue;
                }
                // 2026-07-30: Non-defn calls (or calls where defn not found in
                // defn_params) also need inttoptr for Ptr-typed arguments, since
                // the register holds the i64 internal representation.
                let original_ty = self
                    .fun
                    .let_bindings
                    .iter()
                    .find(|(_, value)| *value == &reg.name)
                    .and_then(|(binding, _)| self.fun.let_original_types.get(binding))
                    .cloned();
                let original_boxed = original_ty
                    .as_ref()
                    .map(|ty| self.is_boxed_int_type(ty))
                    .unwrap_or(false);
                if (self.fun.boxed_scalar_regs.contains(&reg.name) || original_boxed)
                    && reg.name.starts_with("%ac")
                {
                    let dst = match original_ty.as_ref() {
                        Some(ty) if self.is_protocol_member(ty, "Bool") => "i8".to_string(),
                        Some(ty) if self.is_protocol_member(ty, "Char") => {
                            format!("i{}", self.ctx.int_bits)
                        }
                        _ => self.llvm_type(&reg.ty),
                    };
                    if dst != "i64" && dst.starts_with('i') {
                        let conv = self.fun.gen_reg();
                        writeln!(
                            out,
                            "{}{} = trunc i64 {} to {}",
                            indent, conv, reg.name, dst
                        )
                        .ok();
                        call_args.push(format!("{} {}", dst, conv));
                        continue;
                    }
                }
                let actual_ty = self
                    .fun
                    .value_llvm_ty
                    .get_current(&reg.name)
                    .cloned()
                    .or_else(|| self.fun.value_llvm_ty.get(&reg.name).cloned())
                    .unwrap_or_else(|| self.llvm_type(&reg.ty));
                let expected_ty = defn_param_tys
                    .as_ref()
                    .and_then(|tys| tys.get(i))
                    .map(|pt| self.call_param_llvm_type(pt))
                    .unwrap_or_else(|| actual_ty.clone());
                let reg_is_ptr = self
                    .fun
                    .value_llvm_ty
                    .get_current(&reg.name)
                    .map(|w| w == "ptr")
                    .unwrap_or(false);
                // 2026-11-22 (issues #153/#154/#155): see the defn-path arm
                // above — the same width landing applies when the callee's
                // parameter metadata is absent but the register's expected
                // type is floating.
                if let Some(op) = super::fp_cast_op(&actual_ty, &expected_ty) {
                    let conv = self.fun.gen_reg();
                    writeln!(
                        out,
                        "{}{} = {} {} {} to {}",
                        indent, conv, op, actual_ty, reg.name, expected_ty
                    )
                    .ok();
                    call_args.push(format!("{} {}", expected_ty, conv));
                    continue;
                }
                // 2026-12-23: the stateless/non-defn lane has the same
                // array-place-to-by-value-parameter boundary as the stateful
                // lane above.
                if matches!(reg.ty, Type::Vector(..)) && expected_ty.starts_with('[') {
                    let image = self.fixed_array_value(out, indent, reg, &expected_ty);
                    call_args.push(format!("{expected_ty} {image}"));
                    continue;
                }
                if matches!(reg.ty, Type::Ptr(_)) && !reg_is_ptr {
                    // 2026-11-17 (corpus slice C): a `Ptr`-stamped argument is
                    // normally an i64 handle, and `canonical_ptr` inttoptrs it.
                    // But a value loaded from a ptr-typed global (`const BASE:
                    // Ptr<Int> = …`) is already a pointer — inttoptr then
                    // emitted `inttoptr i64 %ptr to ptr`, invalid IR. When the
                    // register is actually ptr, fall through and pass it as-is.
                    let conv = self.canonical_ptr(out, indent, &reg.name);
                    call_args.push(format!("ptr {}", conv));
                } else if expected_ty == "ptr" && actual_ty.starts_with('i') {
                    // 2026-11-30 (#177): a by-value aggregate (struct) argument
                    // is an i{int_bits} image handle in SSA, but the callee's
                    // parameter ABI is `ptr` (the FFI pointer form). Convert the
                    // handle at the call boundary. The defn (stateful) branch
                    // above already inttoptrs; the stateless path did not, so a
                    // struct returned by one defn and passed to another emitted
                    // `call i64 @use_it(ptr %handle)` with `%handle` defined i64
                    // (invalid IR). `inttoptr_word` reads the operand's recorded
                    // width, so the same arm covers i64 (x86-64) and i32
                    // (wasm32) handles.
                    let conv = self.fun.gen_reg();
                    self.inttoptr_word(out, indent, &conv, &reg.name);
                    call_args.push(format!("ptr {}", conv));
                } else if expected_ty == "i64" && actual_ty.starts_with('i') && actual_ty != "i64" {
                    let conv = self.fun.gen_reg();
                    writeln!(
                        out,
                        "{}{} = sext {} {} to i64",
                        indent, conv, actual_ty, reg.name
                    )
                    .ok();
                    call_args.push(format!("i64 {}", conv));
                } else if actual_ty == "i64" && expected_ty.starts_with('i') && expected_ty != "i64"
                {
                    let conv = self.fun.gen_reg();
                    writeln!(
                        out,
                        "{}{} = trunc i64 {} to {}",
                        indent, conv, reg.name, expected_ty
                    )
                    .ok();
                    call_args.push(format!("{} {}", expected_ty, conv));
                } else if matches!(reg.ty, Type::Function(_, _))
                    && expected_ty == "ptr"
                    && reg.name.starts_with("%ac")
                {
                    // 2026-11-12 (forwarded callbacks): a fn-typed parameter is
                    // ptrtoint'd to the i64 handle %acN at entry, and every
                    // internal fn value is an i64 handle. The declared
                    // parameter type is `ptr`, so the handle must be converted
                    // back at the call: passing it raw made `opt` reject the
                    // module ("'%ac0' defined with type 'i64' but expected
                    // 'ptr'") and made forwarding/recursing through a callback
                    // impossible.
                    let conv = self.fun.gen_reg();
                    self.inttoptr_word(out, indent, &conv, &reg.name);
                    call_args.push(format!("ptr {}", conv));
                } else {
                    call_args.push(format!("{} {}", actual_ty, reg.name));
                }
            }
        }
        // 2026-07-14: user call return type from defn_return_types — fall back to i64
        let ret_type = self
            .ctx
            .defn_return_types
            .get(name)
            .and_then(|types| types.first().cloned())
            .unwrap_or(Type::int());
        // 2026-09-14 (machine-entry plan): VOID callees — defns/txns whose
        // registered return list is EMPTY define `void`; the call must be
        // `call void` and the result a fresh dummy (never the callee's
        // return register — a void/i64 prototype mismatch poisons the
        // inlined body's operands).
        // 2026-10-07: shared predicate (defns + frgns) — see
        // `callee_declares_void`.
        let symbol = self.definition_symbol(name);
        let callee_is_void = self.callee_declares_void(name);
        if callee_is_void {
            let dummy = self.fun.gen_reg();
            writeln!(
                out,
                "{}call void @{}({})",
                indent,
                symbol,
                call_args.join(", ")
            )
            .ok();
            self.invalidate_state_loads_after_call(name);
            writeln!(out, "{}{} = add i64 0, 0", indent, dummy).ok();
            return TypedRegister {
                name: dummy,
                ty: Type::int(),
            };
        }
        let ret_llvm = self.llvm_ret_abi_type(&ret_type);
        writeln!(
            out,
            "{}{} = call {} @{}({})",
            indent,
            v,
            ret_llvm,
            symbol,
            call_args.join(", ")
        )
        .ok();
        self.invalidate_state_loads_after_call(name);
        // 2026-11-30 (#177): record the EMITTED width of the call result. A
        // by-value struct's return ABI is the i{int_bits} image handle
        // (`llvm_ret_abi_type`), while its parameter ABI is `ptr`
        // (`llvm_type`). A result forwarded into another defn's struct
        // parameter must therefore be inttoptr'd at the call boundary; without
        // this record the marshaler falls back to `llvm_type(struct)` == `ptr`
        // and forwards the i64 handle verbatim as a `ptr` operand (invalid IR).
        // This is the call-result producer of the aggregate-handle width — the
        // struct literal and the ptr-param prologue already record theirs.
        self.fun.record_value_width(v, ret_llvm.clone());
        // 2026-10-20 (Arena fixture / Ptr ABI): a Ptr-returning defn uses the
        // ptr ABI (llvm_ret_abi_type), while every Briev consumer treats Ptr
        // as an i64 handle. Recover the i64 once at the call boundary — the
        // same convention as Ptr params (ptr → i64 at entry / i64 → ptr at
        // calls). Without this, a `term arena_alloc(...)` in a Ptr-returning
        // helper emitted `inttoptr i64 <ptr>`, invalid IR.
        if ret_llvm == "ptr" && matches!(ret_type, Type::Ptr(_) | Type::PtrConst(_)) {
            let int_v = self.fun.gen_reg();
            // 2026-11-28 (RC1): the recovered handle lives at the TARGET WORD
            // (i32 on wasm32), matching Ptr params (zext to the boxed word
            // only at an explicit boxing boundary). Emitting i64 here made the
            // record i64 while the next consumer assumed the target word
            // (`zext i32 %t100` over an i64 record — the rehash/nested/
            // hashmap failures). Record what was emitted.
            let hw = format!("i{}", self.ctx.int_bits);
            writeln!(out, "{}{} = ptrtoint ptr {} to {}", indent, int_v, v, hw).ok();
            self.fun.record_value_width(&int_v, &hw);
            return TypedRegister {
                name: int_v,
                ty: ret_type,
            };
        }
        // 2026-11-28 (router): a String-returning defn lands as a raw ptr
        // register (ret ABI ptr). Stamp the record so downstream slot stores
        // (`store i64 <ptr>` in emit_field_init_value) see the ptr spelling —
        // without it, val_ty fell back to llvm_type(Int-stamped)=i64 and the
        // raw ptr stored verbatim.
        if ret_llvm == "ptr" {
            self.fun.record_value_width(v, "ptr");
        }
        TypedRegister {
            name: v.to_string(),
            ty: ret_type,
        }
    }

    /// 2026-08-06 (Phase 8): inline a let-bound closure call. Args evaluate in
    /// the caller scope; each param name is bound to its arg register in
    /// `last_val_temps` (checked first by Identifier resolution), the body
    /// emits, then the prior bindings restore. Captured free variables resolve
    /// from the enclosing function scope — by-value for immutable let-bound
    /// SSA registers, matching the interpreter's closure semantics.
    /// 2026-08-06 (fix): a closure call loads the value (the env-block
    /// address), then the fn_ptr from slot 0, and calls it indirectly with the
    /// env as the hidden first parameter. Uniform for every closure value —
    /// whether called by name or passed around and called through a parameter.
    /// 2026-08-14 (stdlib-cleanup): a FUNCTION-TYPED PARAM (`f: T -> U` in a
    /// defn/txn) is a closure value too — its binding is a param slot holding
    /// the env-block address, which must be LOADED from the slot (identifiers
    /// already do this; a bare binding register is only a let-bound closure's
    /// direct env address). The returned register carries the closure's
    /// DECLARED return type from the binding (`Type::Function(_, ret)`), so a
    /// downstream `.Count#()` on `f(x)` dispatches (e.g. `iter_flatmap_loop`'s
    /// `mapped.Count#()`); previously the result was flattened to Int and
    /// method dispatch panicked with "no member on ''".
    fn emit_closure_indirect_call(
        &mut self,
        out: &mut String,
        name: &str,
        args: &[Expr],
        indent: &str,
    ) -> TypedRegister {
        let env_val = if let Some(reg) = self.fun.let_bindings.get(name).cloned() {
            if self.fun.param_slots.values().any(|s| s == &reg)
                || self.fun.let_binding_allocas.contains(&reg)
            {
                let loaded = self.fun.gen_reg();
                writeln!(out, "{}{} = load i64, ptr {}, align 8", indent, loaded, reg).ok();
                loaded
            } else {
                reg
            }
        } else {
            self.resolve_name_register(name)
        };
        let env_p = self.fun.gen_reg();
        self.inttoptr_word(out, indent, &env_p, &env_val);
        let fp = self.fun.gen_reg();
        writeln!(out, "{}{} = load i64, ptr {}", indent, fp, env_p).ok();
        let fp_p = self.fun.gen_reg();
        self.inttoptr_word(out, indent, &fp_p, &fp);
        // 2026-11-17 (class C2): the closure ABI boxes every argument to i64, so
        // every argument must actually BE an i64. Annotating the raw register
        // (`format!("i64 {}", r.name)`) lied whenever the value was a pointer —
        // `apply_function("hello", my_printer)` passed the String's ptr as
        // `i64 %t5`, and `opt` rejected the module. `adapt_to_i64` is the
        // adapter that knows: it ptrtoints a pointer, boxes floats, and passes an
        // i64 handle through.
        let mut arg_regs: Vec<String> = Vec::with_capacity(args.len());
        for a in args {
            let r = self.emit_expr(out, a, indent);
            let boxed = self.adapt_to_i64(out, indent, &r);
            arg_regs.push(format!("i64 {boxed}"));
        }
        let result = self.fun.gen_reg();
        writeln!(
            out,
            "{}{} = call i64 {}(ptr {}, {})",
            indent,
            result,
            fp_p,
            env_p,
            arg_regs.join(", ")
        )
        .ok();
        let ret_ty = self
            .fun
            .let_original_types
            .get(name)
            .or_else(|| self.fun.let_binding_types.get(name))
            .and_then(|t| match t {
                Type::Function(_, ret) => Some((**ret).clone()),
                _ => None,
            })
            .unwrap_or(Type::int());
        // 2026-08-14 (stdlib-cleanup): the closure ABI boxes EVERY return to
        // i64. A Bool-returning closure (`T -> Bool`, e.g. iter_filter's pred)
        // therefore holds a 0/1 in an i64 register — narrow to i8 so guards
        // (`trunc i8 ... to i1`) and `when` conditions type-check instead of
        // truncating an i64 (clang error). Mirrors the i64→i8→i64 boxing of a
        // Bool PARAMETER at function entry.
        if ret_ty == Type::bool_() {
            let narrowed = self.fun.gen_reg();
            writeln!(out, "{}{} = trunc i64 {} to i8", indent, narrowed, result).ok();
            TypedRegister {
                name: narrowed,
                ty: ret_ty,
            }
        } else {
            TypedRegister {
                name: result,
                ty: ret_ty,
            }
        }
    }

    fn probe_match_result_types(
        &mut self,
        arms: &MatchArms<'_>,
        scrut: &TypedRegister,
        indent: &str,
        expected_result: Option<&Type>,
    ) -> Vec<Type> {
        let saved_alloca_len = self.fun.pending_struct_allocas.len();
        let saved_block = self.fun.cur_block.clone();
        let saved_terminated = self.fun.terminated;
        let saved_tail_backedge = self.fun.tail_loop_backedge;
        // 2026-10-05 (json.bv): the probe MUST bind each arm's patterns
        // before emitting its body — otherwise `frame.value` (a field
        // access on a payload binding) resolves `frame` to an unbound
        // Int default and panics in emit_field_access. Bindings live in
        // the function's name maps, so snapshot and restore them around
        // the probe (the real arm emission re-binds for real).
        let saved_temps = self.fun.last_val_temps.clone();
        let saved_temp_types = self.fun.last_val_types.clone();
        let saved_bind = self.fun.let_bindings.clone();
        let saved_bind_types = self.fun.let_binding_types.clone();
        let saved_orig_types = self.fun.let_original_types.clone();
        let mut sink = String::new();
        let mut tys = Vec::with_capacity(arms.len());
        for i in 0..arms.len() {
            // 2026-10-21: only arms reaching the merge contribute a value
            // type. A trap/return arm has no merge edge, so its Void result
            // must not erase another arm's value. Use the emitter's termination
            // proof, including nested control flow, rather than AST shape.
            // Undo only when match lowering carries frontend control-flow facts.
            self.fun.terminated = false;
            self.fun.tail_loop_backedge = false;
            let is_list = match arms {
                MatchArms::Ast(a) => {
                    let arm = &a[i];
                    self.bind_pattern(&arm.pattern, &scrut.name, &scrut.ty, &mut sink, indent);
                    matches!(*arm.body, Expr::List(_))
                }
                MatchArms::Hir(h) => {
                    let arm = &h[i];
                    self.bind_hir_pattern(
                        &arm.pattern,
                        ScrutRef {
                            reg: &scrut.name,
                            ty: &scrut.ty,
                        },
                        &mut sink,
                        indent,
                    );
                    matches!(arm.body.kind, crate::hir::expr::HirExprKind::List(_))
                }
            };
            if is_list {
                if let Some(expected) = expected_result {
                    tys.push(expected.clone());
                    continue;
                }
            }
            let reg = match arms {
                MatchArms::Ast(a) => self.emit_expr(&mut sink, &a[i].body, indent),
                MatchArms::Hir(h) => self
                    .emit_hir_operand(&mut sink, &h[i].body, indent)
                    .expect("lossless match arm body"),
            };
            if !self.fun.terminated {
                tys.push(reg.ty);
            }
        }
        self.fun.last_val_temps = saved_temps;
        self.fun.last_val_types = saved_temp_types;
        self.fun.let_bindings = saved_bind;
        self.fun.let_binding_types = saved_bind_types;
        self.fun.let_original_types = saved_orig_types;
        self.fun.pending_struct_allocas.truncate(saved_alloca_len);
        self.fun.cur_block = saved_block;
        self.fun.terminated = saved_terminated;
        self.fun.tail_loop_backedge = saved_tail_backedge;
        tys
    }

    /// 2026-11-05 (H4 slice D): dual-fueled arm body. List bodies keep the
    /// AST path (the collection-witness special needs the declared result
    /// type); other bodies emit through the operand path.
    /// 2026-11-13 (H5 phase C): HIR arms no longer carry an AST body slice;
    /// the only conversion left is the List collection-witness leaf.
    fn emit_match_arm_dual(
        &mut self,
        out: &mut String,
        arms: &MatchArms<'_>,
        i: usize,
        expected_result: Option<&Type>,
        indent: &str,
    ) -> TypedRegister {
        let (hir_body, ast_body) = match arms {
            MatchArms::Ast(a) => (None, Some(&a[i].body)),
            MatchArms::Hir(h) => (Some(&h[i].body), None),
        };
        if let Some(h) = hir_body {
            if !matches!(h.kind, crate::hir::expr::HirExprKind::List(_)) {
                if let Some(reg) = self.emit_hir_operand(out, h, indent) {
                    return reg;
                }
            }
            // Accepted constructor exception: the collection-witness path
            // needs the declared result type and constructs through the
            // collection's own ops; it consumes the AST literal leaf.
            let ast = crate::hir::to_ast::expr(h).expect("lossless match arm body");
            return self.emit_match_arm_value(out, &ast, expected_result, indent);
        }
        self.emit_match_arm_value(
            out,
            ast_body.expect("AST arm body"),
            expected_result,
            indent,
        )
    }

    fn emit_match_arm_value(
        &mut self,
        out: &mut String,
        body: &Expr,
        expected_result: Option<&Type>,
        indent: &str,
    ) -> TypedRegister {
        self.emit_contextual_operand(out, body, expected_result, indent)
    }

    /// 2026-11-19: preserve declared aggregate context at materialization
    /// boundaries. Enum payloads, tuple fields and collection elements need
    /// the same construction operators as typed call arguments and bindings.
    /// Retire when every literal carries its verified concrete type in HIR.
    pub(super) fn emit_contextual_operand(
        &mut self,
        out: &mut String,
        expr: &Expr,
        expected: Option<&Type>,
        indent: &str,
    ) -> TypedRegister {
        let saved = self.fun.expected_enum_type.clone();
        if let Some(ty) = expected {
            self.fun.expected_enum_type = Some(ty.clone());
        }
        // 2026-11-22 (issues #153/#154/#155): this is the funnel for enum
        // payload construction, so it is where a float payload literal learns
        // its DECLARED width — `FloatVal(1.25)` must encode binary64 in one
        // step, not binary32-then-widen (which stored 5.273 and broke the
        // JSON encoder golden).
        self.prime_float_literal_width(expected, expr);
        let value = self
            .try_emit_contextual_literal(out, expr, expected, indent)
            .unwrap_or_else(|| self.emit_expr(out, expr, indent));
        self.fun.pending_float_width = None;
        self.fun.expected_enum_type = saved;
        value
    }

    fn try_emit_contextual_literal(
        &mut self,
        out: &mut String,
        expr: &Expr,
        expected: Option<&Type>,
        indent: &str,
    ) -> Option<TypedRegister> {
        match (expr, expected?) {
            (Expr::List(_), ty) => self
                .construct_local_collection(out, indent, ty, expr)
                .map(|(value, _)| value),
            (Expr::Tuple(exprs), Type::Tuple(types)) => {
                let register = self.fun.gen_reg();
                Some(self.emit_tuple(
                    out,
                    &register,
                    &TupleElems::Contextual(exprs, types),
                    indent,
                ))
            }
            _ => None,
        }
    }

    /// 2026-08-06 (Phase 7): lower a match expression. The scrutinee is
    /// evaluated once; each arm's pattern condition branches to the arm block
    /// or the next arm; the arm block binds pattern names, evaluates the
    /// `when` guard, and emits the body; the results merge at a phi. The
    /// no-match path (after the last arm) contributes a default 0.
    fn emit_match(
        &mut self,
        out: &mut String,
        v: &str,
        scrutinee: MatchScrutinee<'_>,
        arms: &MatchArms<'_>,
        indent: &str,
    ) -> TypedRegister {
        self.fun.invalidate_state_value_cache();
        let scrut = match scrutinee {
            // Both routes evaluate the scrutinee exactly once; HIR operand
            // recursion emits covered leaves natively and converts uncovered
            // ones per-element.
            MatchScrutinee::Ast(a) => self.emit_expr(out, a, indent),
            MatchScrutinee::Hir(h) => self
                .emit_hir_operand(out, h, indent)
                .expect("lossless match scrutinee"),
        };
        let counter = self.fun.txn_counter;
        self.fun.txn_counter += 1;
        let end_label = format!(".match_end_{}", counter);
        // 2026-11-20 (issue #148): the per-arm reset below clears
        // `terminated`, but the value it had on ENTRY was never restored — a
        // match whose LAST arm diverges therefore returned with a stale
        // `true`, and the enclosing body loop (`emit_toplevel`) broke out
        // before emitting the continuation. The merge block was left holding a
        // phi with no terminator. Save it here and restore it on the merge
        // path; the all-diverging path below legitimately reports `true`.
        let saved_terminated = self.fun.terminated;
        let n = arms.len();
        let mut arm_labels: Vec<String> = Vec::with_capacity(n);
        let mut next_labels: Vec<String> = Vec::with_capacity(n);
        // Phase 1: the condition chain — each arm's condition branches to the
        // arm block or the next arm's condition.
        for i in 0..n {
            self.fun.invalidate_state_value_cache();
            let arm_label = format!(".match_arm_{}_{}", counter, i);
            let next_label = format!(".match_next_{}_{}", counter, i);
            let cond = match arms {
                MatchArms::Ast(a) => {
                    self.emit_pattern_condition(&a[i].pattern, &scrut.name, &scrut.ty, out, indent)
                }
                MatchArms::Hir(h) => self.emit_hir_pattern_condition(
                    &h[i].pattern,
                    ScrutRef {
                        reg: &scrut.name,
                        ty: &scrut.ty,
                    },
                    out,
                    indent,
                ),
            };
            writeln!(
                out,
                "  br i1 {}, label %{}, label %{}",
                cond, arm_label, next_label
            )
            .ok();
            writeln!(out, "{}:", next_label).ok();
            // Track the insertion block so the merge phi can cite the TRUE
            // predecessor even when an arm body emits further blocks (a
            // nested match ends in ITS `.match_end_N`, not the arm entry).
            self.fun.cur_block = Some(next_label.clone());
            arm_labels.push(arm_label);
            next_labels.push(next_label);
        }
        // No arm matched — default to a typed zero and merge at the end.
        writeln!(out, "  br label %{}", end_label).ok();
        // Phase 2: the arm blocks.
        // 2026-08-22 (Phase 3b): each arm's tail (boxing code + branch) is
        // buffered so heterogeneous results can splice their tagged wrap
        // into the CORRECT block — the branch text is identical across arms,
        // so post-hoc splicing into `out` cannot target the right one.
        // Phase 1.5 (2026-08-22, Phase 3b): predict arm result TYPES with a
        // throwaway emission so heterogeneous (structural-sum) matches know
        // their tagged shape UPFRONT. Side effects are snapshotted: the
        // deferred-alloca queue truncates back and the tracked block is
        // restored. The probe restores pattern bindings, and the enclosing
        // fragment restores the width facts and cursor for the real arms.
        let match_result_hint = self.fun.item_return_type.clone();
        // 2026-12-01 (#190): a struct-typed match result must be heap-
        // allocated in every arm — the stack frame image dies when the
        // function returns, so a `ptrtoint` handle to it would be dangling.
        // Enums are tagged unions (not structs), so they are excluded.
        let saved_match_arm_return_struct = self.fun.match_arm_return_struct;
        self.fun.match_arm_return_struct = match match_result_hint.as_ref() {
            Some(Type::Custom(name)) => {
                !self.is_enum_type_name(name) && self.ctx.struct_types.contains_key(name)
            }
            _ => false,
        };
        let expected_enum_result = match_result_hint.as_ref().filter(|ty| match ty {
            Type::Custom(name) | Type::Applied(name, _) => self.is_enum_type_name(name),
            _ => false,
        });
        let probe_types = if let Some(expected) = expected_enum_result {
            vec![expected.clone(); n]
        } else {
            self.with_width_fragment(out, |backend| {
                let types = backend.probe_match_result_types(
                    arms,
                    &scrut,
                    indent,
                    match_result_hint.as_ref(),
                );
                (types, false)
            })
        };
        // 2026-10-05 (json.bv): canonicalize enum-handle probe types. An enum
        // CONSTRUCTOR (`Err(e)`) reports `Type::int()` (the i64 handle) while
        // an enum-returning CALL (`finish_number(..)`) reports the declared
        // `Applied("Result", …)`. Both are the SAME i64 handle, but the raw
        // types differ → the match was judged heterogeneous and each arm was
        // WRAPPED again (`Ok(<Result handle>)`), a double-box that segfaults
        // on the nested tag read. Fold both to the handle type so a match
        // mixing constructors and calls stays homogeneous (phi, no wrap).
        let probe_types: Vec<Type> = probe_types
            .into_iter()
            .map(|t| match &t {
                Type::Applied(n, _) | Type::Custom(n) if self.is_enum_type_name(n) => Type::int(),
                _ => t,
            })
            .collect();
        let mut synth_members: Vec<Type> = Vec::new();
        for ty in &probe_types {
            if !synth_members.contains(ty) {
                synth_members.push(ty.clone());
            }
        }
        // 2026-10-05 (json.bv): a match with ANY void arm is statement-like —
        // its value cannot be extracted (a void arm has no register). Without
        // this, mixed void/Int arms were judged heterogeneous and the VOID arm
        // was `wrap_union_value`d on an undefined register (`use of undefined
        // value '%t295'`). The result is void; no boxing, no phi.
        let has_void = probe_types.iter().any(|t| matches!(t, Type::Void));
        // 2026-12-02 (issue #204): a mismatch between two INTEGER-category arms
        // is REPRESENTATIONAL, not structural. A boxed scalar binding reports
        // `Int` (the word it lives in) while the same value UNBOXED — an enum
        // payload decode, a literal — reports its declared narrow type
        // (`Bool` → `i8`). Boxing such a pair into a tagged union is wrong
        // twice over: the payload store mixes the `i8` value with the union's
        // `i64` slot (invalid IR), and the phi then carries the union HANDLE,
        // so the declared `Bool` consumer reads a pointer's low byte instead of
        // the value. `json_get_value`'s `match { BoolVal(b) => b, _ => def }` is
        // this shape. The arms merge at the FIRST arm's representation — the
        // phi type the homogeneous path already picks — and every later arm
        // lands on it.
        let scalar_merge = !has_void
            && synth_members.len() > 1
            && synth_members
                .iter()
                .all(|t| self.llvm_type(t).starts_with('i'));
        let scalar_merge_ll = if scalar_merge {
            probe_types
                .first()
                .map(|t| self.llvm_ret_abi_type(t))
                .filter(|w| w.starts_with('i'))
        } else {
            None
        };
        let heterogeneous = !has_void && synth_members.len() > 1 && scalar_merge_ll.is_none();
        let synth_ty = Type::Union(synth_members);

        // Phase 2: the arm blocks. Each tail flushes INLINE — every block
        // must terminate before the next label. A heterogeneous arm boxes
        // its value into `synth_ty` ahead of the branch so the phi merges
        // uniform i64 tagged handles.
        // 2026-12-05 (#224): the real arm emission calls `bind_pattern`, which
        // overwrites `let_bindings`/`let_binding_types`/`let_original_types` for
        // the pattern name. Without save/restore, a later `let` sharing the name
        // resolves its slot from the stale match-arm binding (an i64 register)
        // instead of the entry-block alloca, producing invalid IR.
        // 2026-12-05 (#224): a pattern binding writes FIVE name-keyed maps
        // (see `bind_pattern`). `last_val_temps`/`last_val_types` must be
        // restored too: a later `let values` resolved its slot from the arm's
        // binding register (%t47, the loaded payload) instead of its
        // entry-block alloca and stored THROUGH the value (`store i64 %t68,
        // ptr %t47` — invalid IR). Saving only the three binding maps left the
        // stale temporaries behind.
        let saved_bindings = self.fun.let_bindings.clone();
        let saved_bind_types = self.fun.let_binding_types.clone();
        let saved_orig_types = self.fun.let_original_types.clone();
        let saved_temps = self.fun.last_val_temps.clone();
        let saved_temp_types = self.fun.last_val_types.clone();
        let mut phi_incoming: Vec<(String, String, crate::ast::Type)> = Vec::with_capacity(n);
        for i in 0..n {
            self.fun.invalidate_state_value_cache();
            writeln!(out, "{}:", arm_labels[i]).ok();
            self.fun.cur_block = Some(arm_labels[i].clone());
            // 2026-10-05 (json.bv): reset per arm — an arm that `term`s sets
            // `terminated`; without the reset every later arm inherits it and
            // the merge is mis-emitted.
            self.fun.terminated = false;
            self.fun.tail_loop_backedge = false;
            match arms {
                MatchArms::Ast(a) => {
                    self.bind_pattern(&a[i].pattern, &scrut.name, &scrut.ty, out, indent)
                }
                MatchArms::Hir(h) => self.bind_hir_pattern(
                    &h[i].pattern,
                    ScrutRef {
                        reg: &scrut.name,
                        ty: &scrut.ty,
                    },
                    out,
                    indent,
                ),
            }
            let guard_reg = match arms {
                MatchArms::Ast(a) => a[i].guard.as_ref().map(|g| self.emit_expr(out, g, indent)),
                MatchArms::Hir(h) => h[i].guard.as_ref().map(|g| {
                    self.emit_hir_operand(out, g, indent)
                        .expect("lossless match guard")
                }),
            };
            let body_reg;
            if let Some(gv) = guard_reg {
                // Briev bool comparisons emit i8 (0/1) — narrow to i1 for `br`.
                let g1 = self.fun.gen_reg();
                writeln!(out, "{}{} = icmp ne i8 {}, 0", indent, g1, gv.name).ok();
                let body_label = format!(".match_guard_{}_{}", counter, i);
                // Guard false falls into the NEXT arm's condition block —
                // `next_labels[i]` is where arm i+1's condition begins (for
                // the last arm it is the no-match default to the end).
                writeln!(
                    out,
                    "  br i1 {}, label %{}, label %{}",
                    g1, body_label, next_labels[i]
                )
                .ok();
                writeln!(out, "{}:", body_label).ok();
                self.fun.cur_block = Some(body_label.clone());
                body_reg =
                    self.emit_match_arm_dual(out, arms, i, match_result_hint.as_ref(), indent);
            } else {
                body_reg =
                    self.emit_match_arm_dual(out, arms, i, match_result_hint.as_ref(), indent);
            }
            // 2026-10-05 (json.bv): an arm that TERMINATED (its body ran a
            // `term` — a convergence checkpoint in a callable txn — branching
            // to `post`) contributes NO phi edge and no `br %end`: the block
            // already ended. Emitting them produced a double terminator and,
            // when ALL arms terminate, an EMPTY end block (`expected
            // instruction opcode`).
            if self.fun.terminated {
                continue;
            }
            // The phi edge comes from wherever the body emission actually
            // ended — a plain body stays in the arm/guard block, a nested
            // match leaves us in its own end block.
            let pred = self
                .fun
                .cur_block
                .clone()
                .unwrap_or_else(|| arm_labels[i].clone());
            let mut reg = body_reg.name.clone();
            let mut ty = body_reg.ty.clone();
            if let Some(merge_ll) = scalar_merge_ll.as_deref() {
                // A scalar arm lands at the merge representation: a boxed
                // scalar binding is the word while the first arm's type may be
                // narrow (`Bool` → `i8`), or vice versa (issue #204).
                reg = self.adapt_emitted_to_width(out, indent, &reg, merge_ll);
            } else if heterogeneous && ty != synth_ty {
                let wrapped = self.wrap_union_value(out, indent, &body_reg, &synth_ty);
                reg = wrapped.name;
                ty = wrapped.ty;
            }
            phi_incoming.push((reg, pred, ty));
            writeln!(out, "  br label %{}", end_label).ok();
        }
        // 2026-12-05 (#224): restore ALL five name maps a pattern binding
        // writes — the match arm's bindings must not leak into the function's
        // scope.
        self.fun.let_bindings = saved_bindings;
        self.fun.let_binding_types = saved_bind_types;
        self.fun.let_original_types = saved_orig_types;
        self.fun.last_val_temps = saved_temps;
        self.fun.last_val_types = saved_temp_types;
        // 2026-12-01 (#190): restore the saved flag — the heap-placement
        // mandate applies only within the match arm bodies.
        self.fun.match_arm_return_struct = saved_match_arm_return_struct;
        // 2026-10-05 (json.bv): every arm terminated (each ran a `term`
        // convergence checkpoint). The match never falls through — the end
        // block's only structural predecessor is the no-match default, which
        // is unreachable for an exhaustive match. Emit `unreachable` (no phi,
        // no empty block). This is the `expected instruction opcode` case: a
        // nested `match kv { Ok(f)=>…, Err(e)=>… }` whose arms all `term`.
        if phi_incoming.is_empty() {
            self.fun.invalidate_state_value_cache();
            writeln!(out, "{}:", end_label).ok();
            writeln!(out, "  unreachable").ok();
            self.fun.terminated = true;
            self.fun.cur_block = Some(end_label);
            return TypedRegister {
                name: v.to_string(),
                ty: Type::void(),
            };
        }
        // Phase 3: the end block merges the arm results (and the default).
        // 2026-08-22 (spec-conformance Phase 1b): the merge takes the FIRST
        // arm's value type — the old `phi i64 [ 0, ... ]` hardcoded i64 and
        // produced invalid IR for String/ptr-typed arms (`'%t58' defined with
        // type 'ptr' but expected 'i64'`, exposed by the fizzbuzz tuple-match
        // migration).
        // 2026-08-22 (Phase 3b): heterogeneous arms already boxed into
        // `synth_ty` in Phase 2 — the phi is uniform either way.
        let mut result_ty = phi_incoming
            .first()
            .map(|(_, _, ty)| ty.clone())
            .unwrap_or_else(crate::ast::Type::int);
        if heterogeneous {
            result_ty = synth_ty;
        }
        // 2026-12-02 (issue #204): a scalar-merged match's result type and phi
        // type are decided by the FIRST arm, and every arm was landed on that
        // representation above — take both from the same probe fact so the phi
        // can never disagree with its edges.
        if scalar_merge_ll.is_some() {
            result_ty = probe_types
                .first()
                .cloned()
                .unwrap_or_else(crate::ast::Type::int);
        }
        // 2026-10-05 (json.bv): a match with any void arm yields no value —
        // force the void path (no phi, no boxing).
        //
        // 2026-12-01 (#188): the phi merges arm VALUES, so its LLVM type must
        // be the value representation, not `llvm_type`. For a `struct` the two
        // disagree: `llvm_type(struct) == "ptr"` is the PARAMETER ABI (a boxed
        // image pointer), while a struct value produced (payload decode, call
        // result, literal) and transferred (return, argument) is the boxed
        // `i{int_bits}` word — `llvm_ret_abi_type` (see BUGS.md #177, which
        // records that only structs carry this mismatch). Binding an enum
        // `Ok(v)` payload to its declared struct type therefore left the phi
        // `ptr` over an `i64` incoming edge (`'%tN' defined with type 'i64' but
        // expected 'ptr'`) whenever a function-returned `Result<S, E>` was
        // destructured. Using the value representation keeps the phi, the arm
        // edges, and the enclosing `ret` on one type; for every non-struct
        // result `llvm_ret_abi_type == llvm_type`, so the emission is
        // unchanged.
        let llvm_ty = if has_void {
            result_ty = Type::void();
            "void".to_string()
        } else if let Some(merge_ll) = scalar_merge_ll.clone() {
            merge_ll
        } else {
            self.match_merge_phi_llvm_ty(out, &result_ty, &phi_incoming)
        };
        // 2026-09-24 (BUGS.md void-match phi): a statement-position match
        // whose arms are all valueless (`match x { 0 => {hp[i]=3;}; _ => {};};`)
        // probes as Void — emitting `phi void` is invalid LLVM ("void type
        // only allowed for function results", enemy_swarm.ll). Arms already
        // branch to the end label, so the merge needs NO phi — the register
        // name is never defined (mirrors the empty-arms early return above;
        // statement callers discard it). To undo: delete this block (restores
        // the invalid phi for all-void arms).
        if llvm_ty == "void" {
            writeln!(out, "{}:", end_label).ok();
            // 2026-10-05 (json.bv): when NO arm fell through (every arm ran a
            // `term` — a convergence checkpoint branching to `post`), the end
            // block's only structural predecessor is the no-match default,
            // which is unreachable for an exhaustive match. Emit `unreachable`
            // rather than an empty block (`expected instruction opcode`).
            if phi_incoming.is_empty() {
                writeln!(out, "  unreachable").ok();
                self.fun.terminated = true;
            }
            self.fun.cur_block = Some(end_label);
            return TypedRegister {
                name: v.to_string(),
                ty: result_ty,
            };
        }
        let default_val = if llvm_ty == "ptr" {
            "null".to_string()
        } else if llvm_ty.starts_with("float") || llvm_ty.starts_with("double") {
            "0.0".to_string()
        } else {
            "0".to_string()
        };
        let mut phi = format!(
            "  {} = phi {} [ {}, %{} ]",
            v,
            llvm_ty,
            default_val,
            next_labels[n - 1]
        );
        for (reg, label, _) in &phi_incoming {
            phi.push_str(&format!(", [ {}, %{} ]", reg, label));
        }
        // 2026-09-07 (init-block phi predecessor fix): a match lowers to a
        // diamond of blocks — the caller's continuation runs at the MERGE
        // block, not the caller's previous cur_block. A loop header emitted
        // after this match cites the merge as its init predecessor; leaving
        // the stale block would cite a block whose `br` was never emitted
        // (async-events-compiled: %guard.end106 cited as a loop predecessor
        // when the match's br to it was never written). The `phi` string
        // already carries its own `  {v} = phi ...` prefix, so write it bare.
        // The merge block is a live continuation: some arm fell through to it,
        // so the function is exactly as terminated here as it was on entry.
        self.fun.terminated = saved_terminated;
        writeln!(out, "{}:", end_label).ok();
        writeln!(out, "{}", phi).ok();
        // 2026-12-01 (#188): the merge phi is a match-result PRODUCER, so its
        // emitted width must enter the width channel like every other producer
        // (the #177 call-result producer at `emit_user_call`). Its LLVM type is
        // the value representation (`llvm_ret_abi_type`), not the Briev type's
        // `llvm_type`: for a `struct` the latter is `ptr` (the parameter ABI)
        // while the arm edges and this phi carry the boxed `i{int_bits}` word.
        // Without the record a downstream consumer that marshals the result
        // into a struct parameter falls back to `llvm_type(struct) == "ptr"`
        // and forwards the `i64` handle as a `ptr` operand (`'%tN' defined as
        // 'i64' but this instruction uses it as 'ptr'`). Recording the phi's
        // width lets the marshaler inttoptr it, exactly as `unwrap`-then-pass
        // already does.
        self.fun.record_value_width(v, llvm_ty.clone());
        // The merge block is now the insertion point — a nested caller must
        // cite THIS block as its phi predecessor, not our last arm.
        self.fun.cur_block = Some(end_label);
        TypedRegister {
            name: v.to_string(),
            ty: result_ty,
        }
    }

    /// 2026-12-01 (#188 follow-up, F1): the LLVM type the `match` merge phi
    /// must carry.
    ///
    /// The phi merges arm VALUES, so its type is the arm registers' emitted
    /// representation. `llvm_ret_abi_type(result_ty)` is the RETURN ABI: for a
    /// `Ptr<T>` it spells `ptr`, while a `Ptr<T>` VALUE is the target-word
    /// handle (`i{int_bits}`; the Ptr-returning call site in `emit_user_call`
    /// ptrtoints it back). A plain binding arm (`match p { q => q }`) therefore
    /// left the phi `ptr` over an `i64` incoming edge — invalid IR
    /// (`'%ac0' defined with type 'i64' but expected 'ptr'`), a program that
    /// built and ran before the #188 binding-type change.
    ///
    /// Prefer the recorded width of an incoming arm register — what the arm
    /// actually emitted — when every arm agrees on an integer word; otherwise
    /// keep the return ABI. A `String` arm records `ptr` (kept), and a struct
    /// arm records `i64` (the ABI already says `i64`), so only the Ptr shape
    /// moves. The recorded width is the one fact that cannot disagree with the
    /// edge it describes (Golden Rule 26).
    fn match_merge_phi_llvm_ty(
        &mut self,
        out: &str,
        result_ty: &Type,
        incoming: &[(String, String, crate::ast::Type)],
    ) -> String {
        let abi = self.llvm_ret_abi_type(result_ty);
        // Only the `ptr` ABI can disagree with an integer-word arm register.
        if abi != "ptr" {
            return abi;
        }
        self.harvest_emitted_widths(out);
        let mut widths = incoming
            .iter()
            .filter_map(|(reg, _, _)| self.fun.value_width(reg));
        let first = match widths.next() {
            Some(w) if w.starts_with('i') => w.to_string(),
            _ => return abi,
        };
        if widths.all(|w| *w == first) {
            first
        } else {
            abi
        }
    }

    // 2027-01-01 §11.3.1: a terminating bound has no result. Continue
    // building the remaining dispatch in a predecessor-free block so a
    // sibling arm can still reach it through its own edge. Retire when
    // conditions return branch targets instead of registers.
    fn pattern_interval<E>(
        &mut self,
        output: (&mut String, &str),
        value: ScrutRef<'_>,
        bounds: (&E, &E, bool),
        mut emit: impl FnMut(&mut Self, &mut String, &E) -> TypedRegister,
    ) -> String {
        let (out, indent) = output;
        let lo = emit(self, out, bounds.0);
        if self.fun.terminated {
            return self.after_pattern_exit(out);
        }
        let hi = emit(self, out, bounds.1);
        if self.fun.terminated {
            return self.after_pattern_exit(out);
        }
        let subject = TypedRegister {
            name: value.reg.to_owned(),
            ty: value.ty.clone(),
        };
        self.emit_range_condition(out, indent, &subject, (&lo, &hi), bounds.2)
    }

    fn after_pattern_exit(&mut self, out: &mut String) -> String {
        let label = format!(".pattern_dead_{}", self.fun.txn_counter);
        self.fun.txn_counter += 1;
        writeln!(out, "{label}:").ok();
        self.fun.cur_block = Some(label);
        self.fun.terminated = false;
        self.fun.invalidate_state_value_cache();
        "false".into()
    }

    // 2027-01-01 §11.3.1: alternatives are lazy. Dedicated true and false
    // predecessors keep the phi valid even when a bound emits nested blocks.
    // Replace with a shared branch-target API when patterns lower directly.
    fn pattern_any<P>(
        &mut self,
        out: &mut String,
        alts: &[P],
        mut emit: impl FnMut(&mut Self, &mut String, &P) -> String,
    ) -> String {
        let id = self.fun.txn_counter;
        self.fun.txn_counter += 1;
        let hit = format!(".alt_hit_{id}");
        let done = format!(".alt_done_{id}");
        for (i, p) in alts.iter().enumerate() {
            let c = emit(self, out, p);
            let next = format!(".alt_next_{id}_{i}");
            writeln!(out, "  br i1 {c}, label %{hit}, label %{next}\n{next}:").ok();
            self.fun.cur_block = Some(next);
            self.fun.invalidate_state_value_cache();
        }
        let miss = format!(".alt_miss_{id}");
        writeln!(
            out,
            "  br label %{miss}\n{hit}:\n  br label %{done}\n{miss}:\n  br label %{done}\n{done}:"
        )
        .ok();
        self.fun.cur_block = Some(done);
        let result = self.fun.gen_reg();
        writeln!(out, "  {result} = phi i1 [true, %{hit}], [false, %{miss}]").ok();
        result
    }

    /// Emit the i1 condition a pattern matches the scrutinee register.
    pub(crate) fn emit_pattern_condition(
        &mut self,
        pat: &crate::ast::Pattern,
        scrut: &str,
        scrut_ty: &Type,
        out: &mut String,
        indent: &str,
    ) -> String {
        match pat {
            crate::ast::Pattern::Wildcard | crate::ast::Pattern::Binding(_) => {
                let r = self.fun.gen_reg();
                writeln!(out, "{}{} = icmp eq i64 0, 0", indent, r).ok();
                r
            }
            // 2026-08-22 (Phase 3b): a typed sum binding tests the tag.
            crate::ast::Pattern::TypedBinding(_, member) => {
                self.emit_union_tag_test(out, indent, scrut, scrut_ty, member)
            }
            // 2026-08-23 (Phase 5d): an ENUM VARIANT arm tests the tag —
            // the scrutinee is the tagged-handle i64 (union ABI), the tag
            // index is the variant's position among the enum's declared
            // variants.
            crate::ast::Pattern::EnumVariant(vname, _) => {
                let Some((_, tag_idx)) = self.enum_variant_ctor(vname) else {
                    let r = self.fun.gen_reg();
                    writeln!(out, "{}{} = icmp eq i64 0, 1", indent, r).ok();
                    return r;
                };
                let base = self.fun.gen_reg();
                {
                    // 2026-11-24 (BUGS.md wasm32 width class): `inttoptr`
                    // requires its declared source width to match the value
                    // exactly. A scrutinee read from an i64 box is narrowed
                    // here; an unknown width is left as it was.
                    let narrowed = self.narrow_handle_to_target_width(out, indent, scrut);
                    let hw = format!("i{}", self.ctx.int_bits);
                    writeln!(
                        out,
                        "{}{} = inttoptr {} {} to ptr",
                        indent, base, hw, narrowed
                    )
                    .ok();
                }
                let slot = self.fun.gen_reg();
                writeln!(
                    out,
                    "{}{} = getelementptr i64, ptr {}, i64 0",
                    indent, slot, base
                )
                .ok();
                let tag = self.fun.gen_reg();
                writeln!(out, "{}{} = load i64, ptr {}", indent, tag, slot).ok();
                let r = self.fun.gen_reg();
                writeln!(out, "{}{} = icmp eq i64 {}, {}", indent, r, tag, tag_idx).ok();
                r
            }
            crate::ast::Pattern::Literal(lit) => {
                // 2026-10-25: pattern literals obey the scrutinee's ABI,
                // including Bool and browser-width integers. Reuse ordinary
                // typed equality rather than imposing an i64 representation.
                let literal = self.emit_expr(out, lit, indent);
                let literal = self.coerce_register_value(out, indent, &literal, scrut_ty);
                let value = TypedRegister {
                    name: scrut.to_string(),
                    ty: scrut_ty.clone(),
                };
                let result = self.fun.gen_reg();
                let compared = self.emit_normalized_binary_op(
                    out,
                    (&result, indent),
                    &BinaryOpKind::Eq,
                    (&value, &literal),
                );
                let boolean = self.coerce_to_i8_bool(out, indent, &compared);
                let condition = self.fun.gen_reg();
                writeln!(out, "{indent}{condition} = icmp ne i8 {}, 0", boolean.name).ok();
                condition
            }
            // 2026-08-22 (spec-conformance plan Phase 4a): tuple patterns
            // compare memberwise. The scrutinee is a tuple's heap image
            // (`[count, e0, e1, …]`, carried as inttoptr-able i64); each
            // sub-pattern tests its slot. Scalar literals only — binding
            // sub-patterns need extraction into arm scope (later slice).
            crate::ast::Pattern::Tuple(subpats) => {
                let mut chain: Option<String> = None;
                for (i, sp) in subpats.iter().enumerate() {
                    let scalar = match sp {
                        crate::ast::Pattern::Literal(Expr::Decimal(n)) => Some(*n),
                        crate::ast::Pattern::Literal(Expr::Bool(b)) => Some(i64::from(*b)),
                        crate::ast::Pattern::Wildcard | crate::ast::Pattern::Binding(_) => None,
                        _ => None,
                    };
                    let Some(elem_val) = scalar else { continue };
                    let base = self.fun.gen_reg();
                    {
                        let hw = format!("i{}", self.ctx.int_bits);
                        writeln!(out, "{}{} = inttoptr {} {} to ptr", indent, base, hw, scrut).ok();
                    }
                    let slot = self.fun.gen_reg();
                    writeln!(
                        out,
                        "{}{} = getelementptr i64, ptr {}, i64 {}",
                        indent,
                        slot,
                        base,
                        i + 1
                    )
                    .ok();
                    let lv = self.fun.gen_reg();
                    writeln!(out, "{}{} = load i64, ptr {}", indent, lv, slot).ok();
                    let cmp = self.fun.gen_reg();
                    writeln!(out, "{}{} = icmp eq i64 {}, {}", indent, cmp, lv, elem_val).ok();
                    chain = Some(match chain {
                        None => cmp,
                        Some(prev) => {
                            let anded = self.fun.gen_reg();
                            writeln!(out, "{}{} = and i1 {}, {}", indent, anded, prev, cmp).ok();
                            anded
                        }
                    });
                }
                chain.unwrap_or_else(|| {
                    // All-wildcard tuple: matches unconditionally.
                    let r = self.fun.gen_reg();
                    writeln!(out, "{}{} = icmp eq i64 0, 0", indent, r).ok();
                    r
                })
            }
            crate::ast::Pattern::Range(start, end)
            | crate::ast::Pattern::RangeInclusive(start, end) => self.pattern_interval(
                (out, indent),
                ScrutRef {
                    reg: scrut,
                    ty: scrut_ty,
                },
                (
                    start,
                    end,
                    matches!(pat, crate::ast::Pattern::RangeInclusive(..)),
                ),
                |this, out, e| this.emit_expr(out, e, indent),
            ),
            crate::ast::Pattern::Multi(alts) => self.pattern_any(out, alts, |this, out, p| {
                this.emit_pattern_condition(p, scrut, scrut_ty, out, indent)
            }),
        }
    }

    /// 2026-11-28 (RC1): the comparator lane's declared width. Comparators
    /// used to name `llvm_type(l.ty)` while arithmetic named
    /// `binop_int_type()` — the same two registers could then be adapted by
    /// the record channel for arithmetic (trunc to the target word) but
    /// compared at the type width (i64), an impossible pair
    /// (`icmp eq i64 <i32>`, the rehash contains-lane). Record-first:
    /// an iN record on the LEFT operand is the value's real form and the
    /// compare must name it; the type spelling is the fallback.
    fn compare_width_for(&mut self, out: &str, l: &TypedRegister, r: &TypedRegister) -> String {
        // 2026-11-28 (daily_use_smoke): harvest before reading. The harvest is
        // sequential and positional — the LAST definition of a reused name
        // wins, which is exactly the dominance LLVM text guarantees. Without
        // it, `.get()` answered with a fact from an EARLIER inlined body that
        // reused the name (`%t9 = icmp ne i8 .., 0` at bit_string line 4290
        // shadowed main's `%t9 = add i64`, naming `icmp eq i1 <i64>`).
        self.harvest_emitted_widths(out);
        let picked = {
            // 2026-11-28 (daily_use_smoke regression): prefer THIS body's
            // record. `.get()` (any-epoch) answered with a fact from an
            // EARLIER body that reused this register name — an i1 recorded by
            // a Bool fast path in an inlined member surfaced as
            // `icmp eq i1 <i64>` in main's own match dispatch
            // (test_hashmap_rehash foreach-dominance). get_current honors the
            // epoch: this body's facts first, then any-epoch for values
            // carried in from dominating blocks, then the type.
            let via_current = |reg: &TypedRegister| -> Option<String> {
                self.fun
                    .value_llvm_ty
                    .get_current(&reg.name)
                    .cloned()
                    .filter(|w| w.starts_with('i'))
            };
            let via_any = |reg: &TypedRegister| -> Option<String> {
                self.fun
                    .value_llvm_ty
                    .get(&reg.name)
                    .cloned()
                    .filter(|w| w.starts_with('i'))
            };
            via_current(l)
                .or_else(|| via_current(r))
                .or_else(|| via_any(l))
                .or_else(|| via_any(r))
                .unwrap_or_else(|| self.llvm_type(&l.ty))
        };
        // TEMP: 2026-11-28 daily_use_smoke — names the comparator whose width
        // came out i1 so the emission site is identifiable. Remove once the
        // match-Bool regression is fixed.
        if picked == "i1" && std::env::var("BRIEV_CMP_DEBUG").is_ok() {
            eprintln!("[cmp1] l={} r={} picked=i1", l.name, r.name);
        }
        picked
    }

    /// 2026-12-20: Compare both range endpoints through ordinary typed operators.
    /// A target word or narrow value cannot be assumed to occupy an i64 slot.
    fn emit_range_condition(
        &mut self,
        out: &mut String,
        indent: &str,
        value: &TypedRegister,
        bounds: (&TypedRegister, &TypedRegister),
        inclusive: bool,
    ) -> String {
        let lower_result = self.fun.gen_reg();
        let lower = self.emit_normalized_binary_op(
            out,
            (&lower_result, indent),
            &BinaryOpKind::Ge,
            (value, bounds.0),
        );
        let lower_bool = self.coerce_to_i8_bool(out, indent, &lower);
        let upper_op = if inclusive {
            BinaryOpKind::Le
        } else {
            BinaryOpKind::Lt
        };
        let upper_result = self.fun.gen_reg();
        let upper = self.emit_normalized_binary_op(
            out,
            (&upper_result, indent),
            &upper_op,
            (value, bounds.1),
        );
        let upper_bool = self.coerce_to_i8_bool(out, indent, &upper);
        let both = self.fun.gen_reg();
        writeln!(
            out,
            "{indent}{both} = and i8 {}, {}",
            lower_bool.name, upper_bool.name
        )
        .ok();
        let condition = self.fun.gen_reg();
        writeln!(out, "{indent}{condition} = icmp ne i8 {both}, 0").ok();
        condition
    }

    /// Bind a pattern's Binding names to the scrutinee register (or sub-values)
    /// so the arm body resolves them. Variant tag tests are emitted separately;
    /// discarded subpatterns require no payload materialization.
    pub(crate) fn bind_pattern(
        &mut self,
        pat: &crate::ast::Pattern,
        scrut: &str,
        scrut_ty: &Type,
        out: &mut String,
        indent: &str,
    ) {
        match pat {
            crate::ast::Pattern::Binding(name) => {
                // 2026-12-01 (#188 follow-up): bind the SCRUTINEE's declared
                // type, not a hardcoded `Int`. The register is the scrutinee's
                // value at its declared representation (`ptr` for a String),
                // so an Int-typed binding made the merge phi `i64` over a
                // `ptr` edge (`'%tN' defined with type 'ptr' but expected
                // 'i64'`). The enum-variant arm below already resolves its
                // payload type; the plain binding arm was never migrated.
                self.fun
                    .last_val_temps
                    .insert(name.clone(), scrut.to_string());
                self.fun
                    .last_val_types
                    .insert(name.clone(), scrut_ty.clone());
                self.fun
                    .let_bindings
                    .insert(name.clone(), scrut.to_string());
                self.fun
                    .let_binding_types
                    .insert(name.clone(), scrut_ty.clone());
                self.fun
                    .let_original_types
                    .insert(name.clone(), scrut_ty.clone());
            }
            // 2026-08-22 (Phase 3b): a typed sum binding UNBOXES the payload
            // at the member's representation — the arm body sees a genuine
            // member-typed register, not the tagged handle.
            crate::ast::Pattern::TypedBinding(name, ty) => {
                // One load feeds both maps: the arm body reads the binding
                // through either path (last_val_temps for expressions,
                // let_bindings for name resolution), so both must hold the
                // SAME unboxed register.
                let payload = self.unwrap_union_payload(out, indent, scrut, ty);
                let reg = payload.name;
                self.fun.last_val_temps.insert(name.clone(), reg.clone());
                self.fun.last_val_types.insert(name.clone(), (**ty).clone());
                self.fun.let_bindings.insert(name.clone(), reg);
                self.fun
                    .let_binding_types
                    .insert(name.clone(), (**ty).clone());
                self.fun
                    .let_original_types
                    .insert(name.clone(), (**ty).clone());
            }
            // 2026-08-23 (Phase 5d); 2026-08-26 (Track B): an ENUM VARIANT
            // arm extracts the payload (slot 1 of the tagged image). Single
            // payload binds directly; MULTI payload stores a Tuple image in
            // the slot — Binding/Wildcard sub-patterns read elements at
            // [1..] of that image, symmetric with construction. Non-binding
            // sub-patterns (literals/nested) remain a staged boundary.
            // 2026-11-03: tag-only matches bind no payload. Materializing an
            // owned inline-object copy for `_` leaks an unreachable allocation;
            // zero-payload variants must not read a nonexistent slot either.
            // Retire this arm only with shared demand-driven pattern lowering.
            crate::ast::Pattern::EnumVariant(_, subpats)
                if subpats
                    .iter()
                    .all(|pattern| matches!(pattern, crate::ast::Pattern::Wildcard)) => {}
            crate::ast::Pattern::EnumVariant(vname, subpats) => {
                let nested = subpats.iter().any(|sp| {
                    matches!(
                        sp,
                        crate::ast::Pattern::Literal(_)
                            | crate::ast::Pattern::Tuple(_)
                            | crate::ast::Pattern::EnumVariant(_, _)
                            | crate::ast::Pattern::TypedBinding(_, _)
                            | crate::ast::Pattern::Range(_, _)
                            | crate::ast::Pattern::RangeInclusive(_, _)
                            | crate::ast::Pattern::Multi(_)
                    )
                });
                if nested {
                    panic!(
                        "enum variant '{vname}' with literal/nested \\
                         sub-patterns is staged — bind names or use `_`"
                    );
                }
                // 2026-10-05 (json.bv match-binding): the payload binding takes
                // the VARIANT'S declared payload type (generic params resolved
                // against the scrutinee), not a hardcoded Int. Without this a
                // struct payload (`Ok(frame)`) bound an Int-typed register and
                // `frame.value` panicked in emit_field_access.
                let declared = self.enum_payload_type(scrut_ty, vname);
                if subpats.len() <= 1 {
                    // Single/zero payload: slot 1 IS the value. Unbox through
                    // the shared helper so the register's representation
                    // matches the payload type — a String payload comes back
                    // as a ptr, a Float as a native float, an obj/struct/List
                    // handle as its i64 box. (A raw i64 typed `String` made
                    // `Err(e)` re-box `ptrtoint ptr <i64>` — invalid IR.)
                    let pty = declared.unwrap_or(Type::int());
                    let tag_idx = self
                        .enum_variant_ctor(vname)
                        .map(|(_, idx)| idx)
                        .unwrap_or(usize::MAX);
                    debug_assert!(
                        tag_idx == usize::MAX
                            || self
                                .ctx
                                .enum_lowering
                                .agrees_with_tag(scrut_ty, tag_idx, vname),
                        "match/layout disagreement for variant {vname} tag {tag_idx}"
                    );
                    let inline_payload = self
                        .enum_layout(scrut_ty)
                        .and_then(|l| l.variant_payload_inline.get(tag_idx).copied())
                        .unwrap_or(false);
                    let inline_object = self
                        .enum_layout(scrut_ty)
                        .and_then(|l| l.variant_payload_inline_object.get(tag_idx).copied())
                        .unwrap_or(false);
                    let payload = if inline_object {
                        self.emit_owned_object_payload(out, indent, scrut, &pty)
                    } else if inline_payload {
                        let base = self.fun.gen_reg();
                        {
                            let hw = format!("i{}", self.ctx.int_bits);
                            writeln!(out, "{}{} = inttoptr {} {} to ptr", indent, base, hw, scrut)
                                .ok();
                        }
                        let nested = self.fun.gen_reg();
                        writeln!(
                            out,
                            "{}{} = getelementptr i64, ptr {}, i64 1",
                            indent, nested, base
                        )
                        .ok();
                        let handle = self.fun.gen_reg();
                        {
                            let hw = format!("i{}", self.ctx.int_bits);
                            writeln!(
                                out,
                                "{}{} = ptrtoint ptr {} to {}",
                                indent, handle, nested, hw
                            )
                            .ok();
                        }
                        TypedRegister {
                            name: handle,
                            ty: pty.clone(),
                        }
                    } else {
                        self.unwrap_union_payload(out, indent, scrut, &pty)
                    };
                    for sp in subpats {
                        if let crate::ast::Pattern::Binding(bn) = sp {
                            self.fun
                                .last_val_temps
                                .insert(bn.clone(), payload.name.clone());
                            self.fun.last_val_types.insert(bn.clone(), pty.clone());
                            self.fun
                                .let_bindings
                                .insert(bn.clone(), payload.name.clone());
                            self.fun.let_binding_types.insert(bn.clone(), pty.clone());
                            self.fun.let_original_types.insert(bn.clone(), pty.clone());
                        }
                    }
                } else {
                    let base = self.fun.gen_reg();
                    {
                        let hw = format!("i{}", self.ctx.int_bits);
                        writeln!(out, "{}{} = inttoptr {} {} to ptr", indent, base, hw, scrut).ok();
                    }
                    let slot = self.fun.gen_reg();
                    writeln!(
                        out,
                        "{}{} = getelementptr i64, ptr {}, i64 1",
                        indent, slot, base
                    )
                    .ok();
                    let raw = self.fun.gen_reg();
                    writeln!(out, "{}{} = load i64, ptr {}", indent, raw, slot).ok();
                    // Multi payload: `raw` is a tuple-image handle
                    // ([count, e0, e1, …]); element j lives at slot j+1.
                    let elems: Vec<Type> = match declared {
                        Some(Type::Tuple(es)) => es,
                        _ => Vec::new(),
                    };
                    for (j, sp) in subpats.iter().enumerate() {
                        let crate::ast::Pattern::Binding(bn) = sp else {
                            continue; // wildcard — nothing to bind
                        };
                        let et = elems.get(j).cloned().unwrap_or(Type::int());
                        let tbase = self.fun.gen_reg();
                        self.inttoptr_word(out, indent, &tbase, &raw);
                        let eslot = self.fun.gen_reg();
                        writeln!(
                            out,
                            "{}{} = getelementptr i64, ptr {}, i64 {}",
                            indent,
                            eslot,
                            tbase,
                            j + 1
                        )
                        .ok();
                        let ev = self.fun.gen_reg();
                        writeln!(out, "{}{} = load i64, ptr {}", indent, ev, eslot).ok();
                        // 2026-11-30 (issue #175): decode the boxed element word
                        // to the declared member representation (String -> ptr,
                        // Bool -> i8, …) exactly as a single-payload binding
                        // does. Binding the raw i64 under the member type made
                        // consumers emit `ptrtoint ptr <i64>` (invalid IR).
                        let decoded = self.decode_boxed_payload_word(out, indent, &ev, &et);
                        self.bind_payload_name(bn, &decoded.name, &decoded.ty);
                    }
                }
            }
            _ => {}
        }
        let _ = scrut_ty;
    }

    // ── HIR-native match patterns (2026-11-13, H5 phase C) ──────────────
    // These mirror the AST pattern helpers above instruction-for-instruction:
    // the pattern surface is 1:1 (`hir::to_ast::pattern` is lossless), so the
    // HIR dispatch needs no reconstructed AST. Literal leaves emit through
    // `emit_hir_operand` (the same helper the arm bodies use).

    /// HIR twin of `emit_pattern_condition`.
    pub(crate) fn emit_hir_pattern_condition(
        &mut self,
        pat: &crate::hir::pattern::HirPattern,
        scrut: ScrutRef<'_>,
        out: &mut String,
        indent: &str,
    ) -> String {
        use crate::hir::expr::{HirExpr, HirExprKind, HirLiteral};
        use crate::hir::pattern::HirPatternKind as K;
        let (scrut, scrut_ty) = (scrut.reg, scrut.ty);
        match &pat.kind {
            K::Wildcard | K::Binding(_) => {
                let r = self.fun.gen_reg();
                writeln!(out, "{}{} = icmp eq i64 0, 0", indent, r).ok();
                r
            }
            K::TypedBinding(_, member) => {
                self.emit_union_tag_test(out, indent, scrut, scrut_ty, member)
            }
            K::EnumVariant(vname, _) => {
                let Some((_, tag_idx)) = self.enum_variant_ctor(vname) else {
                    let r = self.fun.gen_reg();
                    writeln!(out, "{}{} = icmp eq i64 0, 1", indent, r).ok();
                    return r;
                };
                let base = self.fun.gen_reg();
                {
                    // 2026-11-24 (BUGS.md wasm32 width class): `inttoptr`
                    // requires its declared source width to match the value
                    // exactly. A scrutinee read from an i64 box is narrowed
                    // here; an unknown width is left as it was.
                    let narrowed = self.narrow_handle_to_target_width(out, indent, scrut);
                    let hw = format!("i{}", self.ctx.int_bits);
                    writeln!(
                        out,
                        "{}{} = inttoptr {} {} to ptr",
                        indent, base, hw, narrowed
                    )
                    .ok();
                }
                let slot = self.fun.gen_reg();
                writeln!(
                    out,
                    "{}{} = getelementptr i64, ptr {}, i64 0",
                    indent, slot, base
                )
                .ok();
                let tag = self.fun.gen_reg();
                writeln!(out, "{}{} = load i64, ptr {}", indent, tag, slot).ok();
                let r = self.fun.gen_reg();
                writeln!(out, "{}{} = icmp eq i64 {}, {}", indent, r, tag, tag_idx).ok();
                r
            }
            K::Literal(lit) => {
                let literal = self
                    .emit_hir_operand(out, lit, indent)
                    .expect("lossless pattern literal");
                let literal = self.coerce_register_value(out, indent, &literal, scrut_ty);
                let value = TypedRegister {
                    name: scrut.to_string(),
                    ty: scrut_ty.clone(),
                };
                let result = self.fun.gen_reg();
                let compared = self.emit_normalized_binary_op(
                    out,
                    (&result, indent),
                    &BinaryOpKind::Eq,
                    (&value, &literal),
                );
                let boolean = self.coerce_to_i8_bool(out, indent, &compared);
                let condition = self.fun.gen_reg();
                writeln!(out, "{indent}{condition} = icmp ne i8 {}, 0", boolean.name).ok();
                condition
            }
            K::Tuple(subpats) => self.emit_hir_tuple_pattern_condition(out, indent, subpats, scrut),
            K::Range(start, end) | K::RangeInclusive(start, end) => self.pattern_interval(
                (out, indent),
                ScrutRef {
                    reg: scrut,
                    ty: scrut_ty,
                },
                (start, end, matches!(pat.kind, K::RangeInclusive(..))),
                |this, out, e| {
                    this.emit_hir_operand(out, e, indent)
                        .expect("lossless range endpoint")
                },
            ),
            K::Multi(alts) => self.pattern_any(out, alts, |this, out, p| {
                this.emit_hir_pattern_condition(
                    p,
                    ScrutRef {
                        reg: scrut,
                        ty: scrut_ty,
                    },
                    out,
                    indent,
                )
            }),
        }
    }

    /// HIR tuple-pattern condition (memberwise literal comparison).
    fn emit_hir_tuple_pattern_condition(
        &mut self,
        out: &mut String,
        indent: &str,
        subpats: &[crate::hir::pattern::HirPattern],
        scrut: &str,
    ) -> String {
        use crate::hir::expr::{HirExpr, HirExprKind, HirLiteral};
        use crate::hir::pattern::HirPatternKind as K;
        let mut chain: Option<String> = None;
        for (i, sp) in subpats.iter().enumerate() {
            let scalar = match &sp.kind {
                K::Literal(HirExpr {
                    kind: HirExprKind::Literal(HirLiteral::Int(n)),
                    ..
                }) => Some(*n),
                K::Literal(HirExpr {
                    kind: HirExprKind::Literal(HirLiteral::Bool(b)),
                    ..
                }) => Some(i64::from(*b)),
                K::Wildcard | K::Binding(_) => None,
                _ => None,
            };
            let Some(elem_val) = scalar else { continue };
            let base = self.fun.gen_reg();
            {
                let hw = format!("i{}", self.ctx.int_bits);
                writeln!(out, "{}{} = inttoptr {} {} to ptr", indent, base, hw, scrut).ok();
            }
            let slot = self.fun.gen_reg();
            writeln!(
                out,
                "{}{} = getelementptr i64, ptr {}, i64 {}",
                indent,
                slot,
                base,
                i + 1
            )
            .ok();
            let lv = self.fun.gen_reg();
            writeln!(out, "{}{} = load i64, ptr {}", indent, lv, slot).ok();
            let cmp = self.fun.gen_reg();
            writeln!(out, "{}{} = icmp eq i64 {}, {}", indent, cmp, lv, elem_val).ok();
            chain = Some(match chain {
                None => cmp,
                Some(prev) => {
                    let anded = self.fun.gen_reg();
                    writeln!(out, "{}{} = and i1 {}, {}", indent, anded, prev, cmp).ok();
                    anded
                }
            });
        }
        chain.unwrap_or_else(|| {
            let r = self.fun.gen_reg();
            writeln!(out, "{}{} = icmp eq i64 0, 0", indent, r).ok();
            r
        })
    }

    /// HIR enum-variant payload binding (single or multi payload).
    fn bind_hir_enum_variant(
        &mut self,
        out: &mut String,
        indent: &str,
        pat: &crate::hir::pattern::HirPattern,
        scrut: ScrutRef<'_>,
    ) {
        use crate::hir::pattern::HirPatternKind as K;
        let K::EnumVariant(vname, subpats) = &pat.kind else {
            return;
        };
        let nested = subpats.iter().any(|sp| {
            matches!(
                sp.kind,
                K::Literal(_)
                    | K::Tuple(_)
                    | K::EnumVariant(_, _)
                    | K::TypedBinding(_, _)
                    | K::Range(_, _)
                    | K::RangeInclusive(_, _)
                    | K::Multi(_)
            )
        });
        if nested {
            panic!(
                "enum variant '{vname}' with literal/nested \
                 sub-patterns is staged — bind names or use `_`"
            );
        }
        let ctx = EnumBindCtx {
            vname,
            subpats,
            scrut: scrut.reg,
            scrut_ty: scrut.ty,
        };
        let declared = self.enum_payload_type(scrut.ty, vname);
        if subpats.len() <= 1 {
            self.bind_hir_enum_single(out, indent, ctx, declared);
        } else {
            self.bind_hir_enum_multi(out, indent, ctx, declared);
        }
    }

    /// Single/zero-payload enum binding: slot 1 carries the payload.
    fn bind_hir_enum_single(
        &mut self,
        out: &mut String,
        indent: &str,
        ctx: EnumBindCtx<'_>,
        declared: Option<Type>,
    ) {
        use crate::hir::pattern::HirPatternKind as K;
        let scrut_ty = ctx.scrut_ty;
        let pty = declared.unwrap_or(Type::int());
        let tag_idx = self
            .enum_variant_ctor(ctx.vname)
            .map(|(_, idx)| idx)
            .unwrap_or(usize::MAX);
        debug_assert!(
            tag_idx == usize::MAX
                || self
                    .ctx
                    .enum_lowering
                    .agrees_with_tag(scrut_ty, tag_idx, ctx.vname),
            "match/layout disagreement for variant {} tag {tag_idx}",
            ctx.vname
        );
        let inline_payload = self
            .enum_layout(scrut_ty)
            .and_then(|l| l.variant_payload_inline.get(tag_idx).copied())
            .unwrap_or(false);
        let inline_object = self
            .enum_layout(scrut_ty)
            .and_then(|l| l.variant_payload_inline_object.get(tag_idx).copied())
            .unwrap_or(false);
        let payload = if inline_object {
            self.emit_owned_object_payload(out, indent, ctx.scrut, &pty)
        } else if inline_payload {
            let base = self.fun.gen_reg();
            {
                let hw = format!("i{}", self.ctx.int_bits);
                writeln!(
                    out,
                    "{}{} = inttoptr {} {} to ptr",
                    indent, base, hw, ctx.scrut
                )
                .ok();
            }
            let nested = self.fun.gen_reg();
            writeln!(
                out,
                "{}{} = getelementptr i64, ptr {}, i64 1",
                indent, nested, base
            )
            .ok();
            let handle = self.fun.gen_reg();
            {
                let hw = format!("i{}", self.ctx.int_bits);
                writeln!(
                    out,
                    "{}{} = ptrtoint ptr {} to {}",
                    indent, handle, nested, hw
                )
                .ok();
            }
            TypedRegister {
                name: handle,
                ty: pty.clone(),
            }
        } else {
            self.unwrap_union_payload(out, indent, ctx.scrut, &pty)
        };
        for sp in ctx.subpats {
            if let K::Binding(bn) = &sp.kind {
                self.bind_payload_name(bn, &payload.name, &pty);
            }
        }
    }

    /// Multi-payload enum binding: slot 1 holds a `[count, e0, …]` tuple image.
    fn bind_hir_enum_multi(
        &mut self,
        out: &mut String,
        indent: &str,
        ctx: EnumBindCtx<'_>,
        declared: Option<Type>,
    ) {
        use crate::hir::pattern::HirPatternKind as K;
        let base = self.fun.gen_reg();
        {
            let hw = format!("i{}", self.ctx.int_bits);
            writeln!(
                out,
                "{}{} = inttoptr {} {} to ptr",
                indent, base, hw, ctx.scrut
            )
            .ok();
        }
        let slot = self.fun.gen_reg();
        writeln!(
            out,
            "{}{} = getelementptr i64, ptr {}, i64 1",
            indent, slot, base
        )
        .ok();
        let raw = self.fun.gen_reg();
        writeln!(out, "{}{} = load i64, ptr {}", indent, raw, slot).ok();
        let elems: Vec<Type> = match declared {
            Some(Type::Tuple(es)) => es,
            _ => Vec::new(),
        };
        for (j, sp) in ctx.subpats.iter().enumerate() {
            let K::Binding(bn) = &sp.kind else {
                continue;
            };
            let et = elems.get(j).cloned().unwrap_or(Type::int());
            let tbase = self.fun.gen_reg();
            self.inttoptr_word(out, indent, &tbase, &raw);
            let eslot = self.fun.gen_reg();
            writeln!(
                out,
                "{}{} = getelementptr i64, ptr {}, i64 {}",
                indent,
                eslot,
                tbase,
                j + 1
            )
            .ok();
            let ev = self.fun.gen_reg();
            writeln!(out, "{}{} = load i64, ptr {}", indent, ev, eslot).ok();
            // 2026-11-30 (issue #175): decode the boxed element word to its
            // declared member representation — see
            // `decode_boxed_payload_word`. Binding the raw i64 as a String made
            // the consumer emit `ptrtoint ptr <i64>` (invalid IR).
            let decoded = self.decode_boxed_payload_word(out, indent, &ev, &et);
            self.bind_payload_name(bn, &decoded.name, &decoded.ty);
        }
    }

    /// Record a pattern payload name in every lookup map the arm body reads.
    fn bind_payload_name(&mut self, name: &str, reg: &str, ty: &Type) {
        self.fun
            .last_val_temps
            .insert(name.to_string(), reg.to_string());
        self.fun.last_val_types.insert(name.to_string(), ty.clone());
        self.fun
            .let_bindings
            .insert(name.to_string(), reg.to_string());
        self.fun
            .let_binding_types
            .insert(name.to_string(), ty.clone());
        self.fun
            .let_original_types
            .insert(name.to_string(), ty.clone());
    }

    /// HIR twin of `bind_pattern` (payload unboxing + name binding).
    pub(crate) fn bind_hir_pattern(
        &mut self,
        pat: &crate::hir::pattern::HirPattern,
        scrut: ScrutRef<'_>,
        out: &mut String,
        indent: &str,
    ) {
        use crate::hir::pattern::HirPatternKind as K;
        let (scrut, scrut_ty) = (scrut.reg, scrut.ty);
        match &pat.kind {
            K::Binding(name) => {
                // 2026-12-01 (#188 follow-up): bind the scrutinee's declared
                // type, matching `bind_pattern` (AST) — see that arm.
                self.fun
                    .last_val_temps
                    .insert(name.clone(), scrut.to_string());
                self.fun
                    .last_val_types
                    .insert(name.clone(), scrut_ty.clone());
                self.fun
                    .let_bindings
                    .insert(name.clone(), scrut.to_string());
                self.fun
                    .let_binding_types
                    .insert(name.clone(), scrut_ty.clone());
                self.fun
                    .let_original_types
                    .insert(name.clone(), scrut_ty.clone());
            }
            K::TypedBinding(name, ty) => {
                let payload = self.unwrap_union_payload(out, indent, scrut, ty);
                let reg = payload.name;
                self.fun.last_val_temps.insert(name.clone(), reg.clone());
                self.fun.last_val_types.insert(name.clone(), ty.clone());
                self.fun.let_bindings.insert(name.clone(), reg);
                self.fun.let_binding_types.insert(name.clone(), ty.clone());
                self.fun.let_original_types.insert(name.clone(), ty.clone());
            }
            K::EnumVariant(_, subpats)
                if subpats
                    .iter()
                    .all(|pattern| matches!(pattern.kind, K::Wildcard)) => {}
            K::EnumVariant(_, _) => {
                self.bind_hir_enum_variant(
                    out,
                    indent,
                    pat,
                    ScrutRef {
                        reg: scrut,
                        ty: scrut_ty,
                    },
                );
            }
            _ => {}
        }
    }

    /// Does the count's own declared type prove it lies inside `width`?
    ///
    /// 2026-12-06 (typed-asm plan C4b, Rule 25): the refinement `Int in 0..W` is a
    /// discharged obligation — `0 <= n` and `n < W` were proven where the value
    /// was made — so the shift needs no clamp. Only a zero-based ceiling that fits
    /// the operand qualifies; anything else keeps the total form.
    fn count_type_proves_width(ty: &Type, width: &str) -> bool {
        let bits: u64 = width.trim_start_matches('i').parse().unwrap_or(0);
        if bits == 0 {
            return false;
        }
        matches!(
            ty,
            Type::Constrained(_, crate::ast::BitRange::Range(lo, hi))
                if *lo == 0 && (*hi as u64) <= bits
        )
    }

    /// Resolve the current register for a name bound by `let` (or a pending
    /// last-value temp). Used to load a closure's env-address value.
    fn resolve_name_register(&self, name: &str) -> String {
        self.fun
            .last_val_temps
            .get(name)
            .cloned()
            .or_else(|| self.fun.let_bindings.get(name).cloned())
            .unwrap_or_else(|| panic!("closure '{}' has no binding register", name))
    }

    /// 2026-07-25: Return the integer type for binary operations based on
    /// the function's narrowed max width, or "i64" if no narrowing applies.
    /// 2026-07-25: Always return i64 for integer binary operations.
    /// Intermediate SSA values match the target's native integer width.
    /// 2026-07-29: Use self.ctx.int_bits instead of hardcoded i64 for
    /// cross-target correctness (wasm32 uses i32 intermediate values).
    fn binop_int_type(&self) -> String {
        format!("i{}", self.ctx.int_bits)
    }

    /// 2026-07-18: Try to emit a binary operation from config/llvm-ops.toml.
    /// Returns Some(reg) if the config had a matching template, None to fall
    /// through to the hardcoded match arms in emit_binary_op.
    fn emit_binop_from_config(
        &mut self,
        out: &mut String,
        v: &str,
        kind: &BinaryOpKind,
        l: &TypedRegister,
        r: &TypedRegister,
        indent: &str,
        ret_ty: &Type,
    ) -> Option<TypedRegister> {
        let op_name = match kind {
            BinaryOpKind::Add => "Add",
            BinaryOpKind::Sub => "Sub",
            BinaryOpKind::Mul => "Mul",
            BinaryOpKind::Div => "Div",
            BinaryOpKind::Mod => "Rem",
            BinaryOpKind::Eq => "Eq",
            BinaryOpKind::Neq => "Neq",
            BinaryOpKind::Lt => "Lt",
            BinaryOpKind::Gt => "Gt",
            BinaryOpKind::Ge => "Ge",
            BinaryOpKind::And => "And",
            BinaryOpKind::Or => "Or",
            BinaryOpKind::Shl => "Shl",
            BinaryOpKind::Shr => "Shr",
            BinaryOpKind::BitAnd => "BitAnd",
            BinaryOpKind::BitOr => "BitOr",
            BinaryOpKind::BitXor => "BitXor",
            // 2026-07-22: Concat is handled by emit_inline_concat directly
            // (not by config templates). Short-circuit here to avoid the
            // unnecessary llvm_type + template_for_op lookup.
            BinaryOpKind::Concat => return None,
            _ => return None,
        };
        // 2026-12-06 (typed-asm plan C4b): a shift's count domain is the
        // OPERAND WIDTH, and the bare instruction is poison outside it. The
        // single-line template cannot express a clamp + select, so shifts
        // take the total emitter here and never reach the template lookup.
        if matches!(kind, BinaryOpKind::Shl | BinaryOpKind::Shr) {
            let width = self.llvm_type(&l.ty);
            let op = if matches!(kind, BinaryOpKind::Shl) {
                "shl"
            } else {
                "ashr"
            };
            // Rule 25: a count whose TYPE carries the bound (`Int in 0..W`) is
            // a proof, so the clamp pair is dead. The guard stays in the
            // source where the value was made; it is not re-derived here.
            if Self::count_type_proves_width(&r.ty, &width) {
                writeln!(out, "{indent}{v} = {op} {width} {}, {}", l.name, r.name).ok();
            } else {
                self.emit_total_shift(out, v, op, &width, &l.name, &r.name, indent);
            }
            self.fun.record_value_width(v.to_string(), &width);
            return Some(TypedRegister {
                name: v.to_string(),
                ty: ret_ty.clone(),
            });
        }
        // 2026-08-01 (B1): String operands NEVER go through the config
        // template path. Their flexible primordial has bytes=0, so the
        // integer template derivation produces `i0` (invalid IR), and more
        // fundamentally Eq/Ne on Strings is a CONTENT comparison handled by
        // the dedicated arm in emit_binary_op (briev_str_eq). Returning None
        // here routes String ops to that arm.
        if self.is_string_operand(&l.ty) || self.is_string_operand(&r.ty) {
            return None;
        }
        // Get the llvm_type of the LHS operand to drive template dispatch
        // 2026-11-28 (RC1): comparator templates name the RECORDED width —
        // llvm_type(Int) = i32 on wasm32 while both records were i64 (atomic
        // loads), and the config template then emitted `icmp eq i32 <i64>`
        // (spsc sring_pop). Same rule as compare_width_for in the fallback.
        let llvm_ty = if matches!(
            kind,
            BinaryOpKind::Eq
                | BinaryOpKind::Neq
                | BinaryOpKind::Lt
                | BinaryOpKind::Le
                | BinaryOpKind::Gt
                | BinaryOpKind::Ge
        ) {
            self.compare_width_for(out, l, r)
        } else {
            self.llvm_type(&l.ty)
        };
        // Get byte width from the universe if available
        let bytes = self
            .ctx
            .type_universe
            .as_ref()
            .and_then(|u| l.ty.universe_key().and_then(|k| u.get(k)))
            .map(|rt| rt.bytes)
            .unwrap_or(8u64);
        let tmpl = template_for_op(op_name, &llvm_ty, bytes, self.fun.float_licence)?;
        let is_cmp = matches!(
            kind,
            BinaryOpKind::Eq
                | BinaryOpKind::Neq
                | BinaryOpKind::Lt
                | BinaryOpKind::Le
                | BinaryOpKind::Gt
                | BinaryOpKind::Ge
        );
        // 2026-07-20: Templates include "%v = " prefix — strip it since the
        // caller writes "{v} = {line}" (avoiding double "=").
        let bare = tmpl.replace("%v = ", "");
        let line = bare.replace("%a", &l.name).replace("%b", &r.name);
        if is_cmp {
            let icmp_reg = self.fun.gen_reg();
            writeln!(out, "{}{} = {}", indent, icmp_reg, line).ok();
            writeln!(out, "{}{} = zext i1 {} to i8", indent, v, icmp_reg).ok();
            Some(TypedRegister {
                name: v.to_string(),
                ty: Type::bool_(),
            })
        } else {
            // SPEC 2.4 (2026-12-23): the frontend rejects every integer `/` or
            // `%` whose divisor is not proven nonzero. Surviving integer arms
            // therefore lower directly; float arms keep IEEE semantics.
            // 2026-07-30: Preserve Ptr type for pointer arithmetic so downstream
            // Deref can detect it needs inttoptr before load/store. Ptr values are
            // stored as i64 internally (ptrtoint at function entry), but the type
            // must remain Ptr so consumption sites know to convert back.
            let effective_ret_ty = if matches!(kind, BinaryOpKind::Add | BinaryOpKind::Sub) {
                if matches!(l.ty, Type::Ptr(_)) {
                    l.ty.clone()
                } else if matches!(r.ty, Type::Ptr(_)) {
                    r.ty.clone()
                } else {
                    ret_ty.clone()
                }
            } else {
                ret_ty.clone()
            };
            writeln!(out, "{}{} = {}", indent, v, line).ok();
            Some(TypedRegister {
                name: v.to_string(),
                ty: effective_ret_ty,
            })
        }
    }

    /// Emit a binary operation.
    /// 2026-10-15 (bool-width canonicalization, plan
    /// docs/plans/2026-10-15-bool-width-canonicalization.md): the canonical
    /// Bool register is an i8 holding 0/1 — invariant I1. The casting graph
    /// fixes Bool at i8 (`Fixed("i8")`), comparisons emit `zext i1 to i8`,
    /// and every consumer (`trunc i8 … to i1`, 11 sites) assumes it. The
    /// logic ops (`&&`/`||`/`!`) were the one producer that emitted at the
    /// OPERAND's width while still labeling the result `bool_()` — a wide
    /// operand produced `or i64` under a bool label and the consumer's
    /// `trunc i8` mis-typed (clang: "defined with type 'i64' but expected
    /// 'i8'"). Normalize any operand to the canonical form so I1 holds by
    /// construction. Undo: restore the And/Or/Not arms to direct
    /// `llvm_type(&l.ty)` emission (re-opens the class; the IR regression
    /// test catches it).
    // 2026-12-23 (SPEC 2.4): no runtime integer-divisor guard is emitted.
    // The checked frontend rejects any integer `/` or `%` whose divisor is not
    // proven nonzero before code generation. Keeping a guard here would add a
    // branch to already-proven code and reintroduce a runtime failure path the
    // language no longer has.

    pub(super) fn coerce_to_i8_bool(
        &mut self,
        out: &mut String,
        indent: &str,
        reg: &TypedRegister,
    ) -> TypedRegister {
        if reg.ty == Type::bool_() {
            return reg.clone();
        }
        let ty_str = self.llvm_type(&reg.ty);
        if ty_str == "i8" {
            return reg.clone();
        }
        let v = self.fun.gen_reg();
        // 2026-10-25: boxed Bool/Char parameters are i64 in SSA while their
        // Briev binding type says Int; truncating by llvm_type(Int)=i32
        // produced `trunc i32 %ac3` on an i64 register.
        let actual_ty =
            if self.fun.boxed_scalar_regs.contains(&reg.name) || reg.name.starts_with("%ac") {
                "i64"
            } else {
                ty_str.as_str()
            };
        if actual_ty == "i1" {
            writeln!(out, "{}{} = zext i1 {} to i8", indent, v, reg.name).ok();
        } else {
            writeln!(
                out,
                "{}{} = trunc {} {} to i8",
                indent, v, actual_ty, reg.name
            )
            .ok();
        }
        TypedRegister {
            name: v,
            ty: Type::bool_(),
        }
    }

    /// 2026-11-28 (RC1): the integer width a Briev type resolves to on this
    /// target — None for non-integer types. The type-side half of the
    /// record-vs-type comparison: a record wider than the target word widens
    /// the op only when the TYPE is also wider (Int64); a wide record over a
    /// narrow type is the boxed-word ABI and truncates.
    fn int_type_bits(&self, ty: &Type) -> Option<u32> {
        let ll = self.llvm_type(ty);
        if ll.starts_with('i') {
            ll[1..].parse::<u32>().ok()
        } else {
            None
        }
    }

    /// 2026-12-23: prime a direct float literal operand with the LLVM floating
    /// width of its peer. The pending width is consumed only by a literal leaf
    /// and cleared immediately after that operand emits.
    fn prime_float_literal_for_register(&mut self, other: &TypedRegister) {
        let ll = self.llvm_type(&other.ty);
        if super::fp_width(&ll).is_some() {
            self.fun.pending_float_width = Some(ll);
        } else {
            self.fun.pending_float_width = None;
        }
    }

    /// 2026-12-23: emit both operands while giving a direct float literal the
    /// width of its non-literal peer. When the literal is on the left, its
    /// pure leaf may be emitted after the peer; no observable side effect
    /// changes order because the literal has none.
    fn emit_binary_operands_ast(
        &mut self,
        out: &mut String,
        lhs: &Expr,
        rhs: &Expr,
        indent: &str,
    ) -> (TypedRegister, TypedRegister) {
        let lhs_lit = is_direct_float_literal_ast(lhs);
        let rhs_lit = is_direct_float_literal_ast(rhs);
        self.fun.pending_float_width = None;
        if lhs_lit && !rhs_lit {
            let r = self.emit_expr(out, rhs, indent);
            self.prime_float_literal_for_register(&r);
            let l = self.emit_expr(out, lhs, indent);
            self.fun.pending_float_width = None;
            (l, r)
        } else {
            let l = self.emit_expr(out, lhs, indent);
            if rhs_lit && !lhs_lit {
                self.prime_float_literal_for_register(&l);
            }
            let r = self.emit_expr(out, rhs, indent);
            self.fun.pending_float_width = None;
            (l, r)
        }
    }

    fn emit_binary_operands_hir(
        &mut self,
        out: &mut String,
        left: &crate::hir::expr::HirExpr,
        right: &crate::hir::expr::HirExpr,
        indent: &str,
    ) -> Option<(TypedRegister, TypedRegister)> {
        let lhs_lit = is_direct_float_literal_hir(left);
        let rhs_lit = is_direct_float_literal_hir(right);
        self.fun.pending_float_width = None;
        if lhs_lit && !rhs_lit {
            let r = self.emit_hir_operand(out, right, indent)?;
            self.prime_float_literal_for_register(&r);
            let l = self.emit_hir_operand(out, left, indent)?;
            self.fun.pending_float_width = None;
            Some((l, r))
        } else {
            let l = self.emit_hir_operand(out, left, indent)?;
            if rhs_lit && !lhs_lit {
                self.prime_float_literal_for_register(&l);
            }
            let r = self.emit_hir_operand(out, right, indent)?;
            self.fun.pending_float_width = None;
            Some((l, r))
        }
    }

    /// Integer arithmetic wraps; no-wrap flags require a per-operation overflow proof.
    pub(super) fn emit_binary_op(
        &mut self,
        out: &mut String,
        v: &str,
        kind: &crate::ast::BinaryOpKind,
        l: &TypedRegister,
        r: &TypedRegister,
        indent: &str,
    ) -> TypedRegister {
        self.emit_binary_op_with_proof(out, v, kind, l, r, indent, None)
    }

    /// PE-5 C2: proof-bearing binary emission. The optional proof is consumed
    /// only by the integer Div/Mod path; all other dispatch falls through to
    /// the existing config/match arms unchanged.
    pub(super) fn emit_binary_op_with_proof(
        &mut self,
        out: &mut String,
        v: &str,
        kind: &crate::ast::BinaryOpKind,
        l: &TypedRegister,
        r: &TypedRegister,
        indent: &str,
        proof: Option<&DivRemProof>,
    ) -> TypedRegister {
        // 2026-07-26: SIMD vector ops — when both operands are Vector<T,N>,
        // emit LLVM vector instructions (<N x T>).
        if let Type::Vector(l_inner, l_dims) = &l.ty {
            if let Type::Vector(r_inner, r_dims) = &r.ty {
                if l_inner == r_inner && l_dims == r_dims {
                    let op_name = match kind {
                        crate::ast::BinaryOpKind::Add => "add",
                        crate::ast::BinaryOpKind::Sub => "sub",
                        crate::ast::BinaryOpKind::Mul => "mul",
                        crate::ast::BinaryOpKind::Div => "sdiv",
                        _ => {
                            return TypedRegister {
                                name: v.to_string(),
                                ty: l.ty.clone(),
                            };
                        }
                    };
                    let vec_ty = self.llvm_type(&l.ty);
                    writeln!(
                        out,
                        "{}{} = {} {} {}, {}",
                        indent, v, op_name, vec_ty, l.name, r.name
                    )
                    .ok();
                    return TypedRegister {
                        name: v.to_string(),
                        ty: l.ty.clone(),
                    };
                    return TypedRegister {
                        name: v.to_string(),
                        ty: l.ty.clone(),
                    };
                }
            }
        }
        // 2026-09-02 (fundamental-parent-membership): normalize mixed numeric
        // operands before config and fallback emission. 2026-11-19: do this
        // before deriving the result width too, so either Float operand order
        // gives a result stamp matching the actual promoted register.
        let promoted = self.adapt_mixed_float_operands(out, indent, l, r);
        let (l, r) = promoted.as_ref().map(|(l, r)| (l, r)).unwrap_or((l, r));
        // 2026-09-02 (plan fundamental-parent-membership): float-ness and
        // width derive from (protocol, metadata) — float_category_bits —
        // never type-name equality (rule 19). Float16 emits `fadd half`
        // through the same path as Float32/Float64; the old name matches
        // (`ty == Type::float()` / `Type::float64()`) are gone. Result type
        // follows the float operand (LHS-first, mirroring
        // arithmetic_result_ty's result = lhs). Non-16/32/64 float widths
        // emit the float spelling — the 64 case is split off as double
        // first. Undo: restore the name matches and the fixed ret types.
        let l_fbits = self.float_category_bits(&l.ty);
        let r_fbits = self.float_category_bits(&r.ty);
        if std::env::var("BRIEV_BINOP_DEBUG").is_ok() {
            eprintln!(
                "BINOP l.ty={:?} r.ty={:?} l_fbits={:?} r_fbits={:?}",
                l.ty, r.ty, l_fbits, r_fbits
            );
        }
        let is_float = l_fbits.is_some() || r_fbits.is_some();
        let is_double = l_fbits == Some(64) || r_fbits == Some(64);
        // 2026-07-17: Correct float type width — use "float" for Float (32-bit)
        // and "double" for Float64 (64-bit). The old code always used "double"
        // for all float operations, producing invalid IR when operands were
        // actually 32-bit float values loaded from constants or state fields.
        let int_ty = self.binop_int_type();
        let ty_str: &str = if is_double {
            "double"
        } else if is_float {
            Self::float_spelling(l_fbits.or(r_fbits).unwrap_or(32))
        } else {
            &int_ty
        };
        let mut ret_ty = if is_double {
            Type::float64()
        } else if is_float {
            if l_fbits.is_some() {
                l.ty.clone()
            } else {
                r.ty.clone()
            }
        } else if self.llvm_type(&l.ty) == self.llvm_type(&r.ty) {
            // 2026-10-25: same-width integer arithmetic keeps its declared
            // type (Int64 * Int64 is Int64). Returning flexible Int made the
            // result i64 in IR but i32 in the type map, so a following cast
            // emitted `zext i32 %i64reg`.
            l.ty.clone()
        } else {
            Type::int()
        };
        if let Some(proof) = proof {
            if let Some(reg) =
                self.try_emit_divrem_range_rewrite(out, v, kind, l, r, &ret_ty, proof, indent)
            {
                return reg;
            }
        }
        // 2026-11-28 (wasm32 width-channel completion, RC1): an integer operand
        // must be AT the op's width before any instruction names it — config
        // templates included. An argv word load is i64 by ABI even where the
        // op is `i{int_bits}` (wasm32) — `mul i32 %t8` over `%t8 = load i64`
        // was the spawn/spsc failures. Adapt each integer operand to the op
        // width via its RECORDED emitted width.
        //
        // Direction guard (measured): only a record WIDER than the op is
        // converted (trunc). Widening (i8 bool/char records at an i64 native
        // op) broke 4 native tests — the consumer declares the NARROW width
        // (icmp eq i8), so widening invents a mismatch that did not exist.
        // Unknown records stay untouched, so x86-64 (i64 records at i64 ops
        // never convert) is byte-identical.
        if !is_float && !matches!(l.ty, Type::Ptr(_)) && !matches!(r.ty, Type::Ptr(_)) {
            let lw = self.fun.value_llvm_ty.get(&l.name).cloned();
            let rw = self.fun.value_llvm_ty.get(&r.name).cloned();
            let width_of = |w: &Option<String>| -> Option<u32> {
                w.as_ref()?.strip_prefix('i')?.parse::<u32>().ok()
            };
            let (lb, rb) = (width_of(&lw), width_of(&rw));
            // The op width is the pair's common width when the records agree
            // (normalize_integer_pair has already widened the narrow side to
            // the wide side — truncating that pair to the target word was the
            // rehash contains-lane failure). Otherwise the target word.
            let op_bits = match (lb, rb) {
                (Some(a), Some(b)) => format!("i{}", a.max(b)),
                // 2026-11-28 (rbv_list_each_wasm regression): ONE wider
                // record widens the op ONLY when the operand's Briev type is
                // genuinely wider (Int64): the record then describes the
                // VALUE. An i64 record over a narrow Int type (an argv word
                // or atomic cell) is the WORD ABI, not the value's width —
                // the op stays at the target word and the value truncates
                // (spawn/spsc). Keying on the record alone produced
                // `mul i32 <i64>` regressions both directions.
                (Some(a), _)
                    if a > self.ctx.int_bits as u32
                        && self
                            .int_type_bits(&l.ty)
                            .map(|t| t > self.ctx.int_bits as u32)
                            .unwrap_or(false) =>
                {
                    format!("i{}", a)
                }
                (_, Some(b))
                    if b > self.ctx.int_bits as u32
                        && self
                            .int_type_bits(&r.ty)
                            .map(|t| t > self.ctx.int_bits as u32)
                            .unwrap_or(false) =>
                {
                    format!("i{}", b)
                }
                _ => self.binop_int_type(),
            };
            let op_num = op_bits[1..].parse::<u32>().ok();
            let wider = |w: &Option<String>, op: Option<u32>| -> bool {
                match (w, op) {
                    (Some(s), Some(op)) => s[1..].parse::<u32>().map(|b| b > op).unwrap_or(false),
                    _ => false,
                }
            };
            if wider(&lw, op_num) || wider(&rw, op_num) {
                if std::env::var("BRIEV_NARROW_DEBUG").is_ok() {
                    eprintln!(
                        "[narrow] l={} lw={:?} r={} rw={:?} op_bits={}",
                        l.name, lw, r.name, rw, op_bits
                    );
                }
                let ln = self.narrow_emitted_to_width(out, indent, &l.name, &op_bits);
                let rn = self.narrow_emitted_to_width(out, indent, &r.name, &op_bits);
                if ln != l.name || rn != r.name {
                    let mut l2 = l.clone();
                    let mut r2 = r.clone();
                    l2.name = ln;
                    r2.name = rn;
                    return self.emit_binary_op_with_proof(out, v, kind, &l2, &r2, indent, proof);
                }
            }
        }
        // 2026-07-18: Phase 0 — try config-driven dispatch first.
        // The OP_CONFIG maps (op_name, type_name, bytes) → LLVM IR template.
        // If the config has an entry, fill the template and skip hardcoded matches.
        if let Some(reg) = self.emit_binop_from_config(out, v, kind, l, r, indent, &ret_ty) {
            return reg;
        }
        match kind {
            crate::ast::BinaryOpKind::Add => {
                // 2026-08-03: `+` is string concat for String/Blob operands
                // (the `++`/Concat operation; + reads naturally and resolves
                // to the same concat binding in the typechecker).
                if self.is_string_operand(&l.ty) || self.is_string_operand(&r.ty) {
                    return self.emit_inline_concat(out, indent, &l, &r);
                }
                // 2026-07-17: Pointer-offset arithmetic: `buf + N` emits GEP.
                // When one operand is Ptr<T> and the other is Int, emit:
                //   %gep = getelementptr T, ptr %ptr, i64 %offset
                // preserving the pointer type for subsequent dereference.
                if matches!(l.ty, Type::Ptr(_)) && !is_float {
                    let ptr_ty = match &l.ty {
                        Type::Ptr(i) => *i.clone(),
                        _ => Type::int(),
                    };
                    writeln!(
                        out,
                        "{}{} = getelementptr {}, ptr {}, i64 {}",
                        indent,
                        v,
                        self.llvm_type(&ptr_ty),
                        l.name,
                        r.name
                    )
                    .ok();
                    ret_ty = l.ty.clone();
                } else if matches!(r.ty, Type::Ptr(_)) && !is_float {
                    let ptr_ty = match &r.ty {
                        Type::Ptr(i) => *i.clone(),
                        _ => Type::int(),
                    };
                    writeln!(
                        out,
                        "{}{} = getelementptr {}, ptr {}, i64 {}",
                        indent,
                        v,
                        self.llvm_type(&ptr_ty),
                        r.name,
                        l.name
                    )
                    .ok();
                    ret_ty = r.ty.clone();
                } else if is_float {
                    // SPEC §2.4: bare arithmetic under the precise default;
                    // `approx` licenses `reassoc contract` here.
                    writeln!(
                        out,
                        "{}{} = fadd{} {} {}, {}",
                        indent,
                        v,
                        self.fun.float_licence.flags(),
                        ty_str,
                        l.name,
                        r.name
                    )
                    .ok();
                } else {
                    let op_bits = self.binop_int_type();
                    writeln!(
                        out,
                        "{}{} = add {} {}, {}",
                        indent, v, op_bits, l.name, r.name
                    )
                    .ok();
                }
                TypedRegister {
                    name: v.to_string(),
                    ty: ret_ty,
                }
            }
            crate::ast::BinaryOpKind::Sub => {
                // 2026-07-14: Sub must branch on is_float — fsub i64 is invalid LLVM IR
                if is_float {
                    writeln!(
                        out,
                        "{}{} = fsub{} {} {}, {}",
                        indent,
                        v,
                        self.fun.float_licence.flags(),
                        ty_str,
                        l.name,
                        r.name
                    )
                    .ok();
                } else {
                    // 2026-07-25: Use binop_int_type() so narrowing pass controls width.
                    // Was hardcoded i64 — broke WASM i32 by emitting sub nsw i64 on i32 registers.
                    let op_bits = self.binop_int_type();
                    writeln!(
                        out,
                        "{}{} = sub {} {}, {}",
                        indent, v, op_bits, l.name, r.name
                    )
                    .ok();
                }
                TypedRegister {
                    name: v.to_string(),
                    ty: ret_ty,
                }
            }
            crate::ast::BinaryOpKind::Mul => {
                // 2026-07-14: Mul must branch on is_float — fmul i64 is invalid LLVM IR
                if is_float {
                    writeln!(
                        out,
                        "{}{} = fmul{} {} {}, {}",
                        indent,
                        v,
                        self.fun.float_licence.flags(),
                        ty_str,
                        l.name,
                        r.name
                    )
                    .ok();
                } else {
                    // 2026-07-25: Use binop_int_type() so narrowing pass controls width.
                    let op_bits = self.binop_int_type();
                    writeln!(
                        out,
                        "{}{} = mul {} {}, {}",
                        indent, v, op_bits, l.name, r.name
                    )
                    .ok();
                }
                TypedRegister {
                    name: v.to_string(),
                    ty: ret_ty,
                }
            }
            crate::ast::BinaryOpKind::Div => {
                if is_float {
                    // 2026-11-14 emitted a compare + trap here for parity with
                    // the interpreter's RuntimeError::DivisionByZero. 2026-12-13
                    // (plan float-division-ieee): IEEE defines float division by
                    // zero as ±inf / NaN, the interpreter now agrees, and the
                    // check cost 3.2x by pinning the divisor. Emit the bare fdiv.
                    writeln!(
                        out,
                        "{}  {} = fdiv{} {} {}, {}",
                        indent,
                        v,
                        self.fun.float_licence.flags(),
                        ty_str,
                        l.name,
                        r.name
                    )
                    .ok();
                } else {
                    // 2026-07-25: Use binop_int_type() so narrowing pass controls width.
                    let op_bits = self.binop_int_type();
                    // SPEC 2.4 (2026-12-23): divisor nonzero proven by the
                    // checked frontend; emit the direct instruction.
                    writeln!(
                        out,
                        "{}{} = sdiv {} {}, {}",
                        indent, v, op_bits, l.name, r.name
                    )
                    .ok();
                }
                TypedRegister {
                    name: v.to_string(),
                    ty: ret_ty,
                }
            }
            crate::ast::BinaryOpKind::Mod => {
                // 2026-07-25: Use binop_int_type() so narrowing pass controls width.
                let op_bits = self.binop_int_type();
                // SPEC 2.4 (2026-12-23): divisor nonzero proven by the checked
                // frontend; emit the direct instruction.
                writeln!(
                    out,
                    "{}{} = srem {} {}, {}",
                    indent, v, op_bits, l.name, r.name
                )
                .ok();
                TypedRegister {
                    name: v.to_string(),
                    ty: ret_ty.clone(),
                }
            }
            crate::ast::BinaryOpKind::Eq => {
                // 2026-08-01 (B1): String operands compare CONTENT, not
                // addresses. 2026-08-04 (compiler-in-Briev): fire when EITHER
                // operand is String — the typechecker guarantees both are
                // strings, but the other may have been boxed to i64
                // (adapt_to_i64 loses the String type), so inttoptr it before
                // the content compare. Matches the interpreter's content Eq.
                let is_str = self.is_string_operand(&l.ty) || self.is_string_operand(&r.ty);
                if is_str {
                    let eq = self.fun.gen_reg();
                    let lp = self.string_ptr(out, indent, l);
                    let rp = self.string_ptr(out, indent, r);
                    // 2026-10-07 (wasm32): call + icmp use the defn's actual
                    // return width (i{int_bits}: i64 native, i32 wasm32) — the
                    // hardcoded i64 mismatched `define i32 @briev_str_eq` and
                    // LLVM lowered it to a funcref-bitcast trap stub at runtime.
                    let eq_ll = self.defn_call_ret_ll("briev_str_eq");
                    writeln!(
                        out,
                        "{}{} = call {} @briev_str_eq({}ptr {}, ptr {})",
                        indent,
                        eq,
                        eq_ll,
                        if self.ctx.defn_takes_state("briev_str_eq") {
                            "ptr %state, "
                        } else {
                            ""
                        },
                        lp,
                        rp
                    )
                    .ok();
                    let icmp = self.fun.gen_reg();
                    writeln!(out, "{}{} = icmp ne {} {}, 0", indent, icmp, eq_ll, eq).ok();
                    writeln!(out, "{}{} = zext i1 {} to i8", indent, v, icmp).ok();
                    return TypedRegister {
                        name: v.to_string(),
                        ty: Type::bool_(),
                    };
                }
                let icmp = self.fun.gen_reg();
                if is_float {
                    writeln!(
                        out,
                        "{}{} = fcmp oeq {} {}, {}",
                        indent, icmp, ty_str, l.name, r.name
                    )
                    .ok();
                } else {
                    let cmp_ty = self.compare_width_for(out, l, r);
                    writeln!(
                        out,
                        "{}{} = icmp eq {} {}, {}",
                        indent, icmp, cmp_ty, l.name, r.name
                    )
                    .ok();
                }
                writeln!(out, "{}{} = zext i1 {} to i8", indent, v, icmp).ok();
                TypedRegister {
                    name: v.to_string(),
                    ty: Type::bool_(),
                }
            }
            crate::ast::BinaryOpKind::Neq => {
                // 2026-08-01 (B1): content inequality — mirrors the Eq arm.
                // 2026-08-04: either-operand + inttoptr, as in Eq.
                let is_str = self.is_string_operand(&l.ty) || self.is_string_operand(&r.ty);
                if is_str {
                    let eq = self.fun.gen_reg();
                    let lp = self.string_ptr(out, indent, l);
                    let rp = self.string_ptr(out, indent, r);
                    // 2026-10-07 (wasm32): Neq mirrors Eq — defn return width,
                    // not hardcoded i64 (see defn_call_ret_ll).
                    let eq_ll = self.defn_call_ret_ll("briev_str_eq");
                    writeln!(
                        out,
                        "{}{} = call {} @briev_str_eq({}ptr {}, ptr {})",
                        indent,
                        eq,
                        eq_ll,
                        if self.ctx.defn_takes_state("briev_str_eq") {
                            "ptr %state, "
                        } else {
                            ""
                        },
                        lp,
                        rp
                    )
                    .ok();
                    let icmp = self.fun.gen_reg();
                    writeln!(out, "{}{} = icmp eq {} {}, 0", indent, icmp, eq_ll, eq).ok();
                    writeln!(out, "{}{} = zext i1 {} to i8", indent, v, icmp).ok();
                    return TypedRegister {
                        name: v.to_string(),
                        ty: Type::bool_(),
                    };
                }
                let icmp = self.fun.gen_reg();
                if is_float {
                    writeln!(
                        out,
                        "{}{} = fcmp one {} {}, {}",
                        indent, icmp, ty_str, l.name, r.name
                    )
                    .ok();
                } else {
                    let cmp_ty = self.compare_width_for(out, l, r);
                    writeln!(
                        out,
                        "{}{} = icmp ne {} {}, {}",
                        indent, icmp, cmp_ty, l.name, r.name
                    )
                    .ok();
                }
                writeln!(out, "{}{} = zext i1 {} to i8", indent, v, icmp).ok();
                TypedRegister {
                    name: v.to_string(),
                    ty: Type::bool_(),
                }
            }
            crate::ast::BinaryOpKind::Lt => {
                let icmp = self.fun.gen_reg();
                if is_float {
                    writeln!(
                        out,
                        "{}{} = fcmp olt {} {}, {}",
                        indent, icmp, ty_str, l.name, r.name
                    )
                    .ok();
                } else {
                    let cmp_ty = self.compare_width_for(out, l, r);
                    writeln!(
                        out,
                        "{}{} = icmp slt {} {}, {}",
                        indent, icmp, cmp_ty, l.name, r.name
                    )
                    .ok();
                }
                writeln!(out, "{}{} = zext i1 {} to i8", indent, v, icmp).ok();
                TypedRegister {
                    name: v.to_string(),
                    ty: Type::bool_(),
                }
            }
            crate::ast::BinaryOpKind::Le => {
                let icmp = self.fun.gen_reg();
                if is_float {
                    writeln!(
                        out,
                        "{}{} = fcmp ole {} {}, {}",
                        indent, icmp, ty_str, l.name, r.name
                    )
                    .ok();
                } else {
                    let cmp_ty = self.compare_width_for(out, l, r);
                    writeln!(
                        out,
                        "{}{} = icmp sle {} {}, {}",
                        indent, icmp, cmp_ty, l.name, r.name
                    )
                    .ok();
                }
                writeln!(out, "{}{} = zext i1 {} to i8", indent, v, icmp).ok();
                TypedRegister {
                    name: v.to_string(),
                    ty: Type::bool_(),
                }
            }
            crate::ast::BinaryOpKind::Gt => {
                let icmp = self.fun.gen_reg();
                if is_float {
                    writeln!(
                        out,
                        "{}{} = fcmp ogt {} {}, {}",
                        indent, icmp, ty_str, l.name, r.name
                    )
                    .ok();
                } else {
                    let cmp_ty = self.compare_width_for(out, l, r);
                    writeln!(
                        out,
                        "{}{} = icmp sgt {} {}, {}",
                        indent, icmp, cmp_ty, l.name, r.name
                    )
                    .ok();
                }
                writeln!(out, "{}{} = zext i1 {} to i8", indent, v, icmp).ok();
                TypedRegister {
                    name: v.to_string(),
                    ty: Type::bool_(),
                }
            }
            crate::ast::BinaryOpKind::Ge => {
                let icmp = self.fun.gen_reg();
                if is_float {
                    writeln!(
                        out,
                        "{}{} = fcmp oge {} {}, {}",
                        indent, icmp, ty_str, l.name, r.name
                    )
                    .ok();
                } else {
                    let cmp_ty = self.compare_width_for(out, l, r);
                    writeln!(
                        out,
                        "{}{} = icmp sge {} {}, {}",
                        indent, icmp, cmp_ty, l.name, r.name
                    )
                    .ok();
                }
                writeln!(out, "{}{} = zext i1 {} to i8", indent, v, icmp).ok();
                TypedRegister {
                    name: v.to_string(),
                    ty: Type::bool_(),
                }
            }
            crate::ast::BinaryOpKind::And => {
                // 2026-10-15 (bool-width canonicalization): normalize both
                // operands to the canonical i8 Bool (invariant I1) — the old
                // arm emitted at the operand's width while labeling the
                // result `bool_()`, so a wide operand produced `and i64`
                // under a bool label and the consumer's `trunc i8` hit an
                // i64. See coerce_to_i8_bool.
                let l = self.coerce_to_i8_bool(out, indent, l);
                let r = self.coerce_to_i8_bool(out, indent, r);
                writeln!(out, "{}{} = and i8 {}, {}", indent, v, l.name, r.name).ok();
                TypedRegister {
                    name: v.to_string(),
                    ty: Type::bool_(),
                }
            }
            crate::ast::BinaryOpKind::Or => {
                // 2026-10-15 (bool-width canonicalization): same
                // normalization as And — see coerce_to_i8_bool.
                let l = self.coerce_to_i8_bool(out, indent, l);
                let r = self.coerce_to_i8_bool(out, indent, r);
                writeln!(out, "{}{} = or i8 {}, {}", indent, v, l.name, r.name).ok();
                TypedRegister {
                    name: v.to_string(),
                    ty: Type::bool_(),
                }
            }
            crate::ast::BinaryOpKind::Concat => self.emit_inline_concat(out, indent, l, r),
            crate::ast::BinaryOpKind::BitAnd
            | crate::ast::BinaryOpKind::BitOr
            | crate::ast::BinaryOpKind::BitXor => {
                // 2026-08-01 (B1): String bitwise defaults — operate on the
                // content bytes and return a NEW [len][bytes] buffer (same
                // length). When both operands are String, emit the matching
                // runtime call; otherwise fall through to the numeric path
                // below (the config templates handle Int/etc.).
                if self.is_string_operand(&l.ty) && self.is_string_operand(&r.ty) {
                    let rt = match kind {
                        crate::ast::BinaryOpKind::BitAnd => "@briev_str_band",
                        crate::ast::BinaryOpKind::BitOr => "@briev_str_bor",
                        _ => "@briev_str_bxor",
                    };
                    let res = self.fun.gen_reg();
                    writeln!(
                        out,
                        "{}{} = call ptr {}(ptr {}, ptr {})",
                        indent, res, rt, l.name, r.name
                    )
                    .ok();
                    return TypedRegister {
                        name: res,
                        ty: Type::string(),
                    };
                }
                let cmp_ty = self.llvm_type(&l.ty);
                let op = match kind {
                    crate::ast::BinaryOpKind::BitAnd => "and",
                    crate::ast::BinaryOpKind::BitOr => "or",
                    _ => "xor",
                };
                writeln!(
                    out,
                    "{}{} = {} {} {}, {}",
                    indent, v, op, cmp_ty, l.name, r.name
                )
                .ok();
                TypedRegister {
                    name: v.to_string(),
                    ty: Type::int(),
                }
            }
            _ => {
                writeln!(out, "{}{} = add i64 {}, {}", indent, v, l.name, r.name).ok();
                TypedRegister {
                    name: v.to_string(),
                    ty: Type::int(),
                }
            }
        }
    }

    /// Emit a unary operation.
    fn emit_unary_op(
        &mut self,
        out: &mut String,
        v: &str,
        kind: &crate::ast::UnaryOpKind,
        operand: &TypedRegister,
        indent: &str,
    ) -> TypedRegister {
        match kind {
            crate::ast::UnaryOpKind::Neg => {
                // 2026-07-14: Neg must use fsub for float operands — sub i64 is invalid for doubles
                let is_float = operand.ty == Type::float() || operand.ty == Type::float64();
                if is_float {
                    let fty = if operand.ty == Type::float64() {
                        "double"
                    } else {
                        "float"
                    };
                    writeln!(out, "{}{} = fsub {} -0.0, {}", indent, v, fty, operand.name).ok();
                } else {
                    let ity = self.llvm_type(&operand.ty);
                    writeln!(out, "{}{} = sub {} 0, {}", indent, v, ity, operand.name).ok();
                }
                TypedRegister {
                    name: v.to_string(),
                    ty: operand.ty.clone(),
                }
            }
            crate::ast::UnaryOpKind::Not => {
                // 2026-10-15 (bool-width canonicalization): normalize the
                // operand to the canonical i8 Bool and label the result
                // `bool_()` unconditionally — the old arm propagated the
                // operand's label (`operand.ty.clone()`), the mirror of the
                // And/Or label/width desync. See coerce_to_i8_bool.
                let operand = self.coerce_to_i8_bool(out, indent, &operand);
                writeln!(out, "{}{} = xor i8 {}, 1", indent, v, operand.name).ok();
                TypedRegister {
                    name: v.to_string(),
                    ty: Type::bool_(),
                }
            }
            crate::ast::UnaryOpKind::BitNot => {
                // 2026-08-01 (B1): String unary bitwise default — complement
                // each content byte and return a NEW [len][bytes] buffer (same
                // length). Numeric operands keep the i64 xor path below.
                if self.is_string_operand(&operand.ty) {
                    let res = self.fun.gen_reg();
                    writeln!(
                        out,
                        "{}{} = call ptr @briev_str_bnot(ptr {})",
                        indent, res, operand.name
                    )
                    .ok();
                    return TypedRegister {
                        name: res,
                        ty: Type::string(),
                    };
                }
                writeln!(out, "{}{} = xor i64 {}, -1", indent, v, operand.name).ok();
                TypedRegister {
                    name: v.to_string(),
                    ty: operand.ty.clone(),
                }
            }
        }
    }

    /// Emit a statement (delegates to emit_stmt module).
    pub(crate) fn emit_statement(
        &mut self,
        out: &mut String,
        stmt: &Statement,
        indent: &str,
    ) -> TypedRegister {
        crate::backend::llvm::emit_stmt::emit_statement(self, out, stmt, indent)
    }

    /// Get a local variable's register name from FunctionContext.
    /// 2026-07-18: Resolve a struct field name to its numeric index (for extractvalue).
    fn resolve_field_index(&self, ty: &Type, field: &str) -> usize {
        let universe = match self.ctx.type_universe.as_ref() {
            Some(u) => u,
            None => return self.ctx.field_index_map.get(field).copied().unwrap_or(0),
        };
        let key = match ty.universe_key() {
            Some(k) => k,
            None => return self.ctx.field_index_map.get(field).copied().unwrap_or(0),
        };
        let rt = match universe.get(key) {
            Some(r) => r,
            None => return self.ctx.field_index_map.get(field).copied().unwrap_or(0),
        };
        for (i, (f, _)) in rt.fields.iter().enumerate() {
            if f == field {
                return i;
            }
        }
        self.ctx.field_index_map.get(field).copied().unwrap_or(0)
    }

    /// 2026-07-25: Resolve struct field type.
    fn resolve_field_type(&self, ty: &Type, field: &str) -> Option<Type> {
        let universe = self.ctx.type_universe.as_ref()?;
        let key = ty.universe_key()?;
        let rt = universe.get(key)?;
        for (f, ft) in &rt.fields {
            if f == field {
                // 2026-08-07 (Phase 7): an Applied generic obj's member keeps
                // RAW const dims (`data: T[Rows][Cols]` → `Named("Rows", 0)`).
                // Substitute the concrete instance args (the same map
                // ensure_mono uses for struct_types) so the member's dims
                // resolve (`Rows` → Number(3) → Anonymous(3)).
                if let Type::Applied(base, args) = ty {
                    let params = self
                        .ctx
                        .obj_type_params
                        .get(base)
                        .cloned()
                        .unwrap_or_default();
                    let subst: std::collections::HashMap<String, Type> =
                        params.into_iter().zip(args.iter().cloned()).collect();
                    return Some(crate::typechecker::substitute_type(ft, &subst));
                }
                return Some(ft.clone());
            }
        }
        None
    }

    pub(crate) fn get_local(&self, name: &str) -> Option<String> {
        self.fun.let_bindings.get(name).cloned()
    }

    /// Get a local variable's type from FunctionContext.
    fn get_local_type(&self, name: &str) -> Type {
        self.fun
            .let_binding_types
            .get(name)
            .cloned()
            .unwrap_or(Type::int())
    }

    fn emit_intrinsic_call_dispatch(
        &mut self,
        out: &mut String,
        v: &str,
        name: &str,
        args: &[Expr],
        site: crate::backend::llvm::intrinsics::IntrinsicSite,
        indent: &str,
    ) -> TypedRegister {
        emit_intrinsic_call(self, out, v, name, args, site, indent)
    }

    /// 2026-07-14: Emit bit-shift/mask for layout field access (value.#fieldname).
    /// Reads offset and width from ResolvedType properties attached by the normalizer.
    pub(crate) fn emit_layout_field_read(
        &mut self,
        out: &mut String,
        v: &str,
        obj_reg: &TypedRegister,
        field: &str,
        indent: &str,
    ) -> TypedRegister {
        let field_name = &field[1..];
        let offset_key = format!("field.{}.offset", field_name);
        let width_key = format!("field.{}.width", field_name);
        let (offset, width) = self
            .ctx
            .type_universe
            .as_ref()
            .and_then(|u| crate::type_universe::resolve_type(u, &obj_reg.ty))
            .map(|rt| {
                let off = rt
                    .properties
                    .get(&offset_key)
                    .and_then(|pv| {
                        if let PropertyValue::Int(n) = pv {
                            Some(*n as u64)
                        } else {
                            None
                        }
                    })
                    .unwrap_or(0);
                let wid = rt
                    .properties
                    .get(&width_key)
                    .and_then(|pv| {
                        if let PropertyValue::Int(n) = pv {
                            Some(*n as u64)
                        } else {
                            None
                        }
                    })
                    .unwrap_or(64);
                (off, wid)
            })
            .unwrap_or((0, 64));

        if offset == 0 && width == 64 {
            return TypedRegister {
                name: obj_reg.name.clone(),
                ty: Type::int(),
            };
        }
        let shifted = self.fun.gen_reg();
        writeln!(
            out,
            "{}{} = lshr {} {}, {}",
            indent,
            shifted,
            self.llvm_type(&obj_reg.ty),
            obj_reg.name,
            offset
        )
        .ok();
        if width < 64 {
            let mask = (1u128 << width).wrapping_sub(1);
            writeln!(
                out,
                "{}{} = and {} {}, {}",
                indent,
                v,
                self.llvm_type(&obj_reg.ty),
                shifted,
                mask
            )
            .ok();
            return TypedRegister {
                name: v.to_string(),
                ty: Type::int(),
            };
        }
        TypedRegister {
            name: shifted,
            ty: Type::int(),
        }
    }

    // ── Casting Graph Path Emission ──────────────────────────────────

    /// 2026-11-29 (#153): a cast gives a decimal literal its precision before
    /// first rounding. Named values still go through the normal widening lane.
    /// Retire when contextual literal typing reaches both expression emitters.
    fn emit_explicit_float_literal(
        &mut self,
        out: &mut String,
        literal: f64,
        target: &Type,
        indent: &str,
    ) -> Option<TypedRegister> {
        let width = self.llvm_type(target);
        if !matches!(width.as_str(), "float" | "double") {
            return None;
        }
        let reg = self.fun.gen_reg();
        let mut emitted = self.emit_float_literal_at(out, &reg, literal, &width, indent);
        emitted.ty = target.clone();
        Some(emitted)
    }

    /// One dispatch for both views. Only a literal or its direct negation
    /// inherits the cast width. Never push it into an arithmetic operand.
    fn emit_numeric_literal_cast(
        &mut self,
        out: &mut String,
        expr: ExprView<'_>,
        target: &Type,
        indent: &str,
    ) -> Option<TypedRegister> {
        use crate::ast::UnaryOpKind::Neg;
        use crate::hir::expr::{HirExpr, HirExprKind, HirLiteral};
        let (leaf, negative) = match expr {
            ExprView::Ast(Expr::UnaryOp(Neg, inner)) => (ExprView::Ast(inner), true),
            ExprView::Hir(HirExpr {
                kind: HirExprKind::Unary { op: Neg, inner },
                ..
            }) => (ExprView::Hir(inner), true),
            _ => (expr, false),
        };
        match leaf {
            ExprView::Ast(Expr::Decimal(n))
            | ExprView::Hir(HirExpr {
                kind: HirExprKind::Literal(HirLiteral::Int(n)),
                ..
            }) => {
                let value = if negative { n.checked_neg()? } else { *n };
                self.emit_explicit_int_literal(out, value, target, indent)
            }
            ExprView::Ast(Expr::Float(f))
            | ExprView::Hir(HirExpr {
                kind: HirExprKind::Literal(HirLiteral::Float(f)),
                ..
            }) => {
                let value = if negative { -*f } else { *f };
                self.emit_explicit_float_literal(out, value, target, indent)
            }
            _ => None,
        }
    }

    fn check_integer_literal(
        &mut self,
        literal: crate::typechecker::DecimalValue,
        width: u32,
        unsigned: bool,
    ) {
        let domain = width.min(crate::typechecker::DecimalValue::BITS) as usize;
        if !crate::typechecker::value_fits_width(literal, domain, unsigned) {
            let sign = if unsigned { "unsigned" } else { "signed" };
            self.errors.push(format!(
                "Integer literal {literal} does not fit the {sign} {width}-bit target. Choose a wider integer type or a value in range."
            ));
        }
    }

    /// 2026-12-21: a direct integer literal must reach its chosen width before
    /// LLVM can truncate it to the native word. Retire when contextual literal
    /// typing reaches both emitters. Never bypass a protocol conversion.
    fn emit_explicit_int_literal(
        &mut self,
        out: &mut String,
        literal: crate::typechecker::DecimalValue,
        target: &Type,
        indent: &str,
    ) -> Option<TypedRegister> {
        let llvm_ty = self.llvm_type(target);
        let width = super::int_width(&llvm_ty)?;
        let graph = self.ctx.casting_graph.as_ref()?;
        let universe = self.ctx.type_universe.as_ref()?;
        let source = graph.type_to_protocol(universe, &Type::int());
        let dest = graph.type_to_protocol(universe, target);
        // A width refinement can be a named variant with no graph lane.
        // Match emit_cast_path's raw width fallback only within this family.
        let unsigned = target
            .universe_key()
            .and_then(|key| universe.get(key))
            .is_some_and(|ty| ty.properties.contains_key("Cast.UInt"));
        if source.0 != dest.0 && !unsigned {
            return None;
        }
        let path = graph.find_path(&source.0, &source.1, &dest.0, &dest.1);
        if path.as_deref().is_some_and(|steps| {
            steps
                .iter()
                .any(|step| !matches!(step.lane, crate::casting::graph::LaneKind::Bitcast))
        }) {
            return None;
        }
        self.check_integer_literal(literal, width, unsigned);
        if crate::typechecker::value_fits_width(literal, self.ctx.int_bits as usize, false) {
            return None;
        }
        let reg = self.fun.gen_reg();
        writeln!(out, "{}{} = add {} 0, {}", indent, reg, llvm_ty, literal).ok();
        Some(TypedRegister {
            name: reg,
            ty: target.clone(),
        })
    }

    /// 2026-11-22 (issue #153): prime the literal width for a DIRECT float
    /// literal that a declared float type will hold. Only a literal leaf
    /// consumes it (read-and-clear), so a compound expression can never
    /// inherit a stale width from an enclosing annotation.
    pub(crate) fn prime_float_literal_width(&mut self, declared: Option<&Type>, value: &Expr) {
        let is_float_literal = match value {
            Expr::Float(_) => true,
            Expr::UnaryOp(crate::ast::UnaryOpKind::Neg, inner) => {
                matches!(inner.as_ref(), Expr::Float(_))
            }
            _ => false,
        };
        if !is_float_literal {
            return;
        }
        let Some(ty) = declared else {
            return;
        };
        let ll = self.llvm_type(ty);
        if super::fp_width(&ll).is_some() {
            self.fun.pending_float_width = Some(ll);
        }
    }

    /// 2026-11-22 (issue #153): emit a float LITERAL at a declared width.
    ///
    /// A Briev float literal is a decimal VALUE; encoding it through
    /// binary32 first destroys mantissa bits that no later widening can
    /// recover (`0.1` became `0.100000001490116`, so `0.1 * 1e10` printed
    /// 1000000014 instead of 1000000000). When the destination width is
    /// known at the emission site — a let annotation, a declared return —
    /// the literal must be encoded there in ONE step. `float_to_llvm_str`
    /// is the width-aware encoder (i32/float or i64/double); `fp_width`
    /// decides whether the requested width is a float at all.
    pub(crate) fn emit_float_literal_at(
        &mut self,
        out: &mut String,
        reg: &str,
        f: f64,
        width_ll: &str,
        indent: &str,
    ) -> TypedRegister {
        match width_ll {
            "double" => {
                writeln!(
                    out,
                    "{}{} = bitcast i64 {} to double",
                    indent,
                    reg,
                    super::float64_to_llvm_hex(f)
                )
                .ok();
                TypedRegister {
                    name: reg.to_string(),
                    ty: Type::float64(),
                }
            }
            "float" => {
                writeln!(
                    out,
                    "{}{} = bitcast i32 {} to float",
                    indent,
                    reg,
                    super::float_to_llvm_hex(f)
                )
                .ok();
                TypedRegister {
                    name: reg.to_string(),
                    ty: Type::float(),
                }
            }
            _ => {
                // half/bfloat/x86_fp80/fp128 have no literal encoder here —
                // fall back to the binary32 default and let the width lane
                // at the consumer adapt (the previous behaviour).
                writeln!(
                    out,
                    "{}{} = bitcast i32 {} to float",
                    indent,
                    reg,
                    super::float_to_llvm_hex(f)
                )
                .ok();
                TypedRegister {
                    name: reg.to_string(),
                    ty: Type::float(),
                }
            }
        }
    }

    /// Try to resolve a cast through the casting graph protocol path.
    /// Returns None if no path exists (caller falls back to LLVM coercion).
    pub(super) fn emit_cast_path(
        &mut self,
        out: &mut String,
        v: &str,
        src: &TypedRegister,
        target: &Type,
        indent: &str,
    ) -> Option<TypedRegister> {
        // 2026-08-13 (pack): `x as Bits<N>` is a width assertion — the
        // casting graph treats Int ↔ Bits as a same-lane identity (no trunc),
        // leaving `16 as Bits<4>` holding 16 in an i64 register. Truncate the
        // integer source to exactly N bits here, before the graph. A source
        // that is already i{N} (a packed field read) is an identity.
        // 2026-11-03: widening must zero-extend and pointer inputs need
        // ptrtoint; relabelling a ptr as Bits produces invalid SSA. Retire
        // this path when width assertions are lowered by the casting graph.
        if let Some(n) = crate::type_universe::bits_width(target) {
            // 2026-09-11 (Phase A4): Bits(0) — the flexible `Bit`/`Bits` — is
            // the CONTENT-VIEW cast target (the old `#Bit` category): it routes
            // through the casting graph below (String→Bit = ptrtoint via the
            // Data root). Only a CONCRETE width is a width assertion.
            if n > 0 {
                let src_ll = self.llvm_type(&src.ty);
                let tgt = format!("i{}", n);
                if src_ll == "ptr" {
                    let reg = self.fun.gen_reg();
                    writeln!(
                        out,
                        "{}{} = ptrtoint ptr {} to {}",
                        indent, reg, src.name, tgt
                    )
                    .ok();
                    return Some(TypedRegister {
                        name: reg,
                        ty: target.clone(),
                    });
                }
                if src_ll != tgt && src_ll.starts_with('i') {
                    let reg = self.fun.gen_reg();
                    let width = src_ll[1..].parse::<u64>().ok()?;
                    let op = if width < n { "zext" } else { "trunc" };
                    writeln!(
                        out,
                        "{}{} = {} {} {} to {}",
                        indent, reg, op, src_ll, src.name, tgt
                    )
                    .ok();
                    return Some(TypedRegister {
                        name: reg,
                        ty: target.clone(),
                    });
                }
                if src_ll == tgt {
                    return Some(TypedRegister {
                        name: src.name.clone(),
                        ty: target.clone(),
                    });
                }
            }
        }
        let graph = self.ctx.casting_graph.as_ref()?;
        let universe = self.ctx.type_universe.as_ref()?;
        let path = graph.find_typed_path(universe, &src.ty, target);

        match &path {
            Some(p) => self.emit_cast_steps(out, v, src, target, indent, p),
            None => None,
        }
    }

    /// Emit LLVM IR for a sequence of cast steps returned by the graph.
    fn emit_cast_steps(
        &mut self,
        out: &mut String,
        v: &str,
        src: &TypedRegister,
        target: &Type,
        indent: &str,
        path: &[crate::casting::graph::CastStep],
    ) -> Option<TypedRegister> {
        let target_ll = self.llvm_type(target);

        // Identity (same protocol) — return source with target type
        if path.is_empty() {
            let src_ll = self.llvm_type(&src.ty);
            let target_ll = self.llvm_type(target);
            // 2026-08-03: a Float width change (float → double / double →
            // float) has no graph lane — it is not a representation change,
            // just a precision change, so emit fpext/fptrunc. This fixes
            // `2.0 as Float64` / `x as CDouble` emitting a bitcast+sitofp mess.
            // 2026-11-17 (BUGS.md f16 store): decided by WIDTH, not by name.
            // The name list covered float/double only, so `half` fell through
            // to the identity return and `1.0 as Float16` left a float in a
            // half slot (invalid IR). fp_cast_op is the same rule everywhere.
            if let Some(op) = super::fp_cast_op(&src_ll, &target_ll) {
                let reg = self.fun.gen_reg();
                writeln!(
                    out,
                    "{}{} = {} {} {} to {}",
                    indent, reg, op, src_ll, src.name, target_ll
                )
                .ok();
                return Some(TypedRegister {
                    name: reg,
                    ty: target.clone(),
                });
            }
            // 2026-10-25: a same-protocol integer width change (Int → Int64)
            // has an empty graph path but different LLVM widths. Returning the
            // source register made `1000000000 as Int64` stay i32 and broke
            // wasm `mul i64`. Widen according to the source, narrow by truncation.
            if src_ll.starts_with('i') && target_ll.starts_with('i') && src_ll != target_ll {
                let src_bits = src_ll[1..].parse::<u32>().ok();
                let dst_bits = target_ll[1..].parse::<u32>().ok();
                if let (Some(src_bits), Some(dst_bits)) = (src_bits, dst_bits) {
                    let reg = self.fun.gen_reg();
                    let op = self.integer_cast_opcode(&src.ty, src_bits, dst_bits);
                    writeln!(
                        out,
                        "{}{} = {} {} {} to {}",
                        indent, reg, op, src_ll, src.name, target_ll
                    )
                    .ok();
                    return Some(TypedRegister {
                        name: reg,
                        ty: target.clone(),
                    });
                }
            }
            return Some(TypedRegister {
                name: src.name.clone(),
                ty: target.clone(),
            });
        }

        // 2026-07-30: Ptr values use integer handles internally even though
        // llvm_type(Ptr) returns "ptr". 2026-11-14 (#96): Malloc# handles
        // are target-width, including i32 on wasm; do not ptrtoint an integer.
        if matches!(src.ty, Type::Ptr(_)) && target_ll.starts_with('i') {
            if let Some(first) = path.first() {
                use crate::casting::graph::LaneKind;
                if matches!(first.lane, LaneKind::Bitcast | LaneKind::PtrToInt) {
                    let have = self
                        .fun
                        .value_llvm_ty
                        .get(&src.name)
                        .cloned()
                        .unwrap_or_else(|| self.ptr_int_ty());
                    if have == target_ll {
                        return Some(TypedRegister {
                            name: src.name.clone(),
                            ty: target.clone(),
                        });
                    }
                    if let (Some(have), Some(want)) = (
                        have.strip_prefix('i').and_then(|n| n.parse::<u32>().ok()),
                        target_ll
                            .strip_prefix('i')
                            .and_then(|n| n.parse::<u32>().ok()),
                    ) {
                        let op = if have < want { "zext" } else { "trunc" };
                        writeln!(
                            out,
                            "{indent}{v} = {op} i{have} {} to {target_ll}",
                            src.name
                        )
                        .ok();
                        self.fun
                            .value_llvm_ty
                            .insert(v.to_string(), target_ll.clone());
                        return Some(TypedRegister {
                            name: v.to_string(),
                            ty: target.clone(),
                        });
                    }
                }
            }
        }

        // 2026-07-30: i64 → ptr: skip bitcast; Deref/store handlers already
        // emit the inttoptr at consumption time. Just return the register with
        // the correct Ptr type — the value is i64 but the type system says Ptr.
        let src_ll = self.llvm_type(&src.ty);
        if matches!(target, Type::Ptr(_)) && src_ll == "i64" {
            self.fun
                .value_llvm_ty
                .insert(src.name.clone(), "i64".to_string());
            return Some(TypedRegister {
                name: src.name.clone(),
                ty: target.clone(),
            });
        }

        let mut cur = src.name.clone();
        let mut cur_ll = self
            .fun
            .value_llvm_ty
            .get(&src.name)
            .filter(|w| w.starts_with('i') || w.as_str() == "ptr")
            .cloned()
            .unwrap_or_else(|| self.llvm_type(&src.ty));
        // 2026-11-28 (RC1): the loop variable cur tracks the register whose
        // width each step names. When a record exists (an arena-phi handle
        // copied as i64 under an Int stamp), cur_ll must start there —
        // `inttoptr i32 <i64>` was the arena_free_cast cast-step failure.
        // Harvest first so the copy is visible, but no further harvest inside
        // the loop: the in-loop harvest desynced the channel mid-cast
        // (measured 18-failure regression, reverted).
        let total = path.len();

        for (i, step) in path.iter().enumerate() {
            let is_last = i == total - 1;
            let dst = if is_last {
                v.to_string()
            } else {
                self.fun.gen_reg()
            };
            let dst_ll = if is_last {
                target_ll.clone()
            } else {
                // 2026-08-28: the intermediate node's LLVM type derives from
                // the STEP's destination category — reusing the SOURCE type
                // made multi-step chains (CStr → Data → Int) type-track
                // garbage (`ptrtoint ptr %t4` on an i64 register).
                match step.dst_category.as_str() {
                    "String" | "Blob" => "ptr".to_string(),
                    "Bool" => "i8".to_string(),
                    "Char" => "i32".to_string(),
                    "Float" => "float".to_string(),
                    // Int / UInt / Data / Bit — the i64 handle domain
                    // (2026-10-06: stays i64 even on wasm32 — i64 values are
                    // legal there; only pointer↔int RE-MATERIALIZATION narrows
                    // to the pointer width, in Load#/Store#).
                    _ => "i64".to_string(),
                }
            };

            // 2026-11-12: record the ACTUAL register width this step produces.
            // Cast lanes stamp Briev target types on values whose LLVM width
            // differs (e.g. i64 handles stamped Ptr); width adapters must not
            // guess from the stamped type.
            self.fun.record_value_width(dst.clone(), dst_ll.clone());
            match &step.lane {
                crate::casting::graph::LaneKind::Bitcast
                    if (cur_ll.as_str(), dst_ll.as_str()) == ("double", "i64") =>
                {
                    // 2026-11-19: the 64-bit Float→Data representation door
                    // is equal-width, like its inverse below. The old guard
                    // compared LLVM spellings and panicked on this valid cast.
                    // Retire when one lowerer covers equal-width scalar kinds.
                    writeln!(out, "{}{} = bitcast double {} to i64", indent, dst, cur).ok();
                }
                crate::casting::graph::LaneKind::Bitcast => {
                    // 2026-08-13 (pack): LLVM `bitcast` requires equal-width
                    // operands. A Bit lane between integer widths of different
                    // size (`Bits<12> as Int`) is a zext/trunc, not a bitcast —
                    // sub-byte packed field reads surface i12 registers.
                    // 2026-08-28 (boundary handle invariant): a Bitcast lane
                    // between a pointer and an integer width is ptrtoint/
                    // inttoptr — the Data↔Int repr lane crosses ptr-typed
                    // variant registers (`bitcast ptr to i64` is invalid IR).
                    if cur_ll == "ptr" && dst_ll.starts_with('i') {
                        writeln!(
                            out,
                            "{}{} = ptrtoint ptr {} to {}",
                            indent, dst, cur, dst_ll
                        )
                        .ok();
                    } else if cur_ll.starts_with('i') && dst_ll == "ptr" {
                        writeln!(
                            out,
                            "{}{} = inttoptr {} {} to ptr",
                            indent, dst, cur_ll, cur
                        )
                        .ok();
                    } else if cur_ll == "float" && dst_ll.starts_with('i') {
                        // 2026-09-09 (parity spike): a `float` (32-bit) cannot
                        // bitcast straight to an i64 — LLVM requires
                        // same-width bitcast first (`float → Data → Int` raw
                        // bit-pattern read). float → i32, then zext to i64.
                        let dw = dst_ll[1..].parse::<u64>().unwrap_or(64);
                        if dw == 32 {
                            writeln!(out, "{}{} = bitcast float {} to i32", indent, dst, cur).ok();
                        } else {
                            let w32 = format!("%{}.f32w", dst.trim_start_matches('%'));
                            writeln!(out, "{}{} = bitcast float {} to i32", indent, w32, cur).ok();
                            writeln!(out, "{}{} = zext i32 {} to {}", indent, dst, w32, dst_ll)
                                .ok();
                        }
                    } else if cur_ll != dst_ll && cur_ll.starts_with('i') && dst_ll.starts_with('i')
                    {
                        let (cw, dw) = (
                            cur_ll[1..].parse::<u64>().unwrap_or(64),
                            dst_ll[1..].parse::<u64>().unwrap_or(64),
                        );
                        if cw < dw {
                            writeln!(
                                out,
                                "{}{} = zext {} {} to {}",
                                indent, dst, cur_ll, cur, dst_ll
                            )
                            .ok();
                        } else {
                            writeln!(
                                out,
                                "{}{} = trunc {} {} to {}",
                                indent, dst, cur_ll, cur, dst_ll
                            )
                            .ok();
                        }
                    } else if cur_ll.starts_with('i') && dst_ll == "float" {
                        // 2026-11-17 (BUGS 2026-11-15, Data→Float width
                        // mismatch): the Bitcast lane is a REINTERPRETATION, so
                        // `i64 → float` is the exact inverse of the existing
                        // float → Data → Int lane above — narrow to the 32-bit
                        // pattern, then bitcast. Without this the final `else`
                        // emitted `bitcast i64 ... to float`, which LLVM
                        // rejects (a bitcast may not change width).
                        let cw = cur_ll[1..].parse::<u64>().unwrap_or(64);
                        let w32 = if cw == 32 {
                            cur.clone()
                        } else {
                            let r = self.fun.gen_reg();
                            writeln!(out, "{}{} = trunc {} {} to i32", indent, r, cur_ll, cur).ok();
                            r
                        };
                        writeln!(out, "{}{} = bitcast i32 {} to float", indent, dst, w32).ok();
                    } else if cur_ll.starts_with('i') && dst_ll == "double" {
                        // Same reinterpretation one width up: the pattern must
                        // reach i64 before the bitcast.
                        let cw = cur_ll[1..].parse::<u64>().unwrap_or(64);
                        let w64 = if cw == 64 {
                            cur.clone()
                        } else {
                            let r = self.fun.gen_reg();
                            writeln!(out, "{}{} = zext {} {} to i64", indent, r, cur_ll, cur).ok();
                            r
                        };
                        writeln!(out, "{}{} = bitcast i64 {} to double", indent, dst, w64).ok();
                    } else {
                        // Every cross-kind and cross-width route is handled
                        // above, so the catch-all is, by the lane's own
                        // contract (`LaneKind::Bitcast`: "same-width
                        // reinterpretation"), same-width only. Assert it: an
                        // unequal-width bitcast is invalid IR, and emitting it
                        // made the failure visible only as an LLVM verifier
                        // dump after `opt` (BUGS.md 2026-11-15).
                        debug_assert_eq!(
                            cur_ll, dst_ll,
                            "Bitcast lane must be same-width: {cur_ll} → {dst_ll}"
                        );
                        writeln!(
                            out,
                            "{}{} = bitcast {} {} to {}",
                            indent, dst, cur_ll, cur, dst_ll
                        )
                        .ok();
                    }
                }
                crate::casting::graph::LaneKind::IntToFloat => {
                    // 2026-07-31: The destination type is dst_ll (float for a
                    // Float target, double for Float64/Double) — the old
                    // hardcoded `to double` broke `as Float` casts (telemetry
                    // stream): a double register fed a fadd float.
                    writeln!(
                        out,
                        "{}{} = sitofp {} {} to {}",
                        indent, dst, cur_ll, cur, dst_ll
                    )
                    .ok();
                }
                crate::casting::graph::LaneKind::FloatToInt => {
                    // 2026-11-28 (RC2): the Int destination's width is the
                    // SOURCE type's resolved spelling (`i32` on wasm32), not a
                    // hardcoded i64 — `fptosi double → i64` followed by the
                    // target-word consumer produced `zext i32 <i64>`
                    // (float64_precision, literal_float_coercion). On x86-64
                    // cur_ll is i64 already, so the emission is unchanged.
                    let int_dst = if cur_ll.starts_with('i') {
                        cur_ll.clone()
                    } else {
                        format!("i{}", self.ctx.int_bits)
                    };
                    writeln!(
                        out,
                        "{}{} = fptosi {} {} to {}",
                        indent, dst, cur_ll, cur, int_dst
                    )
                    .ok();
                    self.fun.record_value_width(&dst, &int_dst);
                }
                crate::casting::graph::LaneKind::ExtCall(fn_name) => {
                    // 2026-08-01: the ExtCall's return type must match the
                    // lane's destination LLVM type — `Int → String` emits
                    // `call ptr @int_to_str(...)` (a String IS a ptr), while
                    // `String → Int` emits `call i64 @str_to_int(...)`. The
                    // old hardcoded `i64` made int_to_str return an i64 that
                    // the String target then ptrtoint'd (a type mismatch).
                    // 2026-08-13: a native Char source (i32, from a boxed Char
                    // param unboxed at read) must be widened to the boxed i64
                    // the runtime helpers expect (`char_to_str(int64_t)`).
                    // A registered Briev defn already uses the target ABI
                    // (Char → i32 on wasm32); only a C-runtime helper needs
                    // the legacy i64 char widening.
                    let c_char = cur_ll == "i32"
                        && self.is_protocol_member(&src.ty, "Char")
                        && !self.ctx.defn_params.contains_key(&fn_name.to_string());
                    // 2026-11-28 (RC1): the arg's spelling is its RECORD when
                    // one exists — a typed-Int register carrying an i64 await
                    // result (briev_await_impl returns i64 by ABI) spelled
                    // `i32` from llvm_type and the later callee-ABI adaptation
                    // zext'd the i64 register as i32 (spawn_await_segments).
                    self.harvest_emitted_widths(out);
                    let cur_ll_effective = self
                        .fun
                        .value_llvm_ty
                        .get(&cur)
                        .filter(|w| w.starts_with('i'))
                        .cloned()
                        .unwrap_or_else(|| cur_ll.clone());
                    let cur_ll_ref: &str = &cur_ll_effective;
                    let c_char = c_char && cur_ll_ref == "i32";
                    let (arg_ll, arg) = if c_char {
                        let w = self.fun.gen_reg();
                        writeln!(out, "{}{} = zext i32 {} to i64", indent, w, cur).ok();
                        ("i64".to_string(), w)
                    } else {
                        (cur_ll_effective.clone(), cur.clone())
                    };
                    // 2026-09-09 (Family A, briev-native runtime): when the
                    // lane symbol is a pure-Briev defn, the call must pass the
                    // enclosing function's %state — every STATE-TAKING
                    // definition is emitted with the state pointer
                    // (emit_definition, needs_state) and Briev-level calls
                    // pass it. 2026-09-23 (stateless-defn mechanism): pure
                    // helpers (cstr doors) are emitted WITHOUT state and must
                    // be called without it — gate on defn_takes_state, not
                    // mere defn_params membership.
                    let fname: &str = fn_name;
                    // 2026-11-22 (wave-10, issue #154): the argument must
                    // match the CALLEE'S declared parameter width, not the
                    // caller's register width. `x::Length`-era floats: a
                    // Float64 value cast to String flowed here as `double`,
                    // but float_to_str's Briev definition declares `Float`
                    // (float) — the callee read the f64 bits' low half as an
                    // f32 and printed garbage. When a Briev-defined callee
                    // declares a FLOAT parameter and the incoming register is
                    // a different float width, adapt with fpext/fptrunc.
                    let arg_ll_final;
                    let arg_final;
                    if self.ctx.defn_params.contains_key(fname) {
                        let int_bits = self.ctx.int_bits;
                        let param_ll = self
                            .ctx
                            .defn_params
                            .get(fname)
                            .and_then(|ps| ps.first())
                            .and_then(|t| {
                                let graph = self.ctx.casting_graph.as_ref()?;
                                let universe = self.ctx.type_universe.as_ref()?;
                                // 2026-11-29: resolve the callee's parameter at
                                // the TARGET's int width, not a hardcoded 64.
                                // The defn is emitted at the target width
                                // (`int_to_str(i32)` on wasm32); resolving `Int`
                                // at 64 made the RC2 integer adaptation zext the
                                // i32 index to i64 and call `int_to_str(i64)` —
                                // a call-signature mismatch that traps at run
                                // time (`collection_snapshot`). On x86-64
                                // int_bits == 64, so the emission is unchanged.
                                Some(graph.resolve_llvm_type(universe, t, int_bits))
                            })
                            .unwrap_or_else(|| arg_ll.clone());
                        if param_ll != arg_ll {
                            // Width delta between two FLOATING types ->
                            // fpext/fptrunc; equal float width, different
                            // type (half <-> bfloat) -> fpcast; anything else
                            // (integer callers, unknown resolution) passes
                            // through unchanged — the callee's own ABI lane
                            // handles it as before.
                            let op = super::fp_cast_op(&arg_ll, &param_ll).or_else(|| {
                                let src_w = super::fp_width(&arg_ll);
                                if src_w.is_some() && src_w == super::fp_width(&param_ll) {
                                    Some("fpcast")
                                } else {
                                    None
                                }
                            });
                            if let Some(op) = op {
                                let w = self.fun.gen_reg();
                                writeln!(
                                    out,
                                    "{}{} = {} {} {} to {}",
                                    indent, w, op, arg_ll, arg, param_ll
                                )
                                .ok();
                                arg_ll_final = param_ll;
                                arg_final = w;
                            } else if param_ll.starts_with('i')
                                && arg_ll.starts_with('i')
                                && param_ll != arg_ll
                            {
                                // 2026-11-28 (RC2): the same callee-ABI rule for
                                // INTEGER widths. `fptosi double → i64` fed
                                // int_to_str's i32 param on wasm32 (the
                                // float64_precision failure): fp_cast_op only
                                // handles float deltas, so an i64 record slid
                                // through and the call named i32 over an i64
                                // register. convert_int_width also records the
                                // result, so the record moves with the value.
                                let w = self.fun.gen_reg();
                                let op = {
                                    let bits =
                                        |s: &str| -> u32 { s[1..].parse::<u32>().unwrap_or(64) };
                                    if bits(&arg_ll) < bits(&param_ll) {
                                        "zext"
                                    } else {
                                        "trunc"
                                    }
                                };
                                writeln!(
                                    out,
                                    "{}{} = {} {} {} to {}",
                                    indent, w, op, arg_ll, arg, param_ll
                                )
                                .ok();
                                self.fun.record_value_width(&w, &param_ll);
                                arg_ll_final = param_ll;
                                arg_final = w;
                            } else {
                                arg_ll_final = arg_ll.clone();
                                arg_final = arg.clone();
                            }
                        } else {
                            arg_ll_final = arg_ll.clone();
                            arg_final = arg.clone();
                        }
                    } else {
                        arg_ll_final = arg_ll.clone();
                        arg_final = arg.clone();
                    }
                    let arg_ll = arg_ll_final;
                    let arg = arg_final;
                    let st = if self.ctx.defn_takes_state(fname) {
                        "ptr %state, "
                    } else {
                        ""
                    };
                    let pl = if self.plain_context_active() && self.ctx.defn_takes_plain(fname) {
                        let p = self.emit_plain_ptr_value(out, indent);
                        format!("ptr {}, ", p)
                    } else {
                        String::new()
                    };
                    // 2026-10-07 (frgn void): a void callee (result omitted
                    // from the frgn, or a defn with no `->`) DECLAREs `void`;
                    // emitting `call {dst_ll}` here produced `call i32
                    // @navigate` against `declare void @navigate` — a
                    // funcref signature mismatch the wasm backend lowers to
                    // a trap stub. Emit `call void` and define the lane's
                    // destination with a zero so later steps stay closed.
                    if self.callee_declares_void(fname) {
                        writeln!(
                            out,
                            "{}call void @{}({}{}{} {})",
                            indent, fname, st, pl, arg_ll, arg
                        )
                        .ok();
                        let zero_ll = if dst_ll.starts_with('i') && dst_ll.len() > 1 {
                            dst_ll.as_str()
                        } else {
                            "i64"
                        };
                        writeln!(out, "{}{} = add {} 0, 0", indent, dst, zero_ll).ok();
                    } else {
                        // 2026-11-22 (wave-10, #154): the call's RESULT type
                        // must also match the callee's declaration. A lane
                        // destination wider than the callee's declared return
                        // (String -> Float64 through the f32 str_to_float)
                        // used to emit `call double @str_to_float(...)` against
                        // `define float @str_to_float` — a signature mismatch
                        // that fed garbage downstream. Call at the declared
                        // width, then adapt to the lane's destination.
                        let decl_ll = self.defn_declared_return_ll(fname);
                        let call_ll = decl_ll.clone().unwrap_or_else(|| dst_ll.clone());
                        let direct = call_ll == dst_ll;
                        let call_dst = if direct {
                            dst.clone()
                        } else {
                            self.fun.gen_reg()
                        };
                        writeln!(
                            out,
                            "{}{} = call {} @{}({}{}{} {})",
                            indent, call_dst, call_ll, fn_name, st, pl, arg_ll, arg
                        )
                        .ok();
                        if !direct {
                            // The landing op must be legal for the pair: a
                            // float width delta is fpext/fptrunc, an INTEGER
                            // width delta is trunc/sext, and only a same-width
                            // differing-class pair may bitcast. The old
                            // `unwrap_or("bitcast")` emitted `bitcast i64 ... to
                            // i32` (illegal IR) whenever the callee's declared
                            // return was a wider integer than the lane target.
                            let op = super::fp_cast_op(&call_ll, &dst_ll).or_else(|| {
                                let (from, to) =
                                    (super::int_width(&call_ll), super::int_width(&dst_ll));
                                match (from, to) {
                                    (Some(f), Some(t)) if f != t => {
                                        Some(if t > f { "sext" } else { "trunc" })
                                    }
                                    _ => None,
                                }
                            });
                            match op {
                                Some(op) => writeln!(
                                    out,
                                    "{}{} = {} {} {} to {}",
                                    indent, dst, op, call_ll, call_dst, dst_ll
                                )
                                .ok(),
                                // Same width, different class (ptr↔i64 etc.).
                                None => writeln!(
                                    out,
                                    "{}{} = bitcast {} {} to {}",
                                    indent, dst, call_ll, call_dst, dst_ll
                                )
                                .ok(),
                            };
                        }
                    }
                }
                crate::casting::graph::LaneKind::ExtCallDyn(fn_name) => {
                    // 2026-08-03: proto-binding transform (owned function
                    // name), e.g. cstr_to_briev/str_to_c for String<CString>.
                    // 2026-08-28 (Bug #5): the binding names the BRIEV-side
                    // function; a frgn import's LINK SYMBOL is the C name
                    // (`frgn str_to_c ... : briev_str_to_c`). Resolve through
                    // frgn_map so the call targets the symbol the declare
                    // emitted — a plain @str_to_c is an undefined value.
                    let symbol = self
                        .ctx
                        .frgn_map
                        .get(fn_name.as_str())
                        .map(|sig| sig.name.clone())
                        .unwrap_or_else(|| fn_name.clone());
                    // 2026-09-23 (frgn-elimination round 2): the cstr doors
                    // are now PURE-BRIEV defns (glue/c.bv). State-TAKING
                    // defns take the hidden %state first param; STATELESS
                    // doors (str_to_c +8, cstr_to_briev over Alloc#) take no
                    // state. Gate on defn_takes_state so the ABI matches the
                    // emitted signature.
                    let st = if self.ctx.defn_takes_state(fn_name.as_str()) {
                        "ptr %state, "
                    } else {
                        ""
                    };
                    let pl = if self.plain_context_active()
                        && self.ctx.defn_takes_plain(fn_name.as_str())
                    {
                        let p = self.emit_plain_ptr_value(out, indent);
                        format!("ptr {}, ", p)
                    } else {
                        String::new()
                    };
                    writeln!(
                        out,
                        "{}{} = call {} @{}({}{}{} {})",
                        indent, dst, dst_ll, symbol, st, pl, cur_ll, cur
                    )
                    .ok();
                }
                crate::casting::graph::LaneKind::ExtractData => {
                    writeln!(
                        out,
                        "{}{} = extractvalue {} {}, 0",
                        indent, dst, cur_ll, cur
                    )
                    .ok();
                }
                crate::casting::graph::LaneKind::PtrToInt => {
                    // 2026-08-28: identity when the register is already an
                    // integer (an earlier repr step resolved the pointer).
                    // 2026-10-06: Data/Int are the i64 handle domain (Int is
                    // i64 on every target; wasm32 supports i64 values) — the
                    // pointer is zero-extended into that handle. Pointer WIDTH
                    // only matters where an address is re-materialized
                    // (`inttoptr` in Load#/Store#), which truncs to the target
                    // pointer width first.
                    if cur_ll == "i64" {
                        writeln!(out, "{}{} = add i64 0, {}", indent, dst, cur).ok();
                    } else {
                        writeln!(
                            out,
                            "{}{} = ptrtoint {} {} to i64",
                            indent, dst, cur_ll, cur
                        )
                        .ok();
                    }
                    // 2026-11-12: a PtrToInt step ALWAYS yields an i64 handle,
                    // even as the last step (where the generic recorder stamps
                    // the Briev target's ptr type). Width adapters need the
                    // actual width, not the stamped one.
                    self.fun
                        .record_value_width(dst.clone(), BOXED_WORD.to_string());
                }
                crate::casting::graph::LaneKind::IntToPtr => {
                    // 2026-08-28: identity when the register is already a
                    // pointer (Int→CStr where the value came from str_to_c).
                    if cur_ll == "ptr" {
                        writeln!(out, "{}{} = bitcast ptr {} to ptr", indent, dst, cur).ok();
                    } else {
                        writeln!(
                            out,
                            "{}{} = inttoptr {} {} to ptr",
                            indent, dst, cur_ll, cur
                        )
                        .ok();
                    }
                }
                crate::casting::graph::LaneKind::ZExt => {
                    if cur_ll == dst_ll {
                        // wasm32 Char→Int (both i32) selects the ZExt lane by
                        // protocol identity; equal widths are an identity copy.
                        writeln!(out, "{}{} = add {} {}, 0", indent, dst, dst_ll, cur).ok();
                    } else {
                        writeln!(
                            out,
                            "{}{} = zext {} {} to {}",
                            indent, dst, cur_ll, cur, dst_ll
                        )
                        .ok();
                    }
                }
                crate::casting::graph::LaneKind::Trunc => {
                    if cur_ll == dst_ll {
                        writeln!(out, "{}{} = add {} {}, 0", indent, dst, dst_ll, cur).ok();
                    } else {
                        writeln!(
                            out,
                            "{}{} = trunc {} {} to {}",
                            indent, dst, cur_ll, cur, dst_ll
                        )
                        .ok();
                    }
                }
                crate::casting::graph::LaneKind::FloatWidth => {
                    // 2026-08-03: the Float protocol's width cast — fpext/
                    // fptrunc between float and double (same width → identity).
                    if cur_ll == target_ll {
                        return Some(TypedRegister {
                            name: cur.clone(),
                            ty: target.clone(),
                        });
                    }
                    // 2026-11-17: width, not name — `half` joins float and
                    // double (a name test made half→float a fptrunc).
                    let op = super::fp_cast_op(&cur_ll, &target_ll).unwrap_or("fptrunc");
                    writeln!(
                        out,
                        "{}{} = {} {} {} to {}",
                        indent, dst, op, cur_ll, cur, target_ll
                    )
                    .ok();
                }
                crate::casting::graph::LaneKind::Chain(a, b) => {
                    // 2026-07-30: Emit the composite as two consecutive lanes
                    // (recursively). The chain only appears in BFS-compressed
                    // paths (Bit → String often collapses a PtrToInt + IntToPtr).
                    // Handle by emitting each step separately via emit_cast_steps.
                    let _ = (a, b);
                    return None;
                }
                crate::casting::graph::LaneKind::CastFromBitCallback => {
                    // 2026-08-01 (B2): the ENCODING DOOR — `Bit → <type>`.
                    // A registered CastFrom(Bit) override for the target type
                    // calls the override function; otherwise the String default
                    // is the UTF8 wrap: inttoptr the address, then
                    // briev_bits_to_str copies the [len][bytes] buffer into
                    // newly owned String storage (including embedded NULs).
                    // 2026-11-03: use the source's actual integer width at
                    // pointer conversion; constructors keep their i64 ABI.
                    let override_fn = match target.universe_key() {
                        Some(key) => self
                            .ctx
                            .casting_graph
                            .as_ref()
                            .and_then(|g| g.get_cast_from_bit(key)),
                        None => None,
                    };
                    if let Some(fn_name) = override_fn.map(str::to_owned) {
                        // The constructor boundary receives an i64 storage
                        // word even when the explicit raw-bit source is i32.
                        let mut argument = cur.clone();
                        if cur_ll != "i64" {
                            let width = cur_ll.strip_prefix('i')?.parse::<u64>().ok()?;
                            argument = self.fun.gen_reg();
                            let op = if width < 64 { "zext" } else { "trunc" };
                            writeln!(
                                out,
                                "{}{} = {} {} {} to i64",
                                indent, argument, op, cur_ll, cur
                            )
                            .ok();
                        }
                        writeln!(
                            out,
                            "{}{} = call {} @{}(i64 {})",
                            indent, dst, dst_ll, fn_name, argument
                        )
                        .ok();
                    } else {
                        let p = self.fun.gen_reg();
                        writeln!(out, "{}{} = inttoptr {} {} to ptr", indent, p, cur_ll, cur).ok();
                        writeln!(
                            out,
                            "{}{} = call ptr @briev_bits_to_str(ptr {}) ; briev.owned_return",
                            indent, dst, p
                        )
                        .ok();
                    }
                }
            }
            cur = dst;
            cur_ll = dst_ll;
        }

        Some(TypedRegister {
            name: v.to_string(),
            ty: target.clone(),
        })
    }

    /// Emit a single cast lane instruction (helper for Chain).
    fn emit_single_cast_lane(
        &self,
        out: &mut String,
        dst: &str,
        lane: &crate::casting::graph::LaneKind,
        src_name: &str,
        src_ll: &str,
        indent: &str,
    ) {
        match lane {
            crate::casting::graph::LaneKind::Bitcast => {
                // 2026-09-09 (parity spike): a `float` (32-bit) cannot
                // bitcast straight to i64 — LLVM requires same-width
                // bitcast then a zext. `double` (64-bit) bitcasts directly.
                if src_ll == "float" {
                    let w32 = format!("%{}.f32w", dst.trim_start_matches('%'));
                    writeln!(out, "{}{} = bitcast float {} to i32", indent, w32, src_name).ok();
                    writeln!(out, "{}{} = zext i32 {} to i64", indent, dst, w32).ok();
                } else {
                    writeln!(
                        out,
                        "{}{} = bitcast {} {} to i64",
                        indent, dst, src_ll, src_name
                    )
                    .ok();
                }
            }
            crate::casting::graph::LaneKind::IntToFloat => {
                writeln!(
                    out,
                    "{}{} = sitofp {} {} to double",
                    indent, dst, src_ll, src_name
                )
                .ok();
            }
            crate::casting::graph::LaneKind::FloatToInt => {
                writeln!(
                    out,
                    "{}{} = fptosi {} {} to i64",
                    indent, dst, src_ll, src_name
                )
                .ok();
            }
            crate::casting::graph::LaneKind::ZExt => {
                writeln!(
                    out,
                    "{}{} = zext {} {} to i64",
                    indent, dst, src_ll, src_name
                )
                .ok();
            }
            crate::casting::graph::LaneKind::Trunc => {
                writeln!(
                    out,
                    "{}{} = trunc {} {} to i8",
                    indent, dst, src_ll, src_name
                )
                .ok();
            }
            crate::casting::graph::LaneKind::ExtractData => {
                writeln!(
                    out,
                    "{}{} = extractvalue {} {}, 0",
                    indent, dst, src_ll, src_name
                )
                .ok();
            }
            crate::casting::graph::LaneKind::PtrToInt => {
                writeln!(
                    out,
                    "{}{} = ptrtoint {} {} to i64",
                    indent, dst, src_ll, src_name
                )
                .ok();
            }
            // For Chain-internal ExtCall — emit the call with conservative i64 return
            crate::casting::graph::LaneKind::ExtCall(fn_name) => {
                // 2026-09-23 (stateless-defn mechanism): a lane binding to a
                // pure-Briev defn (str_to_int, cstr doors) is emitted WITHOUT
                // %state; pass it only when the defn takes state. Mirrors the
                // ExtCall arm in emit_cast_steps.
                let st = if self.ctx.defn_takes_state(fn_name) {
                    "ptr %state, "
                } else {
                    ""
                };
                let pl = if self.plain_context_active()
                    && self.ctx.defn_takes_plain(fn_name)
                    && self.fun.plain_ptr.is_some()
                {
                    format!("ptr {}, ", self.fun.plain_ptr.as_ref().unwrap())
                } else {
                    String::new()
                };
                writeln!(
                    out,
                    "{}{} = call i64 @{}({}{}{} {})",
                    indent, dst, fn_name, st, pl, src_ll, src_name
                )
                .ok();
            }
            _ => {
                writeln!(
                    out,
                    "{}{} = bitcast {} {} to i64",
                    indent, dst, src_ll, src_name
                )
                .ok();
            }
        }
    }
}

/// The lifetime proof names the literal; allocation and stores use its chosen layout.
#[derive(Clone, Copy)]
pub(super) struct StructImageKey<'a> {
    pub(super) source: &'a str,
    pub(super) layout: &'a str,
}

impl<'a> From<&'a str> for StructImageKey<'a> {
    fn from(name: &'a str) -> Self {
        Self {
            source: name,
            layout: name,
        }
    }
}

struct StructImage<'a> {
    type_name: &'a str,
    fields: &'a [(String, Expr)],
    base_ptr: &'a str,
}

struct StructField<'a> {
    type_name: &'a str,
    name: &'a str,
    expr: &'a Expr,
    base_ptr: &'a str,
}

/// 2026-11-13 (H5 phase C): a field's destination without its value
/// expression — lets the AST and HIR store paths share one tail without
/// exceeding the parameter budget.
#[derive(Clone, Copy)]
struct StructSlot<'a> {
    type_name: &'a str,
    name: &'a str,
    base_ptr: &'a str,
}

/// 2026-11-13 (H5 phase C): scrutinee register + type, bundled for helpers
/// that would otherwise exceed the parameter budget.
enum ImagePlacement {
    Deferred,
    Stack,
    Heap,
    ObjectOut,
}

#[derive(Clone, Copy)]
pub(crate) struct ScrutRef<'a> {
    reg: &'a str,
    ty: &'a Type,
}

/// 2026-11-13 (H5 phase C): enum-variant binding inputs, bundled to keep the
/// single/multi payload helpers within the parameter budget.
#[derive(Clone, Copy)]
struct EnumBindCtx<'a> {
    vname: &'a str,
    subpats: &'a [crate::hir::pattern::HirPattern],
    scrut: &'a str,
    scrut_ty: &'a Type,
}

#[derive(Clone, Copy)]
struct EnumPayload<'a> {
    args: &'a [Expr],
    image: &'a str,
    expected: Option<&'a Type>,
    layout: Option<&'a crate::analysis::enum_layout::EnumLayout>,
    tag_idx: usize,
}

struct InlineObjectPayload<'a> {
    image: &'a str,
    arg: &'a Expr,
    expected: Option<&'a Type>,
    payload_words: usize,
}

fn object_payload_name(ty: &Type) -> Option<&str> {
    match ty {
        Type::Custom(name) | Type::Applied(name, _) => Some(name.as_str()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hir::expr::{HirExpr, HirExprKind, HirLiteral};
    use crate::hir::ids::NodeId;

    #[test]
    fn reflection_operands_preserve_ir_without_an_ast_conversion() {
        let receiver = HirExpr {
            id: NodeId(0),
            span: None,
            ty: Some(Type::int()),
            kind: HirExprKind::Literal(HirLiteral::Int(7)),
        };
        for (property, expected_conversions) in [("Bytes", 0), ("Type", 0), ("Ptr", 1)] {
            let expr = HirExpr {
                id: NodeId(1),
                span: None,
                ty: None,
                kind: HirExprKind::Reflect {
                    receiver: Box::new(receiver.clone()),
                    name: property.into(),
                    kind: ReflectKind::CompileTime,
                },
            };
            let ast = crate::hir::to_ast::expr(&expr).unwrap();
            let mut backend = LlvmBackend::new();
            backend.hir_coverage = Some(super::super::emit_hir_stmt::HirCoverage::default());
            let mut ir = String::new();
            let result = backend.emit_hir_operand(&mut ir, &expr, "  ").unwrap();
            assert_eq!(
                backend
                    .hir_coverage
                    .as_ref()
                    .unwrap()
                    .operand_adapter_attempts,
                expected_conversions,
                "{property}"
            );
            let mut expected = String::new();
            let ast_result = LlvmBackend::new().emit_expr(&mut expected, &ast, "  ");
            assert!(!ir.is_empty());
            assert_eq!(ir, expected, "{property}");
            assert_eq!(result.name, ast_result.name);
            assert_eq!(result.ty, ast_result.ty);
        }
    }
}

/// 2026-07-31 (A5): the briev name of a member declaration (txn/defn/node).
fn member_destination_owner(type_name: &str, m: &crate::ast::TopLevel) -> Option<String> {
    match m {
        crate::ast::TopLevel::Transaction(t) => Some(format!("txn:{type_name}::{}", t.name)),
        crate::ast::TopLevel::Definition(d) => Some(format!("defn:{type_name}::{}", d.name)),
        crate::ast::TopLevel::TypeDefOperator(d) => Some(format!("defn:{type_name}::{}", d.name)),
        _ => None,
    }
}

pub(crate) fn member_briev_name(m: &crate::ast::TopLevel) -> &str {
    crate::ast_helpers::member_briev_name(m)
}

/// 2026-09-06 (plan 2026-09-06-cpp-expressiveness.md): convert an atomic
/// ordering keyword to its LLVM IR ordering string. `seq` is the default
/// (backward compatible with the pre-ordering behavior).
/// 2026-11-14 (counsel): contract added as part of stable native code initiative.
/// The function is total — every input produces one of the five LLVM ordering
/// strings, so the result is always one of a fixed set. Counsel skips this
/// body (string match) but the contract is honest: the mapping is exhaustive
/// and every arm returns a valid LLVM ordering keyword.
#[post(term == 1, "total function: always returns a valid ordering string")]
pub(crate) fn ordering_to_llvm(ordering: &str) -> &'static str {
    match ordering {
        "relaxed" => "monotonic",
        "acquire" => "acquire",
        "release" => "release",
        "bartered" => "acq_rel",
        _ => "seq_cst",
    }
}

/// 2026-11-14 (counsel): pure helper extracted from LlvmBackend::struct_byte_size.
/// Sum of field storage sizes. Each size is non-negative (type_size returns
/// 8 for Ptr, 1–8 for scalars, or the declared byte width for custom types),
/// so the sum is always >= 0.
/// 2026-11-14 (counsel): contract added as part of stable native code initiative.
/// Counsel skips this body (slice iterator sum) but the contract is honest:
/// each element is a non-negative u64 (type_size / field_storage_size always
/// return >= 0), so the sum is always >= 0.
#[post(term >= 0, "sum of non-negative u64 sizes is non-negative")]
pub(crate) fn sum_field_sizes(sizes: &[u64]) -> u64 {
    sizes.iter().sum()
}

impl LlvmBackend {
    /// 2026-08-23: byte size of a struct = sum of field storage sizes (same walk
    /// lookup_field_offset uses to accumulate offsets). Falls back to one
    /// word for unknown structs.
    /// 2026-11-14 (counsel): delegation to pure helper sum_field_sizes.
    /// Counsel skips this body (method calls into ctx) but the contract is
    /// honest: known structs sum non-negative field sizes (>= 0); unknown
    /// structs fall back to one word (8). So the result is always >= 1.
    #[post(term >= 1, "struct size is at least one byte (fallback = 8)")]
    pub(crate) fn struct_byte_size(&self, type_name: &str) -> u64 {
        if let Some(fields) = self.get_struct_fields(type_name) {
            return sum_field_sizes(
                &fields
                    .iter()
                    .map(|(_, fty)| self.field_storage_size(fty))
                    .collect::<Vec<u64>>(),
            );
        }
        8
    }
}

impl crate::backend::llvm::LlvmBackend {
    /// 2026-08-26 (async Phase D, plan §3): payload projection off an event
    /// wire — `d.field` where d binds `Event<P>`.
    ///
    /// Emits a three-way branch on briev_event_read:
    ///   ready (1)   → project the member out of the payload slot;
    ///   blocked (0) → INSIDE a task segment: return the {0,2} BLOCKED
    ///                 aggregate (the read heads its segment — presplit — so
    ///                 post-wake re-runs start here). Outside a task: trap.
    ///   strict (2)  → trap (read with no scheduler and no event).
    /// 2026-10-15 (family-4 rename): emit the strict-trap call. The
    /// `event_strict_trap` defn is stateful (write_all → stdout state), so
    /// pass `%state` when present — the old stateless call could never
    /// resolve to the defn (pre-existing latent bug, fixed here).
    fn emit_event_trap_call(&mut self, out: &mut String) {
        // 2026-10-25: strict event reads inside a stateless defn have no
        // %state. event_strict_trap is stateful (it prints), so calling it
        // there emitted `use of undefined value '%state'`. Trap directly;
        // the caller immediately emits `unreachable`.
        if self.fun.stateless_body {
            writeln!(out, "  call void @llvm.trap()").ok();
            return;
        }
        // A stateful callee takes exactly `ptr %state`; the old trailing
        // comma produced `call i64 @event_strict_trap(ptr %state, )`.
        let args = if self.ctx.defn_takes_state("event_strict_trap") {
            "ptr %state"
        } else {
            ""
        };
        writeln!(out, "  call i64 @event_strict_trap({args})").ok();
    }

    fn emit_event_payload_read(
        &mut self,
        out: &mut String,
        indent: &str,
        id_reg: &str,
        wire_name: &str,
        field: &str,
    ) -> TypedRegister {
        self.fun.invalidate_state_value_cache();
        let slot = self.fun.gen_reg();
        writeln!(out, "{indent}{slot} = alloca i64, align 8").ok();
        if std::env::var("BRIEV_DBG_ALLOCA").is_ok() {
            eprintln!("[dbg-alloca] site 416075 in src/backend/llvm/emit_expr.rs");
        }
        let r = self.fun.gen_reg();
        let slot_i = self.fun.gen_reg();
        writeln!(out, "{indent}{slot_i} = ptrtoint ptr {slot} to i64").ok();
        let events_i = self.fun.gen_reg();
        let sched_i = self.fun.gen_reg();
        writeln!(
            out,
            "{indent}{events_i} = ptrtoint ptr @__briev_events to i64"
        )
        .ok();
        writeln!(
            out,
            "{indent}{sched_i} = ptrtoint ptr @__briev_sched to i64"
        )
        .ok();
        let st = if self.ctx.defn_takes_state("briev_event_read_impl") {
            "ptr %state, "
        } else {
            ""
        };
        writeln!(out, "{indent}{r} = call i64 @briev_event_read_impl({st}i64 {events_i}, i64 {sched_i}, i64 {id_reg}, i64 {slot_i})").ok();

        // Payload type from the wire's declared Event<P>.
        let wire_ty = self
            .fun
            .let_original_types
            .get(wire_name)
            .cloned()
            .or_else(|| self.fun.let_binding_types.get(wire_name).cloned());
        let payload_ty = wire_ty.and_then(|t| match t {
            Type::Applied(_, args) => args.first().cloned(),
            _ => None,
        });

        let in_segment = self.fun.is_task_segment;
        let uid = self.fun.txn_counter;
        self.fun.txn_counter += 1;
        let ready_lbl = format!("evr.ready{uid}");
        let blk_lbl = format!("evr.blocked{uid}");
        let proj_lbl = format!("evr.proj{uid}");

        let is_ready = self.fun.gen_reg();
        writeln!(out, "{indent}{is_ready} = icmp eq i64 {r}, 1").ok();
        if in_segment {
            // Three-way: ready → project; 0 → blocked-ret; anything else
            // (strict / out-of-range slot) → trap rather than block forever.
            let strict_lbl = format!("evr.seg.strict{uid}");
            writeln!(
                out,
                "{indent}br i1 {is_ready}, label %{ready_lbl}, label %{strict_lbl}"
            )
            .ok();
            writeln!(out, "{strict_lbl}:").ok();
            let is_blocked = self.fun.gen_reg();
            writeln!(out, "  {is_blocked} = icmp eq i64 {r}, 0").ok();
            writeln!(
                out,
                "  br i1 {is_blocked}, label %{blk_lbl}, label %evr.trap{uid}"
            )
            .ok();
            writeln!(out, "evr.trap{uid}:").ok();
            self.emit_event_trap_call(out);
            writeln!(out, "  unreachable").ok();
            writeln!(out, "{blk_lbl}:").ok();
            // BLOCKED: cursor untouched, waiter registered. The migrated
            // segment ABI returns the status (2) as i64.
            writeln!(out, "  ret i64 2").ok();
        } else {
            writeln!(
                out,
                "{indent}br i1 {is_ready}, label %{ready_lbl}, label %evr.trap{uid}"
            )
            .ok();
            writeln!(out, "evr.trap{uid}:").ok();
            self.emit_event_trap_call(out);
            writeln!(out, "  unreachable").ok();
        }
        writeln!(out, "{ready_lbl}:").ok();

        // Project the member from the payload slot.
        let raw = self.fun.gen_reg();
        writeln!(out, "  {raw} = load i64, ptr {slot}").ok();
        let product = payload_ty.as_ref().and_then(|pt| match pt {
            Type::Custom(n) | Type::Applied(n, _) => self
                .ctx
                .struct_types
                .get(n)
                .cloned()
                .map(|f| (pt.clone(), n.clone(), f)),
            _ => None,
        });
        match product {
            Some((pty, type_name, fields)) => {
                // Product payload: boxed struct handle → GEP the member at
                // its byte offset (the layout emit_struct_literal wrote).
                let fp = self.fun.gen_reg();
                writeln!(out, "  {fp} = inttoptr i64 {raw} to ptr").ok();
                let off = self.lookup_field_offset(&type_name, field);
                let gp = self.fun.gen_reg();
                writeln!(out, "  {gp} = getelementptr i8, ptr {fp}, i64 {off}").ok();
                let field_ty = fields
                    .iter()
                    .find(|(n, _)| n == field)
                    .map(|(_, t)| t.clone())
                    .unwrap_or_else(Type::int);
                let llvm_ty = self.llvm_type(&field_ty).to_string();
                let val = self.fun.gen_reg();
                writeln!(out, "  {val} = load {llvm_ty}, ptr {gp}").ok();
                writeln!(out, "  br label %{proj_lbl}").ok();
                writeln!(out, "{proj_lbl}:").ok();
                let merged = self.fun.gen_reg();
                writeln!(out, "  {merged} = phi {llvm_ty} [ {val}, %{ready_lbl} ]").ok();
                return TypedRegister {
                    name: merged,
                    ty: field_ty,
                };
            }
            _ => {
                // Scalar payload: the slot value IS the member.
                let ty = payload_ty.unwrap_or_else(Type::int);
                writeln!(out, "  br label %{proj_lbl}").ok();
                writeln!(out, "{proj_lbl}:").ok();
                let merged = self.fun.gen_reg();
                writeln!(out, "  {merged} = phi i64 [ {raw}, %{ready_lbl} ]").ok();
                return TypedRegister { name: merged, ty };
            }
        }
    }
}

/// 2026-11-05 (H4 slice D): true when `emit_hir_expr` can emit this HIR
/// expression natively (ported families only).
pub(crate) fn hir_expr_family_covered(expr: &crate::hir::expr::HirExpr) -> bool {
    use crate::hir::expr::HirExprKind as K;
    match &expr.kind {
        K::Literal(_) | K::Identifier(_) | K::IsType { .. } => true,
        K::Tuple(items) => items.iter().all(hir_expr_family_covered),
        K::Consume(inner)
        | K::Await(inner)
        | K::Deref(inner)
        | K::Cast { inner, .. }
        | K::AddrOf(inner) => hir_expr_family_covered(inner),
        K::Unary { inner, .. } => hir_expr_family_covered(inner),
        // The reflection emitter reads the receiver through ExprView. Keep
        // Ptr on the compatibility route because it evaluates an additional
        // address-of view with its own register-allocation contract.
        K::Reflect { receiver, name, .. } => name != "Ptr" && hir_expr_family_covered(receiver),
        K::Binary { op, left, right }
            if !matches!(
                op,
                crate::ast::BinaryOpKind::And | crate::ast::BinaryOpKind::Or
            ) =>
        {
            hir_expr_family_covered(left) && hir_expr_family_covered(right)
        }
        // 2026-11-13 (H5 phase C): short-circuit And/Or is native when the
        // register-level fast path applies — the exact predicate
        // `emit_short_circuit` uses, plus operand losslessness (the view
        // path cannot fall back mid-emission). Impure RHS / beginprogram
        // stays uncovered: the reconstruct fallback keeps the CFG form on
        // today's AST routing.
        K::Binary { op, left, right }
            if matches!(
                op,
                crate::ast::BinaryOpKind::And | crate::ast::BinaryOpKind::Or
            ) =>
        {
            hir_expr_lossless(left)
                && hir_expr_lossless(right)
                && LlvmBackend::short_circuit_register_fast(
                    ExprView::Hir(left),
                    ExprView::Hir(right),
                )
        }
        // 2026-11-13 (H5 phase C): the match and struct-literal families are
        // native. Coverage additionally requires losslessness (no `Other`
        // anywhere) because the emitter takes the HIR path without an AST
        // fallback.
        // Match is deliberately excluded here: an expression-position match
        // used as its own STATEMENT must reach the AST statement-match path
        // (`.smt_*`), mirroring `emit_statement`'s `Expr::Match` rewrite. The
        // operand path opts Match in explicitly (see `emit_hir_operand`).
        K::StructLiteral { .. } | K::Slice { .. } | K::Field { .. } => hir_expr_lossless(expr),
        _ => false,
    }
}

/// 2026-11-13 (H5 phase C): true when no node in this expression is the
/// `Other` placeholder — the one shape `hir::to_ast` cannot reconstruct and
/// therefore the one shape the native emitter cannot fall back from. This is
/// a pure predicate: it builds no AST.
pub(super) fn hir_expr_lossless(expr: &crate::hir::expr::HirExpr) -> bool {
    use crate::hir::expr::HirExprKind as K;
    match &expr.kind {
        K::Other(_) => false,
        K::Literal(_) | K::Identifier(_) | K::Wildcard | K::UnitLiteral { .. } => true,
        K::Call { args, .. } | K::Spawn { args, .. } | K::Tuple(args) | K::List(args) => {
            args.iter().all(hir_expr_lossless)
        }
        K::Binary { left, right, .. } | K::Index(left, right) => {
            hir_expr_lossless(left) && hir_expr_lossless(right)
        }
        K::Unary { inner, .. }
        | K::Cast { inner, .. }
        | K::Deref(inner)
        | K::AddrOf(inner)
        | K::Consume(inner)
        | K::Await(inner)
        | K::IsType { inner, .. } => hir_expr_lossless(inner),
        K::Field { receiver, .. } | K::Reflect { receiver, .. } => hir_expr_lossless(receiver),
        K::MethodCall { receiver, args, .. } => {
            hir_expr_lossless(receiver) && args.iter().all(hir_expr_lossless)
        }
        K::Slice {
            array,
            start,
            end,
            stride,
        } => {
            hir_expr_lossless(array)
                && [start, end, stride]
                    .iter()
                    .all(|opt| opt.as_ref().map_or(true, |e| hir_expr_lossless(e)))
        }
        K::Range { start, end, .. } => hir_expr_lossless(start) && hir_expr_lossless(end),
        K::If {
            condition,
            then_branch,
            else_branch,
        } => {
            hir_expr_lossless(condition)
                && hir_expr_lossless(then_branch)
                && else_branch.as_ref().map_or(true, |e| hir_expr_lossless(e))
        }
        K::Lambda { body, .. } => hir_expr_lossless(body),
        // 2026-11-15 (HIR-fidelity): within / exists / formatting-annotation
        // are fully representable in HIR and reconstruct by `to_ast`, so they
        // are lossless (previously `Other` made the whole expression non-lossless).
        K::Within(l, r) => hir_expr_lossless(l) && hir_expr_lossless(r),
        K::Exists(_) => true,
        K::FormattingAnnotation(_) => true,
        K::PluginIntercept { args, receiver, .. } => {
            args.iter().all(hir_expr_lossless)
                && receiver.as_ref().map_or(true, |e| hir_expr_lossless(e))
        }
        K::StructLiteral { fields, specs, .. } => fields
            .iter()
            .chain(specs.iter())
            .all(|(_, e)| hir_expr_lossless(e)),
        K::Match { scrutinee, arms } => {
            hir_expr_lossless(scrutinee)
                && arms.iter().all(|arm| {
                    hir_pattern_lossless(&arm.pattern)
                        && arm.guard.as_ref().map_or(true, hir_expr_lossless)
                        && hir_expr_lossless(&arm.body)
                })
        }
        K::Block(body) => body.iter().all(hir_stmt_lossless),
    }
}

fn hir_pattern_lossless(pat: &crate::hir::pattern::HirPattern) -> bool {
    use crate::hir::pattern::HirPatternKind as K;
    match &pat.kind {
        K::Wildcard | K::Binding(_) | K::TypedBinding(_, _) => true,
        K::Literal(e) => hir_expr_lossless(e),
        K::EnumVariant(_, sub) | K::Tuple(sub) | K::Multi(sub) => {
            sub.iter().all(hir_pattern_lossless)
        }
        K::Range(a, b) | K::RangeInclusive(a, b) => hir_expr_lossless(a) && hir_expr_lossless(b),
    }
}

fn hir_stmt_lossless(stmt: &crate::hir::stmt::HirStmt) -> bool {
    use crate::hir::stmt::HirStmtKind as K;
    let expr = hir_expr_lossless;
    let body = |b: &[crate::hir::stmt::HirStmt]| b.iter().all(hir_stmt_lossless);
    match &stmt.kind {
        K::Let { expr: e, .. } => e.as_ref().map_or(true, expr),
        K::Assign(a, b) => expr(a) && expr(b),
        K::ArrowAssign { target, value, .. } => target.as_ref().map_or(true, expr) && expr(value),
        K::Term(e) | K::EndProgram(e) | K::Rollback(e) => e.as_ref().map_or(true, expr),
        K::Tail(e) | K::Check(e) | K::Expression(e) | K::Gate(e) | K::Wait(e) => expr(e),
        K::Guarded(c, b) => expr(c) && body(b),
        K::Block(b) | K::SyncBlock(b) | K::Defer(b) | K::Mutex(b) => body(b),
        K::Foreach { list, body: b, .. } => expr(list) && body(b),
        K::Match { expr: e, arms } => {
            expr(e)
                && arms
                    .iter()
                    .all(|arm| arm.patterns.iter().all(hir_pattern_lossless) && body(&arm.body))
        }
        K::TempTransfer { expr: e, .. } => expr(e),
        K::Open(a, b) => expr(a) && expr(b),
        K::TrgBinding { instance, .. } => expr(instance),
        K::Break
        | K::Trap
        | K::Halt
        | K::Yield
        | K::FreeHint(_)
        | K::KeepHint(_)
        | K::ReleaseOwned { .. }
        | K::LetInsert { .. }
        | K::MetadataAssignment(..)
        | K::InlineAsm { .. } => true,
        // 2026-11-15: the HIR carries only the inline-defn name, but `to_ast`
        // cannot reconstruct the full `Definition` (no `PartialEq`), so a body
        // containing an inline defn is not lossless — the caller falls back
        // to the AST path, exactly as for `Other`.
        K::InlineDefn(_) | K::Other(_) => false,
    }
}
