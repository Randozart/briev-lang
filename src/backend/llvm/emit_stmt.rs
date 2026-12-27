// ── Statement Codegen ──────────────────────────────────────────────────
// 2026-07-12: Phase 4 — Emit LLVM IR for all Statement variants.
//
// 2026-07-04: The 15-field %State chunk cap (now config/ir-lowering.toml
// `max_fields_per_alloca`) ensures LLVM's SROA can decompose %State chunks
// into scalars for alias analysis and vectorization.

use crate::ast::top::StmtMatchArm;
use crate::ast::{Expr, Statement, Type};
use crate::backend::llvm::{
    GEP_INDEX_WORD, LlvmBackend, TypedRegister,
    context::FloatLicence,
    emit_expr::{ArgsView, ExprView, StructImageKey, member_briev_name},
    parallel_loop_emit, slice_llvm_type,
};
use std::fmt::Write;

/// 2026-10-05 (json.bv): is `ty` a declared enum whose value is an i64 handle?
/// An enum constructor reports `Type::int()` while the declared type is the
/// enum name — the two must be treated as the same handle in type gates.
fn type_bare_name(ty: &Type) -> &str {
    match ty {
        Type::Custom(n) | Type::Applied(n, _) => n,
        _ => "",
    }
}

fn is_enum_handle_type(backend: &LlvmBackend, ty: &Type) -> bool {
    match ty {
        Type::Custom(n) | Type::Applied(n, _) => backend.is_enum_type_name(n),
        _ => false,
    }
}

/// 2026-11-03 (Proof 3 condition 2, I11 root cause): an enum value published
/// into longer-lived storage (node/global state) must own its image before the
/// store. The image may be a stack slot in the producing callable's frame,
/// which dies before the state is read — a use-after-return. `own_enum_value`
/// heap-copies the image and is a no-op for non-enum slot types.
fn own_enum_for_state(
    backend: &mut LlvmBackend,
    out: &mut String,
    indent: &str,
    slot_ty: &Type,
    val: &TypedRegister,
) -> TypedRegister {
    if !is_enum_handle_type(backend, slot_ty) {
        return val.clone();
    }
    let mut owned = val.clone();
    owned.ty = slot_ty.clone();
    backend.own_enum_value(out, indent, &owned)
}

/// Emit LLVM IR for a statement. Returns the last expression's register.
/// 2026-07-31 (A5): emit a sequence of statements (an obj member body).
pub fn emit_statement_sequence(
    backend: &mut LlvmBackend,
    out: &mut String,
    stmts: &[Statement],
    indent: &str,
) {
    for stmt in stmts {
        emit_statement(backend, out, stmt, indent);
        // 2026-08-01 (Phase 3): a `~op` consumed its operand during this
        // statement — destroy the backing at the statement boundary (after the
        // consuming op has used the value).
        drain_pending_consumes(backend, out, indent);
    }
}

/// 2026-08-01 (Phase 3): emit strategy-aware frees for every register recorded
/// by an `Expr::Consume` since the last boundary. Inline/arena/alloca/ring-buffer
/// backings need no free; heap-backed values are @free'd.
fn drain_pending_consumes(backend: &mut LlvmBackend, out: &mut String, indent: &str) {
    let pending = std::mem::take(&mut backend.fun.pending_consumes);
    for reg in pending {
        emit_destroy_register(backend, out, indent, &reg);
    }
}

/// 2026-08-10: Emit the webstack flush batch at a transaction commit point
/// (`term`/`endprogram`). Replaces the historical `(i32 0, i32 0)` stub with a
/// real update batch: for each field the current transaction writes (its
/// transition-graph write_set, frontend-provided), store a 12-byte record
/// { field_handle, value_ptr, value_len } into @__web_flush_buf, then call
/// __web_flush_state(buf, count). The JS shim's _applyFlush reads exactly this
/// record format (web_generator.rs _applyFlush). value_ptr points at the field
/// slot inside %State — every emission shape commits writes to %State before
/// term, so the slot holds the post-transaction value.
///
/// A transaction whose write_set is empty flushes `(0, 0)` — the JS no-op path
/// stays valid (no DOM mutations to apply).
pub(super) fn emit_web_flush_batch(backend: &mut LlvmBackend, out: &mut String, indent: &str) {
    use std::fmt::Write;
    if !backend.ctx.webstack_enabled {
        return;
    }
    let txn_name = backend.fun.txn_name.clone();
    // 2026-10-23 (webstack stateless fn): wrapper/defn emission is not a
    // state-machine transaction. A stateless body has no %state parameter, so
    // flushing there emits undefined IR. Only real txn/reactive drivers set
    // txn_name and are eligible.
    if txn_name.is_empty() || backend.fun.stateless_body || backend.fun.in_inline_member {
        return;
    }
    // 2026-08-10: the write_set is frontend analysis — sorted by field index
    // for deterministic IR (AGENTS.md HashMap iteration rule).
    let mut written: Vec<usize> = backend
        .ctx
        .transition_graph
        .as_ref()
        .and_then(|g| g.nodes.iter().find(|n| n.name == txn_name))
        .map(|n| {
            n.write_set
                .iter()
                .filter_map(|name| backend.ctx.field_index_map.get(name).copied())
                .collect()
        })
        .unwrap_or_default();
    written.sort_unstable();
    // 2026-10-21: a transaction's helper calls may write state that its own
    // write_set does not contain. Union the frontend's cross-helper commit
    // closure so those fields are flushed too.
    if let Some(writes) = backend.ctx.web_commit_writes.get(&txn_name) {
        written.extend(
            writes
                .iter()
                .filter_map(|name| backend.ctx.field_index_map.get(name).copied()),
        );
        written.sort_unstable();
        written.dedup();
    }
    if written.is_empty() {
        writeln!(out, "{}call void @__web_flush_state(i32 0, i32 0)", indent).ok();
        return;
    }
    for (i, idx) in written.iter().enumerate() {
        let field_llvm = backend
            .ctx
            .field_types
            .get(*idx)
            .cloned()
            .unwrap_or_else(|| "i64".to_string());
        let size = super::web_llvm_byte_size(&field_llvm);
        // Skip rows that don't resolve to a word width (matches state_layout).
        if size == 0 {
            continue;
        }
        let gep = backend.emit_state_gep(out, indent, "wf", "%state", *idx);
        // @__web_flush_buf is `[N x { i32, i32, i32 }]` — GEP to record i, field 0
        // for the handle store; fields 1 (value_ptr) and 2 (value_len) GEP below.
        let buf_gep = backend.fun.gen_reg();
        writeln!(out, "{}{} = getelementptr inbounds [{} x {{ i32, i32, i32 }}], ptr @__web_flush_buf, i32 0, i32 {}, i32 0",
            indent, buf_gep, backend.ctx.web_max_entries, i).ok();
        // field_handle
        writeln!(out, "{}store i32 {}, ptr {}", indent, *idx as u32, buf_gep).ok();
        // value_ptr — ptrtoint of the %State slot (resolves at link time in wasm32)
        let val_ptr = backend.fun.gen_reg();
        writeln!(out, "{}{} = ptrtoint ptr {} to i32", indent, val_ptr, gep).ok();
        let val_ptr_gep = backend.fun.gen_reg();
        writeln!(out, "{}{} = getelementptr inbounds [{} x {{ i32, i32, i32 }}], ptr @__web_flush_buf, i32 0, i32 {}, i32 1",
            indent, val_ptr_gep, backend.ctx.web_max_entries, i).ok();
        writeln!(out, "{}store i32 {}, ptr {}", indent, val_ptr, val_ptr_gep).ok();
        // value_len
        let len_gep = backend.fun.gen_reg();
        writeln!(out, "{}{} = getelementptr inbounds [{} x {{ i32, i32, i32 }}], ptr @__web_flush_buf, i32 0, i32 {}, i32 2",
            indent, len_gep, backend.ctx.web_max_entries, i).ok();
        writeln!(out, "{}store i32 {}, ptr {}", indent, size as u32, len_gep).ok();
    }
    let count = written
        .iter()
        .filter(|idx| {
            let field_llvm = backend
                .ctx
                .field_types
                .get(**idx)
                .cloned()
                .unwrap_or_else(|| "i64".to_string());
            super::web_llvm_byte_size(&field_llvm) > 0
        })
        .count();
    writeln!(
        out,
        "{}call void @__web_flush_state(i32 ptrtoint (ptr @__web_flush_buf to i32), i32 {})",
        indent, count
    )
    .ok();
    // 2026-08-10: bump the generation counter so the JS `generation` getter
    // observes this commit (HMR/SSR contract in rendered-briev-wasm.md).
    let g = backend.fun.gen_reg();
    let g2 = backend.fun.gen_reg();
    writeln!(out, "{}{} = load i32, ptr @__web_generation", indent, g).ok();
    writeln!(out, "{}{} = add i32 {}, 1", indent, g2, g).ok();
    writeln!(out, "{}store i32 {}, ptr @__web_generation", indent, g2).ok();
}

/// Destroy a consumed register's backing storage — an allocation-strategy-aware
/// free (mirrors the Free# intrinsic). The register is a handle (stored as an
/// i64), widened via inttoptr for the @free call.
pub(super) fn emit_destroy_register(
    backend: &mut LlvmBackend,
    out: &mut String,
    indent: &str,
    reg: &str,
) {
    match backend.fun.alloc_strategies.get(reg) {
        Some(crate::backend::llvm::AllocStrategy::Arena)
        | Some(crate::backend::llvm::AllocStrategy::Alloca)
        | Some(crate::backend::llvm::AllocStrategy::Inline)
        | Some(crate::backend::llvm::AllocStrategy::RingBuffer) => {}
        Some(crate::backend::llvm::AllocStrategy::Malloc)
        | Some(crate::backend::llvm::AllocStrategy::Custom(_)) => {
            // Heap-backed — free the backing pointer.
            let p = backend.fun.gen_reg();
            writeln!(out, "{}  {} = inttoptr i64 {} to ptr", indent, p, reg).ok();
            writeln!(out, "{}call void @free(ptr {})", indent, p).ok();
        }
        Some(crate::backend::llvm::AllocStrategy::Config(_)) | None => {
            // No tracked heap allocation (scalars, inline values, or an
            // unknown strategy) — the consume destroy is a no-op. Frees only
            // what the allocator explicitly recorded; never free a scalar's
            // value as a pointer.
        }
    }
}

/// 2026-08-07 (Phase 7): the iteration source of a `foreach` — how the loop
/// counter compares against a bound and how each item value is derived.
enum IterKind {
    /// `0..n` / `0..=n` — the item IS the counter.
    Counter {
        init: String,
        bound: String,
        inclusive: bool,
    },
    /// A Data/String byte buffer ([len][bytes] ptr handle).
    Data { ptr: String, len: String },
    /// 2026-08-14 (String unification): a `String` operand iterates CHARs —
    /// a protocol-keyed char decode lane (`briev_str_next_char`), never a
    /// hardcoded byte walk. `ptr` is the [len][bytes] handle; `len` is the
    /// stored byte length (`::Length` header) that bounds the loop; the loop
    /// counter is the BYTE offset, advanced in-place by the lane. The item is
    /// the decoded codepoint as Char (SPEC §17.2 `String` → `Char`).
    String { ptr: String, len: String },
    /// A vector state field (`[N x i64]`).
    // 2026-08-28: element_ty — a Vector(String, [N]) state field iterates
    // String items (boxed handles needing unbox + String-typed binding),
    // never bare Ints (the Phase-1b boundary panic).
    VectorField {
        gep: String,
        count: String,
        element_ty: Type,
    },
    /// 2026-08-12 (Iterable protocol, Tier 2): a collection iterated through
    /// its own operator members — `op Count` for the bound, `op At(i)` per
    /// item (SPEC §11.4). The item is the At member's return value.
    OpCollection {
        count: String,
        list: Expr,
        element_ty: Type,
    },
    /// 2026-08-12 (Iterable protocol, Tier 1): an external-cursor collection
    /// (`op Iter`/`op Step`/`op IsEnd`/`op Current` — SPEC §11.4.1). The
    /// cursor is a plain value; the loop advances it and reads the item
    /// through the ops. No Option/union machinery required.
    Tier1Cursor {
        iter_reg: String,
        list: Expr,
        element_ty: Type,
    },
}

/// 2026-08-07 (Phase 7): classify an emitted collection register as a
/// foreach iteration source — a heap List value (`[len, e0, …]` i64 buffer
/// boxed to an i64 handle) or a Data/String byte buffer ([len][bytes] ptr).
/// Anything else is a hard error (no silent wrongness).
impl LlvmBackend {
    /// 2026-08-12 (Iterable protocol, slice 4): try to iterate a collection
    /// through its operator surface — Tier 2 (`op Count` + `op At`) first,
    /// then Tier 1 (the cursor ops). Returns an IterKind or None. Both the
    /// state-field branch AND the local/non-field fallback use this, so the
    /// hardcoded List layout only remains for a genuinely op-less List value.
    fn try_emit_tier_iteration(
        &mut self,
        out: &mut String,
        list: &Expr,
        indent: &str,
    ) -> Option<IterKind> {
        if let Some((element_ty, _base)) = self.tier2_op_collection(list) {
            let out_tmp = self.fun.gen_reg();
            let count_reg = self.emit_method_call(
                out,
                &out_tmp,
                ExprView::Ast(list),
                "Count",
                ArgsView::Ast(&[]),
                indent,
            );
            // 2026-08-12 (slice 4, wasm32 maze): the foreach's loop counter
            // slot is i64; the Count result on wasm32 is i32 — widen it so the
            // header `icmp slt i64` matches.
            let count64 = if self.llvm_type(&count_reg.ty) != "i64" {
                let w = self.fun.gen_reg();
                writeln!(
                    out,
                    "{}{} = sext {} {} to i64",
                    indent,
                    w,
                    self.llvm_type(&count_reg.ty),
                    count_reg.name
                )
                .ok();
                w
            } else {
                count_reg.name.clone()
            };
            return Some(IterKind::OpCollection {
                count: count64,
                list: list.clone(),
                element_ty,
            });
        }
        if let Some((element_ty, _base)) = self.tier1_cursor_collection(list) {
            let out_tmp = self.fun.gen_reg();
            let iter_reg = self.emit_method_call(
                out,
                &out_tmp,
                ExprView::Ast(list),
                "Iter",
                ArgsView::Ast(&[]),
                indent,
            );
            return Some(IterKind::Tier1Cursor {
                iter_reg: iter_reg.name,
                list: list.clone(),
                element_ty,
            });
        }
        None
    }

    /// 2026-12-20 (#327): classify an already-lowered iterable register by its
    /// concrete Briev type. The caller emits the receiver expression once and
    /// passes that register here, so nested field chains (and any other shape
    /// the emitter can produce) follow the same op Count/At or cursor path as
    /// a named collection instead of falling through to the hard-error lane.
    /// The receiver is re-bound to a private temporary so the Count/At calls
    /// reuse the evaluated value rather than re-evaluating its expression.
    fn try_emit_materialized_tier_iteration(
        &mut self,
        out: &mut String,
        lreg: &TypedRegister,
        indent: &str,
    ) -> Option<(IterKind, String)> {
        let tier2 = self.tier2_op_collection_type(&lreg.ty);
        let tier1 = if tier2.is_none() {
            self.tier1_cursor_collection_type(&lreg.ty)
        } else {
            None
        };
        if tier2.is_none() && tier1.is_none() {
            return None;
        }
        let tmp = format!(
            "__foreach_iter_{}",
            self.fun.gen_reg().trim_start_matches('%')
        );
        self.fun
            .last_val_temps
            .insert(tmp.clone(), lreg.name.clone());
        self.fun.last_val_types.insert(tmp.clone(), lreg.ty.clone());
        let list = Expr::Identifier(tmp.clone());
        if let Some((element_ty, _base)) = tier2 {
            let out_tmp = self.fun.gen_reg();
            let count_reg = self.emit_method_call(
                out,
                &out_tmp,
                ExprView::Ast(&list),
                "Count",
                ArgsView::Ast(&[]),
                indent,
            );
            // Widen a target-width Count result to the boxed foreach counter
            // width without baking a new target-width literal into this file.
            let count_ll = self.llvm_type(&count_reg.ty);
            let boxed_word = crate::backend::llvm::BOXED_WORD;
            let count64 = if count_ll.as_str() != boxed_word {
                let w = self.fun.gen_reg();
                writeln!(
                    out,
                    "{}{} = sext {} {} to {}",
                    indent, w, count_ll, count_reg.name, boxed_word
                )
                .ok();
                w
            } else {
                count_reg.name.clone()
            };
            return Some((
                IterKind::OpCollection {
                    count: count64,
                    list,
                    element_ty,
                },
                tmp,
            ));
        }
        let (element_ty, _base) = tier1?;
        let out_tmp = self.fun.gen_reg();
        let iter_reg = self.emit_method_call(
            out,
            &out_tmp,
            ExprView::Ast(&list),
            "Iter",
            ArgsView::Ast(&[]),
            indent,
        );
        Some((
            IterKind::Tier1Cursor {
                iter_reg: iter_reg.name,
                list,
                element_ty,
            },
            tmp,
        ))
    }

    fn foreach_collection_kind(
        &mut self,
        out: &mut String,
        lreg: &TypedRegister,
        indent: &str,
    ) -> IterKind {
        // 2026-08-16 (slice-6 deletion): the hardcoded `[len][elems]`
        // `IterKind::List` arm is DELETED — every List/coll iterable routes
        // through try_emit_tier_iteration (op Count/op At) BEFORE reaching
        // here, so a List value that lands here is a compiler bug (the tier
        // path not firing). A `String` operand is the char-decode lane; a
        // Blob iterates bytes; anything else directs to the iterable contract.
        if self.is_string_operand(&lreg.ty) {
            // 2026-08-14 (String unification): a `String` operand iterates
            // CHARs via the decode lane — NOT bytes. `lreg.name` is the
            // [len][bytes] handle (ptr); the loop bound is the stored byte
            // length in the header.
            let len = self.fun.gen_reg();
            writeln!(out, "{}{} = load i64, ptr {}", indent, len, lreg.name).ok();
            IterKind::String {
                ptr: lreg.name.clone(),
                len,
            }
        } else if self.is_blob_operand(&lreg.ty) {
            let len = self.fun.gen_reg();
            writeln!(out, "{}{} = load i64, ptr {}", indent, len, lreg.name).ok();
            IterKind::Data {
                ptr: lreg.name.clone(),
                len,
            }
        } else {
            panic!(
                "foreach iterable must be a range, a String/Blob, or a vector field \
                 with the iterable contract (op Count + op At) — got {:?}",
                lreg.ty
            );
        }
    }
}

// 2026-08-13 (guard on boxed Bool): a `when`/`if` condition is always
// semantically Bool (the typechecker enforces it), but its SSA register may be
// i8 (native Bool), i1 (comparison result), or an i64-boxed Bool (a Bool
// parameter widened by emit_box_param). Reduce any integer condition to i1 for
// `br` — truncating a 0/1 value of any width is exact.
pub(crate) fn guard_cond_i1(
    backend: &mut LlvmBackend,
    out: &mut String,
    indent: &str,
    cond: &TypedRegister,
) -> String {
    if cond.ty == Type::bool_() {
        let b = backend.fun.gen_reg();
        writeln!(out, "{}{} = trunc i8 {} to i1", indent, b, cond.name).ok();
        b
    } else if cond.ty == Type::int() {
        let b = backend.fun.gen_reg();
        writeln!(out, "{}{} = trunc i64 {} to i1", indent, b, cond.name).ok();
        b
    } else {
        cond.name.clone()
    }
}

/// 2026-10-16 (term-semantics plan §1): the STOP half of a P-gated bare
/// `term;` — the firing completes here (flush webstack batch + deferred
/// cleanup, then branch/return), mirroring the `term <val>` exit paths.
/// Reactive SSA txns unwind to the current txn's abort label (skip the rest
/// of THIS body without returning from the reactor); callable txns branch to
/// the post gate; per-txn void functions and members return.
fn emit_bare_term_stop(backend: &mut LlvmBackend, out: &mut String, indent: &str) {
    // 2026-11-03: an inline member owns a local exit, never the caller's
    // return or deferred cleanup. Retire with unified inline return lowering.
    if let Some(exit) = &backend.fun.inline_member_exit {
        writeln!(out, "{indent}br label %{exit}").ok();
        backend.fun.terminated = true;
        return;
    }
    backend.publish_counted_txn_term_state(out, indent);
    if backend.ctx.webstack_enabled {
        emit_web_flush_batch(backend, out, indent);
    }
    backend.flush_defer_cleanup(out, indent);
    if let Some(ref abort) = backend.fun.void_txn_abort_label {
        writeln!(out, "{}br label %{}", indent, abort).ok();
    } else if let Some(ref post) = backend.fun.callable_txn_post_label {
        writeln!(out, "{}br label %{}", indent, post).ok();
    } else if backend.fun.fn_ret_ty == "void" {
        writeln!(out, "{}ret void", indent).ok();
    } else {
        // 2026-11-19 (bare term in a value-returning defn): the interpreter
        // treats a bare `term;` as TermReturn(None) — the caller receives an
        // empty value and keeps running (verified: probe(0) -> term; passes,
        // probe(5) -> term 5 works, both in one program). The native path
        // emitted `ret void` inside `define i64 @probe`, which LLVM's own
        // verifier rejects. Return the typed zero, the convention the
        // Rollback arm already established, so both engines agree the call
        // completes with an empty value.
        let zero = if backend.fun.fn_ret_ty == "float" || backend.fun.fn_ret_ty == "double" {
            "0.0".to_string()
        } else if backend.fun.fn_ret_ty == "ptr" {
            "null".to_string()
        } else {
            "0".to_string()
        };
        writeln!(out, "{}ret {} {}", indent, backend.fun.fn_ret_ty, zero).ok();
    }
    backend.fun.terminated = true;
}

/// Lower a statement-position match. Patterns are tested first; once a pattern
/// matches, the guard (if any) is evaluated after binding the pattern names and
/// before the arm body. A false guard rejoins the next arm's condition chain.
fn emit_statement_match(
    backend: &mut LlvmBackend,
    out: &mut String,
    scrutinee: &Expr,
    arms: &[StmtMatchArm],
    guards: &[Option<Expr>],
    indent: &str,
) -> TypedRegister {
    backend.fun.invalidate_state_value_cache();
    let scrut = backend.emit_expr(out, scrutinee, indent);
    let counter = backend.fun.txn_counter;
    backend.fun.txn_counter += 1;
    let merge = format!(".smt_end_{}", counter);

    // Phase 1: pattern-condition chain. A matched pattern enters the arm block,
    // where bindings happen before the guard and body are emitted.
    for (i, arm) in arms.iter().enumerate() {
        let next = format!(".smt_next_{}_{}", counter, i);
        let mut cond: Option<String> = None;
        for pat in &arm.patterns {
            if matches!(
                pat,
                crate::ast::Pattern::Wildcard | crate::ast::Pattern::Binding(_)
            ) {
                cond = Some(format!("{}", backend.fun.gen_reg()));
                writeln!(
                    out,
                    "  {} = icmp eq i64 0, 0",
                    cond.as_deref().unwrap_or("")
                )
                .ok();
                break;
            }
            let c = backend.emit_pattern_condition(pat, &scrut.name, &scrut.ty, out, indent);
            cond = Some(match cond {
                None => c,
                Some(prev) => {
                    let r = backend.fun.gen_reg();
                    writeln!(out, "  {} = or i1 {}, {}", r, prev, c).ok();
                    format!("{}", r)
                }
            });
        }
        let body_label = format!(".smt_body_{}_{}", counter, i);
        let cond = cond.unwrap_or_else(|| {
            // Empty-pattern arm: treat as always-matching.
            let r = backend.fun.gen_reg();
            writeln!(out, "  {} = icmp eq i64 0, 0", r).ok();
            r
        });
        writeln!(
            out,
            "  br i1 {}, label %{}, label %{}",
            cond, body_label, next
        )
        .ok();
        writeln!(out, "{}:", next).ok();
        backend.fun.cur_block = Some(next.clone());
    }
    // No arm matched: fall through to the merge.
    writeln!(out, "  br label %{}", merge).ok();

    let saved_bindings = backend.fun.let_bindings.clone();
    let saved_bind_types = backend.fun.let_binding_types.clone();
    let saved_orig_types = backend.fun.let_original_types.clone();
    let saved_temps = backend.fun.last_val_temps.clone();
    let saved_temp_types = backend.fun.last_val_types.clone();

    // Phase 2: body blocks.
    for (i, arm) in arms.iter().enumerate() {
        backend.fun.invalidate_state_value_cache();
        let body_label = format!(".smt_body_{}_{}", counter, i);
        writeln!(out, "{}:", body_label).ok();
        backend.fun.cur_block = Some(body_label.clone());
        backend.fun.terminated = false;
        for p in &arm.patterns {
            backend.bind_pattern(p, &scrut.name, &scrut.ty, out, indent);
        }
        if let Some(Some(guard)) = guards.get(i) {
            let guard_reg = backend.emit_expr(out, guard, indent);
            let guard_i1 = guard_cond_i1(backend, out, indent, &guard_reg);
            let guarded_body = format!(".smt_guard_{}_{}", counter, i);
            let next = format!(".smt_next_{}_{}", counter, i);
            writeln!(
                out,
                "  br i1 {}, label %{}, label %{}",
                guard_i1, guarded_body, next
            )
            .ok();
            writeln!(out, "{}:", guarded_body).ok();
            backend.fun.cur_block = Some(guarded_body);
        }
        for statement in &arm.body {
            if backend.fun.terminated {
                break;
            }
            emit_statement(backend, out, statement, indent);
        }
        if !backend.fun.terminated {
            writeln!(out, "  br label %{}", merge).ok();
        }
    }

    backend.fun.let_bindings = saved_bindings;
    backend.fun.let_binding_types = saved_bind_types;
    backend.fun.let_original_types = saved_orig_types;
    backend.fun.last_val_temps = saved_temps;
    backend.fun.last_val_types = saved_temp_types;
    writeln!(out, "{}:", merge).ok();
    backend.fun.terminated = false;
    backend.fun.cur_block = Some(merge);
    backend.fun.invalidate_state_value_cache();
    TypedRegister {
        name: backend.fun.gen_reg(),
        ty: Type::void(),
    }
}

pub fn emit_statement(
    backend: &mut LlvmBackend,
    out: &mut String,
    stmt: &Statement,
    indent: &str,
) -> TypedRegister {
    if let Some(coverage) = &mut backend.hir_coverage {
        coverage.ast_statement_visits += 1;
    }
    match stmt {
        Statement::Let {
            name,
            names,
            ty,
            expr,
            modifiers,
            ..
        } => emit_let_statement(
            backend,
            out,
            indent,
            name,
            names,
            ty.as_ref(),
            modifiers,
            &LetValue::Ast(expr.as_ref()),
        ),
        Statement::Assign(lhs, rhs) => {
            emit_assign_statement(backend, out, indent, lhs, &AssignValue::Ast(rhs))
        }
        Statement::Expression(expr) => {
            // 2026-07-17: Discard: `<- &queue` → Expression(AddrOf(source)).
            // Pop from collection and discard the result.
            // 2026-07-20: Uses find_extract_strategy (reads OperatorDef from context).
            // 2026-08-01 (A10): member-bound ExtractFrom (op ExtractFrom: pop(#Rh))
            // dispatches to the self-bound member call first — the free-function
            // dispatch only applies to convention-based fn bindings.
            if let Expr::AddrOf(source) = expr {
                let strat = backend
                    .find_extract_strategy(source)
                    .or_else(|| backend.find_extract_strategy(expr));
                if let Some(op_def) = strat {
                    let op = op_def.clone();
                    if emit_strategy_member_call(backend, out, indent, source, &op, None, None)
                        .is_none()
                    {
                        emit_strategy_fn_call(backend, out, indent, source, &op, None, None);
                    }
                }
                TypedRegister {
                    name: backend.fun.gen_reg(),
                    ty: Type::void(),
                }
            } else if let Expr::Match(scrutinee, arms) = expr {
                backend.fun.invalidate_state_value_cache();
                // 2026-09-14 (rv64-finish plan): expression matches used as
                // statements must route through the statement-match path
                // (.smt_* blocks), not the expression-match path (boxing).
                // Keep the arm guards alongside the converted statement arms;
                // dropping them would silently take the first matching pattern.
                let stmt_arms: Vec<StmtMatchArm> = arms
                    .iter()
                    .map(|arm| StmtMatchArm {
                        patterns: vec![arm.pattern.clone()],
                        body: vec![Statement::Expression(*arm.body.clone())],
                    })
                    .collect();
                let guards: Vec<Option<Expr>> = arms.iter().map(|arm| arm.guard.clone()).collect();
                let reg = emit_statement_match(
                    backend,
                    out,
                    scrutinee.as_ref(),
                    &stmt_arms,
                    &guards,
                    indent,
                );
                backend.fun.invalidate_state_value_cache();
                reg
            } else {
                let reg = backend.emit_expr(out, expr, indent);
                // 2026-09-14 (machine-entry plan): expression-bodied defns
                // (`defn f() -> Int { expr; }` — no `term`) return the body's
                // value; the defn tail reads this register for its fallthrough
                // `ret`. Without the capture the tail emitted `ret 0` — every
                // shim in kernel_rv64 returned zero (addresses, mepc, cause).
                backend.fun.last_expr_reg = Some(reg.name.clone());
                backend.fun.last_expr_ty = Some(reg.ty.clone());
                reg
            }
        }
        Statement::FreeHint(name) => emit_free_hint(backend, out, indent, name),
        Statement::KeepHint(_) => {
            // 2026-08-01 (Phase 5): `keep x;` is a scheduler directive — no
            // runtime emission (it suppresses the auto-free at analysis time).
            TypedRegister {
                name: backend.fun.gen_reg(),
                ty: Type::void(),
            }
        }
        Statement::ArrowAssign {
            target,
            value,
            consume,
        } => {
            backend.fun.invalidate_state_value_cache();
            let ctx = ArrowAssignCtx {
                target: target.as_ref().map(|t| ArrowOperand::Ast(t.as_ref())),
                value: ArrowOperand::Ast(value.as_ref()),
                consume: *consume,
            };
            let reg = emit_arrow_assign_statement(backend, out, indent, &ctx);
            backend.fun.invalidate_state_value_cache();
            reg
        }
        // 2026-10-16 (tails plan §2): a defn-body tail is an
        // UNCONDITIONAL value return — `term <value>` emission (the P-gate
        // lives only on BARE `term;`). The parser scopes Tail to defn
        // bodies, so the callable-txn convergence path is unreachable here.
        Statement::Tail(e) => {
            return emit_statement(backend, out, &Statement::Term(Some(e.clone())), indent);
        }
        Statement::Term(val) => {
            // 2026-07-26: Phase 4 — webstack flush at term.
            // 2026-08-10: real update batch — each field the transaction wrote
            // (transition-graph write_set) is stored into @__web_flush_buf as a
            // {handle, value_ptr, value_len} record, then __web_flush_state is
            // called with the buffer + count. The JS shim applies the DOM
            // mutations synchronously before the transaction completes.
            // 2026-11-01: value terms finish here; bare terms finish only
            // when their post holds, through emit_bare_term_stop. Publishing
            // or cleaning up here for a bare term duplicates its commit and
            // exposes partial state when its post is still false.
            // Keep deferred cleanup at the same successful firing boundary.
            // 2026-11-03: a member return also preserves caller cleanup.
            // Retire this guard with unified inline return lowering.
            if val.is_some() && backend.fun.inline_member_exit.is_none() {
                emit_web_flush_batch(backend, out, indent);
            }
            if let Some(val) = val {
                let saved = begin_term_return_context(backend);
                // 2026-10-25: a list literal in return position has no
                // inferred collection witness at codegen. Construct it from
                // the declared return type instead of hitting the generic
                // expression emitter (applies to `protocol_array`'s empty arm).
                let returned_collection = if matches!(val, crate::ast::Expr::List(_)) {
                    backend.fun.item_return_type.clone().and_then(|ty| {
                        backend
                            .construct_local_collection(out, indent, &ty, val)
                            .map(|(value, _)| value)
                    })
                } else {
                    None
                };
                // 2026-12-23: a direct float literal returned from a
                // declared-width defn (`-> Double` / `-> Float64`) is encoded
                // at that width in one step. A compound return expression
                // keeps its own operand width, matching the declared-context
                // admission rule.
                let mut reg = match returned_collection {
                    Some(reg) => reg,
                    None => {
                        let return_ty = backend.fun.item_return_type.clone();
                        backend.fun.pending_float_width = None;
                        backend.prime_float_literal_width(return_ty.as_ref(), val);
                        let reg = backend.emit_expr(out, val, indent);
                        backend.fun.pending_float_width = None;
                        reg
                    }
                };
                // 2026-12-03 (#214): flush defers AFTER the boundary
                // expression's side effects (interpreter: eval value, then
                // run_body_once drains the defer stack). A pending defer keeps
                // the caller's frame alive across the boundary call, so cleanup
                // runs after the callee returns. A lowered self-tail loop has
                // already branched to its header — no frame exit here, and such
                // defns are excluded from loop lowering when they carry a defer.
                if backend.fun.inline_member_exit.is_none() && !backend.fun.tail_loop_backedge {
                    backend.flush_defer_cleanup(out, indent);
                }
                // 2026-10-23 (tail-loop lowering): a lowered recursive tail
                // has already emitted the loop backedge; it must not receive
                // a second `ret` terminator.
                emit_term_value_tail(backend, out, indent, reg, saved);
            } else {
                emit_bare_term_gate(backend, out, indent);
            }
            TypedRegister {
                name: backend.fun.gen_reg(),
                ty: Type::void(),
            }
        }

        Statement::EndProgram(val) => {
            // 2026-08-06 (endprogram plan): `endprogram` genuinely exits the
            // process (SPEC §11.5) — unlike `term`, which ends the transaction.
            // Emit the value's side effects (the print), then call the
            // runtime's `__exit` C fallback (briev_rt.c, runs atexit cleanup) or the
            // value's i64 result as the exit code (adapt_to_i64); the bare
            // form exits 0.
            // 2026-11-20 (wave-6 W6-1): defers registered in this block run
            // before the value's side effects — the same rule `term` uses
            // (flush at :423), so a defer next to an endprogram still runs
            // (the routing_service class: cleanup next to the exit).
            backend.flush_defer_cleanup(out, indent);
            if backend.ctx.webstack_enabled {
                emit_web_flush_batch(backend, out, indent);
            }
            let code = if let Some(v) = val {
                let reg = backend.emit_expr(out, v, indent);
                backend.adapt_to_i64(out, indent, &reg)
            } else {
                "0".to_string()
            };
            // 2026-11-04: this is the semantic process boundary, independent
            // of the selected exit provider. The region consumer drains owned
            // scopes after the value's side effects and before termination.
            // Retire this marker with structured lowered exit instructions.
            writeln!(out, "{}; briev.program_end", indent).ok();
            // 2026-09-09 (Family B): a pure-Briev exit_prog defn returns i64
            // (defns cannot be void); the C wrapper was void. Adapt the call
            // to whichever provider exists.
            // 2026-10-18 (state/plain inference fallout): pass the hidden
            // %state ONLY when exit_prog actually needs it. The
            // inference-first state/plain storage emits exit_prog PLAIN (its
            // body touches no state globals directly), but this call site
            // still blanket-passed %state — the status arg shifted into the
            // pointer slot and EVERY `endprogram` exited with
            // (state_ptr & 0xFF): tier1 fixtures failed with exit 24/232/200
            // garbage. `defn_takes_state` (2026-09-23) is the shared
            // call-site gate; this site was never migrated to it.
            if backend.ctx.defn_params.contains_key("exit_prog") {
                backend.emit_exit_prog_call(out, indent, &code);
            } else {
                writeln!(out, "{}call void @__exit(i64 {})", indent, code).ok();
            }
            // The process exit never returns — the terminator after it is
            // unreachable, but LLVM requires one.
            writeln!(out, "{}unreachable", indent).ok();
            backend.fun.terminated = true;
            TypedRegister {
                name: backend.fun.gen_reg(),
                ty: Type::void(),
            }
        }
        Statement::Guarded(cond, body) => {
            backend.fun.invalidate_state_value_cache();
            let cond_reg = backend.emit_expr(out, cond, indent);
            // 2026-08-22 (Phase 6b): last_val_temps are INTRA-GUARD values —
            // a register computed inside `when` A is not dominated by the
            // blocks of `when` B (a later `endprogram Print#(total_out)`
            // reusing guard A's temp emitted dominance-invalid IR). Scope
            // the cache to the guard: reads after the merge reload from the
            // state slot like any cross-block read. Same save/restore shape
            // as emit_member_body.
            let saved_lvt = backend.fun.last_val_temps.clone();
            let saved_lvt_types = backend.fun.last_val_types.clone();
            // labels need a counter without % prefix — gen_reg() returns %tN
            let label_n = backend.fun.txn_counter;
            backend.fun.txn_counter += 1;
            let then_lbl = format!("guard.then{}", label_n);
            let end_lbl = format!("guard.end{}", label_n);
            let cond_i1 = guard_cond_i1(backend, out, indent, &cond_reg);
            writeln!(
                out,
                "{}br i1 {}, label %{}, label %{}",
                indent, cond_i1, then_lbl, end_lbl
            )
            .ok();
            crate::proof_census::record_obligation(
                crate::proof_census::SiteKind::GuardBranch,
                "when-guard branch",
                &then_lbl,
                "",
            );
            writeln!(out, "{}{}:", indent, then_lbl).ok();
            backend.fun.terminated = false;
            backend.fun.guard_bindings.enter();
            for stmt in body {
                emit_statement(backend, out, stmt, indent);
            }
            backend.fun.leave_guard();
            backend.fun.last_val_temps = saved_lvt;
            backend.fun.last_val_types = saved_lvt_types;
            // 2026-08-04 (term-termination-diagnostics): REWRITTEN from the
            // 2026-07-19 "always emit br" version. That version was a
            // workaround: a value-form term!/term in a void txn set
            // terminated=true WITHOUT emitting a real LLVM terminator, so the
            // guard.thenN block dangled and the unconditional convergence
            // branch was required to produce valid IR — at the cost of
            // falling through past the term (interpreter divergence: TermReturn
            // unwinds the whole body, not just the guard). The void term path
            // now emits a real terminator (emit_stmt.rs value-form void arm),
            // so this convergence branch is emitted only when the body did NOT
            // terminate: the true path skips the rest of the txn body, the
            // false path continues at guard.endN.
            if !backend.fun.terminated {
                writeln!(out, "{}br label %{}", indent, end_lbl).ok();
            }
            writeln!(out, "{}{}:", indent, end_lbl).ok();
            // Reset so the false-path (guard condition not met) continues
            // emitting the rest of the body after guard.endN.
            backend.fun.terminated = false;
            // 2026-11-02: a recursive term in the true branch may emit a
            // tail-loop backedge. The false branch still reaches later terms;
            // it must not inherit that backedge and drop their return values.
            // Retire when each CFG edge carries its own termination state.
            backend.fun.tail_loop_backedge = false;
            // 2026-08-15 (coll grow-on-full): record the block the emitter is
            // now writing into. The countdown loop's latch phis key their body
            // predecessor on `fun.cur_block` (the FINAL block of the emitted
            // body) — a `when`-ended body must report its merge label, not the
            // loop body block, or the phi's predecessor list mismatches the
            // CFG (invalid IR; clang's LoopDeletionPass then crashes). The
            // countdown engine's own If/Guarded handlers already do this.
            backend.fun.cur_block = Some(end_lbl.clone());
            backend.fun.invalidate_state_value_cache();
            TypedRegister {
                name: backend.fun.gen_reg(),
                ty: Type::void(),
            }
        }
        Statement::Block(stmts) => {
            let mut last = TypedRegister {
                name: backend.fun.gen_reg(),
                ty: Type::void(),
            };
            for stmt in stmts {
                last = emit_statement(backend, out, stmt, indent);
            }
            last
        }
        Statement::Defer(body) => {
            // 2026-08-09 (Phase 10): register the cleanup body on the current
            // firing's defer stack; flush_defer_cleanup emits it LIFO before
            // every exit (term/rollback/fallthrough ret). No code is emitted
            // at the registration point — the cleanup runs later.
            // 2026-11-12 (H5 phase C): one unified HIR+AST stack; the AST
            // path lowers the body at registration and keeps the SOURCE body
            // so the flush splices a declining native child (LIFO order
            // across mixed HIR/AST emission is preserved).
            backend
                .fun
                .defer_bodies
                .push(super::context::DeferCleanupBody {
                    hir: crate::hir::lower_body_statements(body),
                    ast: body.clone(),
                });
            TypedRegister {
                name: backend.fun.gen_reg(),
                ty: Type::void(),
            }
        }
        Statement::SyncBlock(stmts) => {
            // 2026-09-08 (deprecation audit): `sync { }` is the LEGACY spelling
            // of `mutex { }` (lexer.rs "replaces the legacy sync {}"). It was
            // previously swallowed by the `_ =>` catch-all — the body silently
            // vanished. Emit it exactly like Mutex (a serial section emits
            // inline; sequential execution is the default). `sync<group>` is
            // the SEPARATE group-barrier modifier and is unaffected.
            let mut last = TypedRegister {
                name: backend.fun.gen_reg(),
                ty: Type::void(),
            };
            for stmt in stmts {
                last = emit_statement(backend, out, stmt, indent);
            }
            last
        }
        Statement::Mutex(stmts) => {
            // 2026-08-09 (Phase 10): `mutex` is a serial section — sequential
            // execution IS the default (a modifier must never be a speedup),
            // so the body emits inline with no added synchronization.
            let mut last = TypedRegister {
                name: backend.fun.gen_reg(),
                ty: Type::void(),
            };
            for stmt in stmts {
                last = emit_statement(backend, out, stmt, indent);
            }
            last
        }
        Statement::Rollback(_) => {
            // 2026-08-09 (Phase 10): deferred cleanup runs on rollback too —
            // the firing aborts but registered cleanup still executes.
            backend.flush_defer_cleanup(out, indent);
            // 2026-08-09: the ret type must match the function's return type
            // (a reactive txn is void; a value-returning defn returns its ty).
            if backend.fun.fn_ret_ty == "void" {
                writeln!(out, "{}ret void", indent).ok();
            } else {
                let zero = if backend.fun.fn_ret_ty == "float" || backend.fun.fn_ret_ty == "double"
                {
                    "0.0".to_string()
                } else if backend.fun.fn_ret_ty == "ptr" {
                    "null".to_string()
                } else {
                    "0".to_string()
                };
                writeln!(out, "{}ret {} {}", indent, backend.fun.fn_ret_ty, zero).ok();
            }
            backend.fun.terminated = true;
            TypedRegister {
                name: backend.fun.gen_reg(),
                ty: Type::void(),
            }
        }
        // 2026-08-17 (foreach break): `break;` — branch to the innermost
        // enclosing foreach's `end` label (search-until-found early exit).
        // Valid only inside a foreach body (the typechecker enforces it).
        Statement::Break => {
            match backend.fun.foreach_break_labels.last() {
                Some(label) => {
                    writeln!(out, "{}br label %{}", indent, label).ok();
                }
                None => {
                    panic!(
                        "'break' reached codegen with no enclosing foreach — \
                         the typechecker must reject this (BreakOutsideLoop)"
                    );
                }
            }
            backend.fun.terminated = true;
            TypedRegister {
                name: backend.fun.gen_reg(),
                ty: Type::void(),
            }
        }
        // 2026-08-07 (Phase 7): `foreach(item in iterable)` — the sole
        // iteration keyword (SPEC §11.4). This commit lowers ITERABLE
        // RANGES (`0..n` / `0..=n`) as a counted loop; collections (List /
        // Data / vector fields) are the interpreter reference today and a
        // codegen follow-up (hard error here, no silent wrongness).
        stmt @ Statement::Foreach {
            item,
            list,
            body,
            modifiers,
            ..
        } => {
            backend.fun.invalidate_state_value_cache();
            let mod_names: Vec<String> = modifiers.iter().map(|m| m.name.clone()).collect();
            emit_foreach_statement(
                backend,
                out,
                indent,
                ForeachMeta {
                    item,
                    list,
                    stmt,
                    modifiers: &mod_names,
                },
                ForeachBody::Ast(body),
            );
            backend.fun.invalidate_state_value_cache();
            TypedRegister {
                name: backend.fun.gen_reg(),
                ty: Type::void(),
            }
        }
        // 2026-12-09 (W6, plan 2026-12-09-hardware-closure-and-allocation.md):
        // `wait <e>;` — a timing gate. Spins until the condition is true.
        // For now, this emits a no-op (the condition is already true at the
        // point of execution). A proper wait loop requires restructuring the
        // block structure, which is a future enhancement.
        Statement::Wait(cond) => {
            // Evaluate the condition for observable side effects.
            backend.emit_expr(out, cond, indent);
            TypedRegister {
                name: backend.fun.gen_reg(),
                ty: Type::void(),
            }
        }
        Statement::Gate(cond) => {
            backend.fun.invalidate_state_value_cache();
            // 2026-07-26: Convergence gate — if cond is true, continue;
            // otherwise branch to convergence_target (the loop header for retry).
            let cond_reg = backend.emit_expr(out, cond, indent);
            let label_n = backend.fun.txn_counter;
            backend.fun.txn_counter += 1;
            let pass_lbl = format!("gate.pass{}", label_n);
            // 2026-07-30: In a defn (no convergence target), assertions that fail
            // trap via unreachable. In a txn, they branch back to the loop header.
            let has_convergence = backend.fun.convergence_target.is_some();
            let fail_target = if has_convergence {
                backend.fun.convergence_target.as_ref().unwrap().clone()
            } else {
                format!("gate.fail{}", label_n)
            };
            let cond_i1 = if cond_reg.ty == Type::bool_() {
                let b = backend.fun.gen_reg();
                writeln!(out, "{}{} = trunc i8 {} to i1", indent, b, cond_reg.name).ok();
                b
            } else {
                let i1_name = format!("%gi1_{}", label_n);
                writeln!(
                    out,
                    "{}{} = icmp ne i64 {}, 0",
                    indent, i1_name, cond_reg.name
                )
                .ok();
                i1_name
            };
            writeln!(
                out,
                "{0}br i1 {1}, label %{2}, label %{3}",
                indent, cond_i1, pass_lbl, fail_target
            )
            .ok();
            if !has_convergence {
                // Defn body: assertion failure traps via unreachable
                writeln!(out, "{}{}:", indent, fail_target).ok();
                writeln!(out, "{}  unreachable", indent).ok();
            }
            writeln!(out, "{}{}:", indent, pass_lbl).ok();
            backend.fun.terminated = false;
            backend.fun.invalidate_state_value_cache();
            TypedRegister {
                name: backend.fun.gen_reg(),
                ty: Type::void(),
            }
        }
        // 2026-08-13 (layout-keywords plan Phase 4): `trap;` — hardware abort
        // (SPEC §8.8). `@llvm.trap` is declared in emit_declares; the
        // `unreachable` terminator marks the rest of the block dead so later
        // statements (which LLVM verifies unreachable) are not emitted.
        Statement::Expect(_) => TypedRegister {
            name: backend.fun.gen_reg(),
            ty: Type::void(),
        },
        Statement::Trap => {
            crate::proof_census::record_obligation(
                crate::proof_census::SiteKind::Trap,
                "trap statement",
                "stmt.trap",
                "",
            );
            writeln!(out, "{}call void @llvm.trap()", indent).ok();
            writeln!(out, "{}unreachable", indent).ok();
            backend.fun.terminated = true;
            TypedRegister {
                name: backend.fun.gen_reg(),
                ty: Type::void(),
            }
        }
        // 2026-09-06 (halt slice): `halt;` — the bare-metal stop, trap's
        // deliberate sibling. The wait instruction is TARGET knowledge —
        // `wfi` only assembles on ARM/RISC-V (the same family dispatch the
        // assembler chain uses); an x86-triple build takes the trap abort
        // (loud, portable). The spin loop makes the halt survive spurious
        // wakeups (a bare `wfi` returns on the next interrupt); the
        // entry-branch pattern keeps the entry block predecessor-free.
        // Either way the rest of the block is dead.
        Statement::Halt => {
            let t = &backend.ctx.target_triple;
            let wait_family = ["arm", "thumb", "aarch64", "cortex", "riscv"]
                .iter()
                .any(|fam| t.contains(fam));
            if wait_family {
                let uid = backend.fun.txn_counter;
                backend.fun.txn_counter += 1;
                writeln!(out, "{}br label %halt_wait_{}", indent, uid).ok();
                writeln!(out, "halt_wait_{}:", uid).ok();
                writeln!(out, "  call void asm sideeffect \"wfi\", \"\"()").ok();
                writeln!(out, "  br label %halt_wait_{}", uid).ok();
            } else {
                writeln!(out, "{}call void @llvm.trap()", indent).ok();
            }
            writeln!(out, "{}unreachable", indent).ok();
            backend.fun.terminated = true;
            TypedRegister {
                name: backend.fun.gen_reg(),
                ty: Type::void(),
            }
        }
        // 2026-08-22 (Phase 8): yield; — a cancellation point. No-op in the
        // eager model; the concurrent scheduler replaces it with a suspend.
        Statement::Yield => TypedRegister {
            name: backend.fun.gen_reg(),
            ty: Type::void(),
        },
        // 2026-08-23 (SPEC §10.x): check — runtime assertion. Branches to
        // trap/rollback if the condition is false; falls through otherwise.
        Statement::Check(cond) => {
            // 2026-10-20 (ruling ii — plan 2026-10-19-contract-tiers-and-
            // regularity.md): check is STATIC-ONLY — the typechecker proves
            // it or rejects the program; a static-only check has no runtime
            // meaning, so this no-op is the CORRECT lowering (BUGS.md
            // finding #1 closes as by-design). The condition still flows
            // through the emitter so any emission side effects of its
            // subexpressions stay ordered; the register result is discarded.
            let cond_reg = backend.emit_expr(out, cond, indent);
            let cond_i1 = guard_cond_i1(backend, out, indent, &cond_reg);
            let noop = backend.fun.gen_reg();
            writeln!(out, "{}{} = add i64 0, 0", indent, noop).ok();
            TypedRegister {
                name: noop,
                ty: Type::void(),
            }
        }
        Statement::Match { expr, arms } => {
            backend.fun.invalidate_state_value_cache();
            let reg = emit_statement_match(backend, out, expr, arms, &[], indent);
            backend.fun.invalidate_state_value_cache();
            reg
        }
        // 2026-11-08 (P0 sibling audit): every remaining Statement variant is
        // a deliberate decision here — no silent wildcard. Compile-time /
        // analysis-only forms carry no runtime code (display, desugar,
        // transition-graph, and export-ABI handle them):
        //   - MetadataAssignment: compile-time metadata
        //   - InlineDefn: stage-block internals, stripped before codegen
        //   - TrgBinding: compile-time trigger wiring
        //   - Open: author-expressed disconnection (electronics analysis)
        // Executable forms without a lowering are rejected at the capability
        // gate (LLVM declares `inline_asm = false`; `Asm#` is the intrinsic).
        Statement::MetadataAssignment(..)
        | Statement::InlineDefn(_)
        | Statement::TrgBinding { .. }
        | Statement::Open(..)
        | Statement::InlineAsm { .. } => TypedRegister {
            name: backend.fun.gen_reg(),
            ty: Type::void(),
        },
    }
}

/// 2026-07-31 (A5): obj member `self` array-slot store — `data[i] = v` in a
/// member body. GEP self + slot offset + elem-size*idx, then store.
/// Flat guard clauses; returns false when the pattern does not apply.
fn emit_self_slot_array_store(
    backend: &mut LlvmBackend,
    out: &mut String,
    indent: &str,
    obj: &Expr,
    idx: &Expr,
    val: &TypedRegister,
) -> bool {
    let Some((self_type, self_ptr)) = backend.fun.self_binding.clone() else {
        return false;
    };
    let Expr::Identifier(sname) = obj else {
        return false;
    };
    let Some((_, s_ty)) = backend
        .ctx
        .struct_types
        .get(&self_type)
        .and_then(|f| f.iter().find(|(n, _)| n == sname))
    else {
        return false;
    };
    let Type::Vector(inner, dims) = s_ty.clone() else {
        return false;
    };
    if dims.len() != 1 {
        return false;
    }
    let offset = backend.lookup_field_offset(&self_type, sname);
    let array_ty = backend
        .vector_array_llvm_type(&Type::Vector(inner.clone(), dims))
        .unwrap_or_else(|| "i64".into());
    let elem_llvm = backend.array_element_llvm_type(&inner);
    let idx_reg = backend.emit_expr(out, idx, indent);
    let gep_idx = backend.gep_index(out, indent, &idx_reg);
    let base = backend.fun.gen_reg();
    writeln!(
        out,
        "{indent}{base} = getelementptr i8, ptr {self_ptr}, i64 {offset}"
    )
    .ok();
    let gep = backend.fun.gen_reg();
    writeln!(
        out,
        "{indent}{gep} = getelementptr {array_ty}, ptr {base}, i64 0, i64 {gep_idx}"
    )
    .ok();
    if backend.emit_non_scalar_store(out, indent, (&gep, &inner, &elem_llvm), val) {
        return true;
    }
    let store_val = backend.coerce_scalar_store_value(
        out,
        indent,
        super::helpers::ScalarStoreValue {
            val,
            want_ty: &inner,
            slot_llvm_ty: &elem_llvm,
        },
    );
    writeln!(
        out,
        "{}store {} {}, ptr {}",
        indent, elem_llvm, store_val, gep
    )
    .ok();
    true
}

/// 2026-07-31 (A4): Array state-field store — `f[i] = v` where `f` is a
/// single-dimension Vector state field. GEP into %State + scalar store.
/// Flat guard clauses; returns false when the pattern does not apply.
pub(super) fn emit_array_state_store(
    backend: &mut LlvmBackend,
    out: &mut String,
    indent: &str,
    obj: &Expr,
    idx: &Expr,
    val: &TypedRegister,
) -> bool {
    let Expr::Identifier(name) = obj else {
        return false;
    };
    if backend.fun.let_bindings.contains_key(name)
        || backend.fun.self_prefix.is_some()
        || backend.fun.self_binding.is_some()
    {
        return false;
    }
    let Some(&fidx) = backend.ctx.field_index_map.get(name) else {
        return false;
    };
    let Some(Type::Vector(inner, dims)) = backend.ctx.field_briev_types.get(fidx).cloned() else {
        return false;
    };
    if dims.len() != 1 {
        return false;
    }
    let field_ty = backend.ctx.field_types[fidx].clone();
    if !field_ty.starts_with('[') {
        return false;
    }
    let idx_reg = backend.emit_expr(out, idx, indent);
    let base = backend.emit_state_gep(out, indent, "f", "%state", fidx);
    // 2026-08-10: the index is i{int_bits} (i32 wasm32) — widen to i64 for the
    // GEP (LLVM GEP indices are i64). emit_expr::gep_index is a no-op on x86_64.
    let gep_idx = backend.gep_index(out, indent, &idx_reg);
    let elem = backend.fun.gen_reg();
    writeln!(
        out,
        "{}{} = getelementptr {}, ptr {}, i64 0, i64 {}",
        indent, elem, field_ty, base, gep_idx
    )
    .ok();
    let elem_llvm = backend.array_element_llvm_type(&inner);
    // 2026-11-03 (Proof 3 condition 2): an array state element outlives the
    // producing frame — own enum images before storing.
    let val = own_enum_for_state(backend, out, indent, &val.ty.clone(), val);
    if backend.emit_non_scalar_store(out, indent, (&elem, &inner, &elem_llvm), &val) {
        return true;
    }
    let store_val = backend.coerce_scalar_store_value(
        out,
        indent,
        super::helpers::ScalarStoreValue {
            val: &val,
            want_ty: &inner,
            slot_llvm_ty: &elem_llvm,
        },
    );
    writeln!(
        out,
        "{}store {} {}, ptr {}",
        indent, elem_llvm, store_val, elem
    )
    .ok();
    true
}

/// 2026-07-31 (A6): `<-` dispatch onto an obj MEMBER binding
/// (`op InsertAt: push(#Lh, #Rh)` on an obj). Emits a self-bound member call
/// (receiver + value register) instead of the free-function marker dispatch.
/// Flat guard clauses; returns false when the pattern does not apply.
/// 2026-11-09 (H5 seam refactor): name-based strategy call description.
pub(super) struct StrategyCall<'a> {
    pub recv: &'a str,
    pub op: &'a crate::ast::top::OperatorDef,
    pub value: Option<&'a str>,
    /// 2026-11-12 (coll Float fix): the pushed value's Briev type. The old
    /// convention stamped every value arg `Type::int()`, so Float elements
    /// were bits-boxed and then re-materialized with sitofp — the stored
    /// "float" was the bit pattern as a number (List<Float> push/index
    /// BUGS.md entry). The real type lets both dispatch paths bind the arg
    /// honestly (Float stays a float register end-to-end).
    pub value_ty: Option<&'a Type>,
}

pub(super) fn emit_strategy_member_call(
    backend: &mut LlvmBackend,
    out: &mut String,
    indent: &str,
    target: &Expr,
    op_def: &crate::ast::top::OperatorDef,
    value: Option<&str>,
    value_ty: Option<&Type>,
) -> Option<String> {
    let recv = match target {
        Expr::AddrOf(inner) => (**inner).clone(),
        _ => target.clone(),
    };
    let Expr::Identifier(recv_name) = &recv else {
        return None;
    };
    emit_strategy_member_call_name(
        backend,
        out,
        indent,
        &StrategyCall {
            recv: recv_name,
            op: op_def,
            value,
            value_ty,
        },
    )
}

/// 2026-11-09 (H5 seam refactor): name-based member dispatch (HIR arrow path).
fn emit_strategy_member_call_name(
    backend: &mut LlvmBackend,
    out: &mut String,
    indent: &str,
    call: &StrategyCall<'_>,
) -> Option<String> {
    let StrategyCall {
        recv: recv_name,
        op: op_def,
        value,
        ..
    } = *call;
    let fn_name = match op_def.impl_args.as_ref() {
        Some(crate::ast::PropertyValue::Identifier(s)) => s.clone(),
        Some(crate::ast::PropertyValue::List(items)) => match items.first() {
            Some(crate::ast::PropertyValue::Identifier(f)) => f.clone(),
            _ => return None,
        },
        _ => return None,
    };
    // 2026-08-12 (Iterable protocol): a LOCAL collection receiver
    // (`let ys: List<Int> = []; &ys <- 10`) resolves its type from the local
    // binding, not just a state field. 2026-08-18 (Phase C): a pooled
    // member-field receiver (`items`, slot `PiggyBank.items`) resolves through
    // the self prefix; the shared base-name resolver handles both plus the
    // `Vector([Anonymous(1)])` column-type wrapper.
    let type_name = backend.collection_base_type_name(recv_name)?;
    let members = backend
        .ctx
        .obj_members
        .get(&type_name)
        .cloned()
        .unwrap_or_default();
    let member = members
        .iter()
        .find(|m| member_briev_name(m) == fn_name.as_str())
        .cloned();
    let Some(member) = member else {
        return None;
    };
    // Emit the receiver (the struct address) and pass the value register.
    // 2026-08-18 (Phase D, PiggyBank): a POOLED INSTANCE receiver (`piggy <-
    // 1` on `let piggy: PiggyBank<Int> = 0`) has no top-level slot — emitting
    // the identifier resolves a bogus `@piggy` global. Mirror emit_method_call:
    // resolve the instance prefix and use a dummy receiver register (the member
    // body addresses the pool columns via the prefix), never the identifier.
    let recv_tmp = backend.fun.gen_reg();
    let recv_reg = if let Some((prefix, _row)) = backend.instance_prefix_for(recv_name) {
        writeln!(out, "{}{} = add i64 0, 0", indent, recv_tmp).ok();
        crate::backend::llvm::TypedRegister {
            name: recv_tmp,
            ty: crate::ast::Type::Custom(
                backend
                    .ctx
                    .obj_instance_inits
                    .get(&prefix)
                    .map(|(b, _)| b.clone())
                    .unwrap_or_else(|| prefix.clone()),
            ),
        }
    } else {
        backend.emit_expr_inner(
            out,
            &recv_tmp,
            &Expr::Identifier(recv_name.to_string()),
            indent,
        )
    };
    let mut arg_regs: Vec<(String, Type)> = Vec::new();
    if let Some(vreg) = value {
        arg_regs.push((
            vreg.to_string(),
            call.value_ty.cloned().unwrap_or(Type::int()),
        ));
    }
    let out_tmp = backend.fun.gen_reg();
    // 2026-08-01 (A10): resolve the mono key for a generic receiver
    // (`Stack<Int, 256>`) — the generic base layout (`data: T[N]`) computes
    // degenerate self-slot offsets (len at 0). The Init path already resolves
    // the mono key; the member-call path must too, or the push's self-slot
    // GEPs (data[len], len = len + 1) write to the wrong offsets.
    let self_key = backend
        .resolve_obj_key(&recv_reg.ty)
        .unwrap_or_else(|| type_name.clone());
    // 2026-08-01: the member body's RETURNED register is the result (a defn/
    // txn member's `term` value); emit_member_body ignores `out_tmp` and
    // returns member_result. Side-effect members (push/pop without a term
    // result) return a fresh void register — fine for discards.
    let result_reg = backend.emit_member_body(
        out,
        &out_tmp,
        crate::backend::llvm::emit_expr::MemberInvocation {
            recv_reg: &recv_reg,
            type_name: &self_key,
            member: &member,
            arg_regs: &arg_regs,
            prefix: backend.unpacked_instance_prefix(recv_name),
        },
        indent,
    );
    Some(result_reg.name)
}

/// Resolve a strategy property value to a function name and argument markers,
/// compute the handle (pointer to the collection storage), and emit a
/// generic call @fn_name(arg1, arg2, ...) where args are resolved from markers.
/// 2026-07-18: Generic dispatch — no hardcoded function names.
/// 2026-07-20: Handle both generic state-field types (via field_index_map) and
///   let-binding slots. Any type declaring InsertAt/ExtractFrom in operator_defs
///   gets the same <- behavior.
/// Supports: PropertyValue::Identifier("ring_push") for convention-based dispatch,
///   and PropertyValue::List([Identifier("ring_push"), HashL, HashR]) for
///   explicit marker-based dispatch like InsertAt <~ ring_push(#Lh, #Rh).
pub(super) fn emit_strategy_fn_call(
    backend: &mut LlvmBackend,
    out: &mut String,
    indent: &str,
    target: &Expr,
    op_def: &crate::ast::top::OperatorDef,
    value: Option<&str>,
    value_ty: Option<&Type>,
) -> Option<String> {
    emit_strategy_fn_call_name(
        backend,
        out,
        indent,
        &StrategyCall {
            recv: target.as_var_name()?,
            op: op_def,
            value,
            value_ty,
        },
    )
}

/// 2026-11-09 (H5 seam refactor): name-based free-function dispatch.
fn emit_strategy_fn_call_name(
    backend: &mut LlvmBackend,
    out: &mut String,
    indent: &str,
    call: &StrategyCall<'_>,
) -> Option<String> {
    let StrategyCall {
        recv: var_name,
        op: op_def,
        value,
        value_ty,
    } = *call;
    let pv = op_def.impl_args.as_ref()?;
    let (fn_name, markers): (&str, &[crate::ast::PropertyValue]) = match pv {
        crate::ast::PropertyValue::Identifier(s) => {
            const EMPTY: &[crate::ast::PropertyValue] = &[];
            (s.as_str(), EMPTY)
        }
        crate::ast::PropertyValue::List(items) => {
            let fn_ident = match items.first()? {
                crate::ast::PropertyValue::Identifier(f) => f.as_str(),
                _ => return None,
            };
            (fn_ident, &items[1..])
        }
        _ => return None,
    };

    // 2026-07-20: Compute handle as ptrtoint of the variable's storage location.
    // Derive the handle from the state field or let-binding alloca.
    // 2026-08-14 (ringbuf_inline removed): the inline `_data`-field special case
    // is gone — collection state fields carry the struct handle directly.
    let handle = if let Some(&idx) = backend.ctx.field_index_map.get(var_name) {
        let gep = backend.emit_state_gep(out, indent, "hnd", "%state", idx);
        let h = backend.fun.gen_reg();
        writeln!(out, "{}{} = ptrtoint ptr {} to i64", indent, h, gep).ok();
        h
    } else if let Some(slot) = backend.fun.let_bindings.get(var_name).cloned() {
        // Let-binding — use alloca pointer address as handle.
        let h = backend.fun.gen_reg();
        writeln!(out, "{}{} = ptrtoint ptr {} to i64", indent, h, slot).ok();
        h
    } else {
        return None; // No storage location found — can't compute handle
    };

    // Resolve markers to argument registers. Convention-based dispatch (no markers)
    // passes (handle, value) for push and (handle) for pop. Marker-based dispatch
    // resolves each marker to the corresponding register.
    let args: Vec<String> = if markers.is_empty() {
        // Convention-based: push = (handle, value), pop = (handle)
        match value {
            Some(val) => vec![handle.clone(), val.to_string()],
            None => vec![handle.clone()],
        }
    } else {
        // Marker-based: resolve #Lh, #Rh, #T to actual registers
        markers
            .iter()
            .map(|m| match m {
                crate::ast::PropertyValue::HashL => handle.clone(),
                crate::ast::PropertyValue::HashR => {
                    value.map(|v| v.to_string()).unwrap_or(handle.clone())
                }
                crate::ast::PropertyValue::HashT => "1".to_string(), // placeholder — element type
                _ => handle.clone(),
            })
            .collect()
    };

    // 2026-08-01: the free-function convention boxes every argument to i64
    // (the handle is a ptrtoint'd address; the pushed value is the boxed
    // register). Each arg must carry its LLVM type or the call is malformed
    // (`call i64 @pop(%t39)` — LLVM requires `i64 %t39`).
    // 2026-11-12 (coll Float fix): the value arg keeps its real LLVM width
    // when the caller supplied one — the synth push defn's param is the
    // element type, so a Float element takes `float %reg`, not the i64
    // bits-box (which the callee would sitofp).
    let val_llvm = value_ty.map(|t| backend.llvm_type(t));
    let typed_args: Vec<String> = args
        .iter()
        .enumerate()
        .map(|(i, a)| {
            let t = if i == 1 {
                val_llvm.clone().unwrap_or_else(|| "i64".to_string())
            } else {
                "i64".to_string()
            };
            format!("{} {}", t, a)
        })
        .collect();
    let args_str = typed_args.join(", ");
    let result = backend.fun.gen_reg();
    writeln!(
        out,
        "{}{} = call i64 @{}({})",
        indent, result, fn_name, args_str
    )
    .ok();
    Some(result)
}

/// 2026-08-01 (Phase 3): store an extracted/popped arrow result into the target
/// — a local binding (alloca) or a state field. Mirrors the Assign-arm pop store.
fn emit_arrow_store(
    backend: &mut LlvmBackend,
    out: &mut String,
    indent: &str,
    target: &crate::ast::Expr,
    result: &str,
) {
    let crate::ast::Expr::Identifier(name) = target else {
        return;
    };
    emit_arrow_store_name(backend, out, indent, name, result);
}

/// 2026-11-09 (H5 seam refactor): store by target name (HIR arrow path).
fn emit_arrow_store_name(
    backend: &mut LlvmBackend,
    out: &mut String,
    indent: &str,
    name: &str,
    result: &str,
) {
    let slot_bound = backend.fun.let_bindings.get(name).cloned();
    if let Some(reg) = slot_bound {
        // 2026-08-18 (Phase D, PiggyBank): a local bound to a VALUE register
        // (`let all: List<Int> = []; all ~<- piggy`) must REBIND to the extract
        // result, never `store i64 …, ptr <value-reg>` (a store into a value
        // is invalid IR). Only alloca/param-slot bindings store in place —
        // their address is the persistent slot.
        if is_persistent_slot(backend, &reg) {
            // 2026-11-28 (RC1): the slot's DECLARED type rules the store — an
            // i32 binding alloca on wasm32 took `store i64 <i32 record>`
            // (the piggybank member-exit failure). Adapt via the record.
            let slot_ty = backend
                .fun
                .let_binding_types
                .get(name)
                .map(|t| backend.llvm_type(t))
                .unwrap_or_else(|| "i64".to_string());
            let adapted = backend.adapt_emitted_to_width(out, indent, result, &slot_ty);
            writeln!(out, "{}store {} {}, ptr {}", indent, slot_ty, adapted, reg).ok();
        } else {
            backend
                .fun
                .let_bindings
                .insert(name.to_string(), result.to_string());
        }
        return;
    }
    if backend.ctx.field_index_map.contains_key(name) {
        backend.emit_state_store_i64(out, indent, name, result);
        return;
    }
    if let Some((prefix, row_reg)) = backend.fun.self_prefix.clone() {
        // 2026-08-18 (Phase C): an extract into a pooled member-field target
        // stores through the instance column (`{prefix}.{name}`).
        let slot = format!("{}.{}", prefix, name);
        let val = TypedRegister {
            name: result.to_string(),
            ty: crate::ast::Type::int(),
        };
        emit_state_store_self_slot(backend, out, indent, &slot, &row_reg, &val);
    }
}

/// 2026-08-18 (Phase D): a local binding whose register is a REAL slot (a
/// stack alloca or a param slot) — stores through it persist. A plain VALUE
/// register has no address; the arrow rebinds it instead.
fn is_persistent_slot(backend: &LlvmBackend, reg: &str) -> bool {
    backend.fun.let_binding_allocas.contains(reg)
        || backend.fun.param_slots.values().any(|s| s == reg)
}

/// 2026-08-18 (Phase C, BUGS.md member-field arrow): store a value into a
/// POOLED member-field slot (`{prefix}.{name}`). Mirrors the Assign arm's
/// pooled-column store: GEP into the column element — the column type is an
/// aggregate (`[N x i64]`), never stored as a whole. Heap-backed columns load
/// the buffer address from the slot first. The value is stored at the
/// element's native type, boxed via adapt_to_i64 when it doesn't match.
fn emit_state_store_self_slot(
    backend: &mut LlvmBackend,
    out: &mut String,
    indent: &str,
    slot: &str,
    row_reg: &str,
    val: &TypedRegister,
) {
    let Some(&idx) = backend.ctx.field_index_map.get(slot) else {
        return;
    };
    let (gep, elem_ty) = if let Some(elem_ty) = backend.ctx.heap_columns.get(&idx).cloned() {
        let base = backend.emit_state_gep(out, indent, "m", "%state", idx);
        let addr = backend.fun.gen_reg();
        writeln!(out, "{}{} = load i64, ptr {}", indent, addr, base).ok();
        let buf = backend.fun.gen_reg();
        backend.inttoptr_word(out, indent, &buf, &addr.to_string());
        let row = backend.fun.gen_reg();
        writeln!(
            out,
            "{}{} = getelementptr {}, ptr {}, i64 {}",
            indent, row, elem_ty, buf, row_reg
        )
        .ok();
        (row, elem_ty)
    } else {
        let base = backend.emit_state_gep(out, indent, "m", "%state", idx);
        let gep = backend.fun.gen_reg();
        let col_ty = backend.ctx.field_types[idx].clone();
        writeln!(
            out,
            "{}{} = getelementptr {}, ptr {}, i64 0, i64 {}",
            indent, gep, col_ty, base, row_reg
        )
        .ok();
        (gep, "i64".to_string())
    };
    // 2026-11-03 (Proof 3 condition 2): a pooled state column outlives the
    // producing frame — own enum images before storing.
    let owned_val;
    let val: &TypedRegister = match backend.ctx.field_briev_types.get(idx).cloned() {
        Some(ty) => {
            owned_val = own_enum_for_state(backend, out, indent, &ty, val);
            &owned_val
        }
        None => val,
    };
    if backend.llvm_type(&val.ty) == elem_ty {
        writeln!(out, "{}store {} {}, ptr {}", indent, elem_ty, val.name, gep).ok();
    } else {
        let boxed = backend.adapt_to_i64(out, indent, val);
        writeln!(out, "{}store i64 {}, ptr {}", indent, boxed, gep).ok();
    }
}

/// 2026-08-01 (Phase 3): the plain-copy arrow (`dest <- src` when neither side
/// has a collection op binding) — store the value into the local/field.
fn emit_arrow_store_local(
    backend: &mut LlvmBackend,
    out: &mut String,
    indent: &str,
    name: &str,
    val: &TypedRegister,
) {
    if let Some(reg) = backend.fun.let_bindings.get(name).cloned() {
        // 2026-12-18 (#309): the destination's declared type drives value
        // semantics (Int -> Float is sitofp), not the RHS's emitted type.
        let val = backend
            .fun
            .let_binding_types
            .get(name)
            .cloned()
            .map(|ty| backend.coerce_register_value(out, indent, val, &ty))
            .unwrap_or_else(|| val.clone());
        // 2026-08-18 (Phase D): same rebind rule as emit_arrow_store — a
        // value-register local rebinds (SSA); an alloca/param slot stores.
        if is_persistent_slot(backend, &reg) {
            let store_ty = backend.llvm_type(&val.ty);
            writeln!(
                out,
                "{}store {} {}, ptr {}",
                indent, store_ty, val.name, reg
            )
            .ok();
        } else {
            backend
                .fun
                .let_bindings
                .insert(name.to_string(), val.name.clone());
        }
        return;
    }
    if backend.ctx.field_index_map.contains_key(name) {
        let fidx = *backend.ctx.field_index_map.get(name).unwrap();
        let fty = backend
            .ctx
            .field_types
            .get(fidx)
            .cloned()
            .unwrap_or_else(|| "i64".to_string());
        // 2026-11-03 (Proof 3 condition 2): a state field outlives the
        // producing frame — own enum images before storing.
        let target_ty = backend
            .ctx
            .field_briev_types
            .get(fidx)
            .cloned()
            .unwrap_or_else(|| val.ty.clone());
        let owned = own_enum_for_state(backend, out, indent, &target_ty, val);
        let store_val = backend.coerce_scalar_store_value(
            out,
            indent,
            super::helpers::ScalarStoreValue {
                val: &owned,
                want_ty: &target_ty,
                slot_llvm_ty: &fty,
            },
        );
        backend.emit_state_store_i64(out, indent, name, &store_val);
        return;
    }
    if let Some((prefix, row_reg)) = backend.fun.self_prefix.clone() {
        // 2026-08-18 (Phase C): a bare member name in a pooled member body
        // writes through the instance column (`{prefix}.{name}`), mirroring
        // the strategy-lookup resolution in lookup_strategy_type_name.
        let slot = format!("{}.{}", prefix, name);
        emit_state_store_self_slot(backend, out, indent, &slot, &row_reg, val);
    }
}

/// 2026-08-01 (Phase 3): destroy a consumed operand's backing storage. The
/// value is emitted once (its register is the collection's handle) and freed
/// via the allocation-strategy-aware `emit_destroy_register`. A value whose
/// identifier is not resolvable is a no-op — no backing to free anyway.

/// 2026-11-05 (H4 slice D): shared Term return-context setup — both the AST
/// arm and the HIR native arm enter the enum/object return context before
/// emitting the term value. Undo: inline back into the `Term` arm.
pub(crate) fn begin_term_return_context(backend: &mut LlvmBackend) -> (bool, Option<Type>, bool) {
    let saved_enum_ret = backend.fun.enum_return_context;
    let saved_expected_enum = backend.fun.expected_enum_type.clone();
    let saved_object_ret = backend.fun.object_return_context;
    backend.fun.object_return_context = backend.fun.object_out_slot.is_some();
    let returns_enum = backend
        .fun
        .item_return_type
        .as_ref()
        .map(|t| backend.is_enum_type_name(type_bare_name(t)))
        .unwrap_or(false);
    backend.fun.enum_return_context = backend.fun.enum_out_slot.is_some() || returns_enum;
    if let Some(t) = backend.fun.item_return_type.clone() {
        if backend.is_enum_type_name(type_bare_name(&t)) {
            backend.fun.expected_enum_type = Some(t);
        }
    }
    (saved_enum_ret, saved_expected_enum, saved_object_ret)
}

/// 2026-11-05 (H4 slice D): the AST Term tail (everything after the value
/// register exists), extracted verbatim so the HIR native arm shares ONE
/// implementation. Undo: inline back into emit_statement's `Term` arm.
pub(crate) fn emit_term_value_tail(
    backend: &mut LlvmBackend,
    out: &mut String,
    indent: &str,
    mut reg: TypedRegister,
    saved: (bool, Option<Type>, bool),
) {
    let saved_enum_ret = saved.0;
    let saved_expected_enum = saved.1;
    let saved_object_ret = saved.2;
    if backend.fun.tail_loop_backedge {
        backend.fun.enum_return_context = saved_enum_ret;
        backend.fun.expected_enum_type = saved_expected_enum;
        backend.fun.object_return_context = saved_object_ret;
        return;
    }
    // 2026-11-16 (M2 tail-loop owned destruction): a lowered tail loop that
    // exits here drops its last loop-carried owned value unless the base case
    // hands it to the caller. Emitted before the `ret` so the released handle
    // is never the value being returned (the frontend only licenses an exit
    // release when the base case does not mention that parameter).
    backend.emit_tail_owned_exit_release(out, indent, &reg.name);
    backend.fun.enum_return_context = saved_enum_ret;
    backend.fun.expected_enum_type = saved_expected_enum;
    backend.fun.object_return_context = saved_object_ret;
    // 2026-08-01 (C3): a boxed Float param returned from a defn
    // (`term v`) is an i64 handle — unbox through the float cache so
    // `ret float` receives the actual float, not the handle.
    if let Some(cached) = backend.fun.reg_float_cache.get(&reg.name).cloned() {
        reg = TypedRegister {
            name: cached,
            ty: reg.ty.clone(),
        };
    }
    // 2026-08-01 (D3): a defn MEMBER's `term <expr>` records its
    // value register so emit_member_body can return it (callable
    // txns use callable_txn_result; standalone defns use `ret`).
    // 2026-08-07 (object instance pools): an UNPACKED member body
    // has self_binding = None (the self is the prefix) — the
    // self_prefix path must record member_result too.
    if (backend.fun.self_binding.is_some() || backend.fun.self_prefix.is_some())
        && backend.fun.callable_txn_result.is_none()
    {
        backend.fun.member_result = Some((reg.name.clone(), reg.ty.clone()));
    }
    if backend.fun.callable_txn_result.is_some() {
        // 2026-07-18: In a callable txn, term stores to %result and
        // branches to post (convergence loop). The 'ret' is at done:.
        // The value lands at the declared result width through the shared
        // return-value lane (issue #204: a boxed `Bool` parameter is the
        // promoted i64 word while the result slot is i8).
        let store_name = backend.land_return_value(out, indent, &reg);
        if let Some(ref result_slot) = backend.fun.callable_txn_result {
            writeln!(
                out,
                "{}store {} {}, ptr {}",
                indent, backend.fun.fn_ret_ty, store_name, result_slot
            )
            .ok();
        }
        if let Some(ref post_label) = backend.fun.callable_txn_post_label {
            writeln!(out, "{}br label %{}", indent, post_label).ok();
        }
        backend.fun.terminated = true;
    // 2026-11-17 (issue #8): a value-form `term <val>` in the SSA reactor
    // main (a `node` body) is NOT a function return — the reactor main is
    // `define i32 @main` and has no return value. The SSA loop sets
    // `void_txn_abort_label` to the current txn's `.ssn_<name>` next-txn
    // label precisely so a terminating term skips the rest of THIS body
    // (interpreter TermReturn, src/interpreter/eval.rs). This arm MUST be
    // checked before `fn_ret_ty != "void"`: the reactor main carries
    // `fn_ret_ty = "i64"` (Int width), so that arm previously emitted
    // `ret i64 <val>` into `define i32 @main` — invalid IR (probe: a node
    // body `when x == 1 { term Print#(1); }; term Print#(2);` failed
    // `opt -verify` with "value doesn't match function result type
    // 'i32'"). Callable txns/defns are handled by the first arm
    // (`callable_txn_result`), and the member arm below is unaffected —
    // inlined members have no `void_txn_abort_label`. Undo: restore the
    // `fn_ret_ty` arm's original position (delete this arm + the next).
    } else if backend.fun.void_txn_abort_label.is_some()
        && backend.fun.self_binding.is_none()
        && backend.fun.self_prefix.is_none()
    {
        // 2026-11-18 (dyn dispatch regression): this guard must NOT catch an
        // INLINED member body. When a member's `term <val>` runs inlined
        // inside the SSA reactor main, `void_txn_abort_label` is set (by the
        // enclosing node's body loop) AND `member_result` is set (above). The
        // member's term must fall through to the member arm, which emits NO
        // terminator — the member's value register is taken by
        // `emit_member_body` (the dyn dispatch's value phi: `member.exit.t*` →
        // the caller's `%t = phi [...member.exit...]`). Branching to
        // `.ssn_<name>` here instead DROPS the computed value, so the caller
        // sees a phi input that never materialised — and, for a `dyn` list,
        // the dispatch switch misses its cases and hits the default arm
        // (`dynswd_N`: `call void @llvm.trap()`). `self_binding`/`self_prefix`
        // are the discriminators: a genuine reactor-main value-term has
        // neither (the node body has no `self`); an inlined member has one.
        // The bare `term;` (convergence checkpoint) never reaches here — it
        // goes through `emit_bare_term_gate`. Undo: delete this arm + its
        // comment; the original `fn_ret_ty` order returns (and issue #8's
        // `ret i64` into `define i32 @main` returns with it).
        // The value's side effects (e.g. `Print#`) were already emitted by
        // `emit_expr` above; branch to the next-txn label to skip the rest
        // of this firing's body. No `ret` — the reactor main is not
        // callable.
        let abort = backend.fun.void_txn_abort_label.as_ref().unwrap().clone();
        writeln!(out, "{}br label %{}", indent, abort).ok();
        backend.fun.terminated = true;
    } else if backend.fun.member_result.is_some() {
        // 2026-08-04 (term-termination-diagnostics): INLINED member
        // body (emit_member_body -> emit_statement_sequence): this
        // `term <val>` is the member's return value, captured above
        // in member_result and taken by emit_member_body. It is NOT
        // a control-flow exit of the enclosing function — emitting
        // `ret void` here broke the countdown loop (queue_drain's
        // `<- queue` pop): the loop emitter keeps emitting after the
        // ret, producing invalid IR ("value doesn't match function
        // result type 'i32'"). 2026-08-12 (slice 4): check BEFORE
        // `fn_ret_ty != "void"` — an inlined member inside a
        // NON-VOID function (a `__view_items_<field>` materializer
        // returns i32) previously hit the standalone-ret branch and
        // terminated the enclosing function after the member's term.
        // Emit no terminator and leave `terminated` unchanged so the
        // enclosing body continues.
    } else if backend.fun.fn_ret_ty != "void" {
        // 2026-10-29: retain every enum image at the ABI edge.
        // Narrowing the copy to identifier terms restored a real
        // server regression: call/match results can also expose
        // frame-owned storage. The retain helper still skips an
        // exact caller-slot alias, but unknown ownership is copied.
        // PERF(ws_frame): known 2.48x baseline regression; the
        // by-value/ownership-proved enum ABI is the durable fix.
        let reg = backend.retain_enum_return(out, indent, &reg);
        // 2026-07-26: Use the ACTUAL emitted width, not `llvm_type(reg.ty)`
        // and not a hardcoded "i64". Frgn calls may return ptr (for
        // String/Data in C ABI); a boxed `Bool` parameter is the promoted i64
        // word while `llvm_type(Bool)` is the i8 return ABI (issue #204).
        let final_name = backend.land_return_value(out, indent, &reg);
        writeln!(
            out,
            "{}ret {} {}",
            indent, backend.fun.fn_ret_ty, final_name
        )
        .ok();
        backend.fun.terminated = true;
    } else if backend.fun.member_result.is_some() {
        // 2026-08-04 (term-termination-diagnostics): INLINED member
        // body (emit_member_body -> emit_statement_sequence): this
        // `term <val>` is the member's return value, captured above
        // in member_result and taken by emit_member_body. It is NOT
        // a control-flow exit of the enclosing function — emitting
        // `ret void` here broke the countdown loop (queue_drain's
        // `<- queue` pop): the loop emitter keeps emitting after the
        // ret, producing invalid IR ("value doesn't match function
        // result type 'i32'"). Emit no terminator and leave
        // `terminated` unchanged so the enclosing body continues,
        // matching the interpreter's member-call frame semantics.
    } else {
        // 2026-08-04 (term-termination-diagnostics): a value-form
        // `term <val>`/`term! <val>` in a void function unwinds the
        // transaction body (interpreter TermReturn in
        // src/interpreter/eval.rs:646-657). Emit a REAL terminator:
        // in the SSA main loop, branch to the current txn's
        // next-txn label (skipping the rest of THIS txn's body); in
        // per-txn void functions, return. Without a real terminator
        // the guard.thenN / body block was left dangling whenever
        // the Guarded handler skipped its convergence branch.
        if let Some(ref abort) = backend.fun.void_txn_abort_label {
            writeln!(out, "{}br label %{}", indent, abort).ok();
        } else {
            writeln!(out, "{}ret void", indent).ok();
        }
        backend.fun.terminated = true;
    }
}

/// 2026-11-05 (H4 slice D): the P-gated bare-term path, extracted verbatim.
/// Undo: inline back into emit_statement's `Term` arm.
pub(crate) fn emit_bare_term_gate(backend: &mut LlvmBackend, out: &mut String, indent: &str) {
    // 2026-10-16 (term-semantics plan §1): bare `term;` is
    // P-gated — evaluate the enclosing item's post AT the term
    // site: met → stop (emit_bare_term_stop), unmet → continue
    // (no branch; the body keeps emitting). No post → trivially
    // met → unconditional stop. Mirrors the interpreter's
    // lower_bare_terms + TermReturn (Rule 5). (The 2026-08-04
    // "bare term is a no-op" behaviour is superseded — it
    // livelocked txns whose post only the skipped tail could
    // satisfy, and the backend/interpreter disagreed on defn
    // guards; BUGS.md divergence entry.)
    let post_trivial = match &backend.fun.item_post {
        None | Some(Expr::Bool(true)) => true,
        Some(_) => false,
    };
    if post_trivial {
        emit_bare_term_stop(backend, out, indent);
    } else {
        let post = backend.fun.item_post.clone().expect("post");
        let reg = backend.emit_expr(out, &post, indent);
        let pi1 = guard_cond_i1(backend, out, indent, &reg);
        let n = backend.fun.txn_counter;
        backend.fun.txn_counter += 1;
        let met = format!("term.met{}", n);
        let cont = format!("term.cont{}", n);
        writeln!(
            out,
            "{}br i1 {}, label %{}, label %{}",
            indent, pi1, met, cont
        )
        .ok();
        writeln!(out, "{}{}:", indent, met).ok();
        backend.fun.terminated = false;
        emit_bare_term_stop(backend, out, indent);
        writeln!(out, "{}{}:", indent, cont).ok();
        backend.fun.terminated = false;
        // 2026-11-10: enclosing guarded carrier phis must name
        // this actual continuation, not the pre-term guard block.
        // Retire when block construction owns predecessor tracking.
        backend.fun.cur_block = Some(cont);
    }
}

/// 2026-11-05 (H4 slice D): the AST Foreach arm, extracted verbatim with a
/// dual-fueled body — `Ast` keeps the legacy path, `Hir` routes children
/// through the pair walk (native, or a splice of the paired source body).
/// The list is AST in both cases (the iteration-source dispatch reads its
/// shape; the HIR caller passes the SOURCE statement's list). Undo: inline
/// back into emit_statement's `Foreach` arm.
pub(crate) enum ForeachBody<'a> {
    Ast(&'a [Statement]),
    Overwrite(&'a [Statement], String),
    Hir {
        hir: &'a [crate::hir::stmt::HirStmt],
        ast: &'a [Statement],
    },
}

impl<'a> ForeachBody<'a> {
    fn ast_body(&self) -> &'a [Statement] {
        match self {
            ForeachBody::Ast(body) | ForeachBody::Overwrite(body, _) => body,
            ForeachBody::Hir { ast, .. } => ast,
        }
    }
}

/// Source-level foreach metadata carried beside the emitter's borrowed body.
/// Grouping these keeps `emit_foreach_statement` within the repository's
/// six-parameter contract while preserving the existing body witness.
pub(crate) struct ForeachMeta<'a> {
    pub item: &'a str,
    pub list: &'a Expr,
    pub stmt: &'a Statement,
    pub modifiers: &'a [String],
}

pub(crate) fn emit_foreach_statement(
    backend: &mut LlvmBackend,
    out: &mut String,
    indent: &str,
    meta: ForeachMeta<'_>,
    body: ForeachBody<'_>,
) {
    backend.fun.invalidate_state_value_cache();
    let ForeachMeta {
        item,
        list,
        stmt: loop_stmt,
        modifiers,
    } = meta;
    // 2026-12-17 (issue #301): a `parallel` loop licenses reassociation of
    // float arithmetic in its body (implies approx), while `seq`/`exact`
    // override an enclosing node's approx. A loop with no numeric/scheduling
    // modifier inherits the enclosing callable's licence, not a transient
    // outer loop's licence.
    let saved_licence = backend.fun.float_licence;
    let has_loop_licence = modifiers
        .iter()
        .any(|m| matches!(m.as_str(), "seq" | "exact" | "approx" | "parallel"));
    let is_parallel = modifiers.iter().any(|m| m == "parallel");
    let is_seq = modifiers.iter().any(|m| m == "seq");
    backend.fun.float_licence = if has_loop_licence {
        FloatLicence::from_names(modifiers.iter())
    } else {
        backend.fun.callable_float_licence
    };
    let parallel_facts = if is_parallel {
        parallel_loop_emit::facts_for(&backend.ctx, loop_stmt, item, list, body.ast_body())
    } else {
        Default::default()
    };
    // 2026-08-07 (Phase 7): loop-carried locals — a register-bound let
    // (e.g. `acc`) assigned in the body would read its STALE initial
    // register every iteration (the body IR is emitted once; runtime
    // re-execution never re-resolves). The destination plan owns the
    // obligation; a proven/conservative named carrier gets a frame
    // slot. A binding absent from an attached plan stays SSA.
    let obligations = match backend.foreach_carrier_obligations() {
        Ok(obligations) => obligations,
        Err(message) => {
            eprintln!(
                "internal compiler error: {message}. Recompile; if this persists, \
                         reduce the program and report it."
            );
            std::process::exit(1);
        }
    };
    let carriers = obligations
        .into_iter()
        .map(|(name, obligation)| (name, Some(obligation)))
        .collect::<Vec<_>>();
    for (name, obligation) in carriers {
        let Some(cur) = backend.fun.let_bindings.get(&name).cloned() else {
            continue;
        };
        if backend.fun.let_binding_allocas.contains(&cur) {
            continue;
        }
        if let Some(obligation) = &obligation {
            if matches!(
                obligation.proof,
                crate::analysis::destination_model::ProofStatus::Unknown
            ) {
                backend.warnings.push(format!(
                    "warning: foreach carrier '{name}' has unknown ownership — \
                             using a conservative frame slot"
                ));
            }
        }
        if std::env::var_os("BRIEV_DBG_SLOT").is_some() {
            let mut known: Vec<String> = backend
                .fun
                .let_binding_types
                .iter()
                .map(|(k, v)| format!("{k}:{v:?}"))
                .collect();
            known.sort();
            eprintln!(
                "[carrier] '{name}' -> typed={:?}; let_binding_types=[{}]",
                backend.fun.let_binding_types.get(&name),
                known.join(", ")
            );
        }
        backend.local_storage_slot(out, indent, &name, cur);
    }
    // Determine the iteration source (SPEC §11.4 — ranges AND
    // collections are iterable). The loop counter is a memory slot;
    // the item value is the counter (ranges) or a container element.
    let mut materialized_iter_temp: Option<String> = None;
    let iter = match list {
        Expr::Range {
            start,
            end,
            inclusive,
        } => {
            let s = backend.emit_expr(out, start.as_ref(), indent);
            let e = backend.emit_expr(out, end.as_ref(), indent);
            IterKind::Counter {
                init: s.name,
                bound: e.name,
                inclusive: *inclusive,
            }
        }
        // 2026-08-12 (Iterable protocol): a POOLED instance
        // (`let m = spawn HashMap(0)`) unpacks into columns — the
        // identifier isn't a field, but its base is a Tier-1/Tier-2
        // collection; run the structural tier resolution for it too.
        Expr::Identifier(name)
            if backend.get_local(name).is_none()
                && (backend.ctx.field_index_map.get(name).is_some()
                    || backend.unpacked_instance_prefix(name).is_some()) =>
        {
            let fidx = backend.ctx.field_index_map.get(name).copied();
            let is_vector = matches!(&fidx, Some(idx) if matches!(
                        backend.ctx.field_briev_types.get(*idx),
                        Some(t) if matches!(t, Type::Vector(_, _))));
            if is_vector {
                let fidx = fidx.unwrap();
                let gep = backend.emit_state_gep(out, indent, "f", "%state", fidx);
                let field_ty = backend.ctx.field_briev_types.get(fidx).cloned();
                let element_ty = match &field_ty {
                    Some(Type::Vector(inner, _)) => (**inner).clone(),
                    _ => Type::int(),
                };
                let n = field_ty
                    .map(|t| backend.vector_element_count(&t))
                    .unwrap_or(0) as i64;
                let count = backend.fun.gen_reg();
                writeln!(out, "{}{} = add i64 0, {}", indent, count, n).ok();
                IterKind::VectorField {
                    gep,
                    count,
                    element_ty,
                }
            } else if let Some(iter) = backend.try_emit_tier_iteration(out, list, indent) {
                iter
            } else {
                // A non-vector state field is not iterable unless its lowered
                // value carries the iterable operator surface.
                let lreg = backend.emit_expr(out, list, indent);
                if let Some((iter, tmp)) =
                    backend.try_emit_materialized_tier_iteration(out, &lreg, indent)
                {
                    materialized_iter_temp = Some(tmp);
                    iter
                } else {
                    backend.foreach_collection_kind(out, &lreg, indent)
                }
            }
        }
        _ => {
            // 2026-08-12 (slice 4, Iterable protocol): a LOCAL
            // collection (`let xs: List<Int> = ...` then `foreach x in
            // xs`) iterates through the op surface too — previously the
            // `_` fallback hardcoded the List layout.
            if let Some(iter) = backend.try_emit_tier_iteration(out, list, indent) {
                iter
            } else {
                let lreg = backend.emit_expr(out, list, indent);
                if let Some((iter, tmp)) =
                    backend.try_emit_materialized_tier_iteration(out, &lreg, indent)
                {
                    materialized_iter_temp = Some(tmp);
                    iter
                } else {
                    backend.foreach_collection_kind(out, &lreg, indent)
                }
            }
        }
    };
    let publication = match &body {
        ForeachBody::Overwrite(_, address) => Some(address.clone()),
        _ => None,
    };
    let label_n = backend.fun.txn_counter;
    backend.fun.txn_counter += 1;
    let header = format!("foreach.hdr{}", label_n);
    let body_lbl = format!("foreach.body{}", label_n);
    let end_lbl = format!("foreach.end{}", label_n);
    let slot = backend.fun.gen_reg();
    // Counter-style loops use the target Int width. String/Data lanes
    // keep the i64 byte cursor their runtime helpers consume.
    let compact_counter = matches!(
        iter,
        IterKind::Counter { .. } | IterKind::OpCollection { .. } | IterKind::VectorField { .. }
    );
    let slot_ty = if compact_counter {
        format!("i{}", backend.ctx.int_bits)
    } else {
        "i64".to_string()
    };
    writeln!(out, "{}{} = alloca {}", indent, slot, slot_ty).ok();
    // Header compare setup. Tier 1 (cursor) stores the Iter() result
    // and checks IsEnd (a bool exit); the counter/tier-2 forms use the
    // icmp bound compare.
    let (init_reg, bound_reg, cmp_op) = match &iter {
        IterKind::Counter {
            init,
            bound,
            inclusive,
        } => (
            init.clone(),
            bound.clone(),
            if *inclusive { "sle" } else { "slt" },
        ),
        IterKind::Data { len, .. } | IterKind::String { len, .. } => {
            let zero = backend.fun.gen_reg();
            writeln!(out, "{}{} = add i64 0, 0", indent, zero).ok();
            (zero, len.clone(), "slt")
        }
        IterKind::OpCollection { count, .. } | IterKind::VectorField { count, .. } => {
            let zero = backend.fun.gen_reg();
            writeln!(out, "{}{} = add {} 0, 0", indent, zero, slot_ty).ok();
            let bound = backend.ensure_typed_value(
                out,
                indent,
                &slot_ty,
                count,
                Some(Type::int()),
                backend.ctx.type_universe.clone().as_ref(),
            );
            (zero, bound, "slt")
        }
        IterKind::Tier1Cursor { iter_reg, .. } => (iter_reg.clone(), String::new(), ""),
    };
    writeln!(
        out,
        "{}store {} {}, ptr {}",
        indent, slot_ty, init_reg, slot
    )
    .ok();
    if publication.is_some() {
        writeln!(out, "{indent}; briev.overwrite.start {label_n}").ok();
    }
    writeln!(out, "{}br label %{}", indent, header).ok();
    writeln!(out, "{}{}:", indent, header).ok();
    let cur = backend.fun.gen_reg();
    writeln!(out, "{}{} = load {}, ptr {}", indent, cur, slot_ty, slot).ok();
    if let IterKind::Tier1Cursor { list, .. } = &iter {
        // Tier 1: exit when the cursor is past the end — the IsEnd op.
        let cur_tmp = "__foreach_cur".to_string();
        backend
            .fun
            .let_bindings
            .insert(cur_tmp.clone(), cur.clone());
        backend
            .fun
            .let_binding_types
            .insert(cur_tmp.clone(), Type::int());
        backend
            .fun
            .let_original_types
            .insert(cur_tmp.clone(), Type::int());
        let arg = Expr::Identifier(cur_tmp);
        let out_tmp = backend.fun.gen_reg();
        let end = backend.emit_method_call(
            out,
            &out_tmp,
            ExprView::Ast(list),
            "IsEnd",
            ArgsView::Ast(&[arg]),
            indent,
        );
        let end_i1 = backend.fun.gen_reg();
        // 2026-08-12: the IsEnd op returns a native Bool (i8); the
        // loop condition needs i1 — the standard Bool truncation.
        writeln!(out, "{}{} = trunc i8 {} to i1", indent, end_i1, end.name).ok();
        writeln!(
            out,
            "{}br i1 {}, label %{}, label %{}",
            indent, end_i1, end_lbl, body_lbl
        )
        .ok();
    } else {
        let cmp = backend.fun.gen_reg();
        // 2026-11-28 (RC1): the bound must be AT slot_ty for the header icmp
        // — a member-exit bound arrives i64-boxed (record) on wasm32 and the
        // compact counter slot is i32 (`icmp slt i32 <i64>` was the
        // piggybank/pooled-foreach failure). Record-first adapt.
        let bound_reg = if slot_ty.starts_with('i') {
            backend.adapt_emitted_to_width(out, indent, &bound_reg, &slot_ty)
        } else {
            bound_reg
        };
        writeln!(
            out,
            "{}{} = icmp {} {} {}, {}",
            indent, cmp, cmp_op, slot_ty, cur, bound_reg
        )
        .ok();
        writeln!(
            out,
            "{}br i1 {}, label %{}, label %{}",
            indent, cmp, body_lbl, end_lbl
        )
        .ok();
    }
    writeln!(out, "{}{}:", indent, body_lbl).ok();
    let body_start = out.len();
    if publication.is_some() {
        writeln!(out, "{indent}; briev.overwrite.enter {label_n}").ok();
    }
    // Derive the item value for this iteration.
    let item_reg = match &iter {
        IterKind::Counter { .. } => cur.clone(),
        // 2026-08-12 (Iterable protocol, Tier 2): the item is the
        // collection's `op At(i)` member call — structural iteration,
        // never a hardcoded layout.
        IterKind::OpCollection {
            list, element_ty, ..
        } => {
            let counter_tmp = "__foreach_cur".to_string();
            // 2026-08-12 (slice 4, wasm32 maze): the loop counter slot
            // is i64 but the At INDEX param is Int (i32 on wasm32) —
            // truncate before the call so the member body's i32 index
            // matches (a raw i64 arg typed Int produced `sext i32 <i64>`).
            let cur_i = if compact_counter {
                cur.clone()
            } else if backend.ctx.int_bits == 32 {
                let t = backend.fun.gen_reg();
                writeln!(out, "{}{} = trunc i64 {} to i32", indent, t, cur).ok();
                t
            } else {
                cur.clone()
            };
            backend.fun.let_bindings.insert(counter_tmp.clone(), cur_i);
            backend
                .fun
                .let_binding_types
                .insert(counter_tmp.clone(), Type::int());
            backend
                .fun
                .let_original_types
                .insert(counter_tmp.clone(), Type::int());
            let arg = Expr::Identifier(counter_tmp);
            let out_tmp = backend.fun.gen_reg();
            let mut at = backend.emit_method_call(
                out,
                &out_tmp,
                ExprView::Ast(list),
                "At",
                ArgsView::Ast(&[arg]),
                indent,
            );
            // 2026-08-12 (slice 2 String gap): a String/Data element is
            // the [len][bytes] ADDRESS stored as an i64 handle in the
            // collection — the item must be the ptr representation
            // (inttoptr) so `==`/`briev_str_eq` and string consumers
            // see a ptr, not the raw handle. `element_ty` is the
            // DECLARED element type (the At member's return after
            // substitution), which the load's register type may not be.
            // 2026-08-28 (Bug #5 family): only unbox a BOXED i64 handle
            // (at.ty == Int). The At member body may have already
            // recovered the element to a ptr (the String-typed register
            // path) — inttoptr of a ptr is a double unbox that reads
            // garbage lengths downstream.
            if (backend.is_string_operand(element_ty) || backend.is_blob_operand(element_ty))
                && at.ty == Type::int()
            {
                let p = backend.fun.gen_reg();
                backend.inttoptr_word(out, indent, &p, &at.name);
                at.name = p;
            }
            at.name
        }
        // 2026-08-12 (Iterable protocol, Tier 1): the item is the
        // collection's `op Current(cur)` member call at the cursor.
        IterKind::Tier1Cursor {
            list, element_ty, ..
        } => {
            let cur_tmp = "__foreach_cur".to_string();
            backend
                .fun
                .let_bindings
                .insert(cur_tmp.clone(), cur.clone());
            backend
                .fun
                .let_binding_types
                .insert(cur_tmp.clone(), Type::int());
            backend
                .fun
                .let_original_types
                .insert(cur_tmp.clone(), Type::int());
            let arg = Expr::Identifier(cur_tmp);
            let out_tmp = backend.fun.gen_reg();
            let mut item = backend.emit_method_call(
                out,
                &out_tmp,
                ExprView::Ast(list),
                "Current",
                ArgsView::Ast(&[arg]),
                indent,
            );
            // 2026-08-28: same boxed-only guard as the Tier-2 arm above.
            if (backend.is_string_operand(element_ty) || backend.is_blob_operand(element_ty))
                && item.ty == Type::int()
            {
                let p = backend.fun.gen_reg();
                backend.inttoptr_word(out, indent, &p, &item.name);
                item.name = p;
            }
            item.name
        }
        IterKind::Data { ptr, .. } => {
            let off = backend.fun.gen_reg();
            writeln!(out, "{}{} = add i64 {}, 8", indent, off, cur).ok();
            let elem_p = backend.fun.gen_reg();
            writeln!(
                out,
                "{}{} = getelementptr i8, ptr {}, i64 {}",
                indent, elem_p, ptr, off
            )
            .ok();
            let raw = backend.fun.gen_reg();
            writeln!(out, "{}{} = load i8, ptr {}", indent, raw, elem_p).ok();
            let elem = backend.fun.gen_reg();
            writeln!(out, "{}{} = zext i8 {} to i64", indent, elem, raw).ok();
            elem
        }
        // 2026-08-14 (String unification): `String` iterates CHARs.
        // The loop counter slot holds the BYTE offset; the decode lane
        // reads the codepoint at that offset and advances the slot in
        // place (no separate increment — see the loop step below). The
        // item is the codepoint, truncated to Char's native i32.
        IterKind::String { ptr, .. } => {
            let cp = backend.fun.gen_reg();
            // 2026-09-09 (Family C): a pure-Briev defn declares the
            // slot as Int (i64) — ptrtoint the alloca so the static
            // arg types match the definition (a ptr/i64 call-vs-define
            // mismatch miscompiles under -O3 LTO). The C lane took
            // int64_t* — the BITS are the same address either way.
            let slot_i64 = backend.fun.gen_reg();
            if backend.ctx.defn_params.contains_key("briev_str_next_char") {
                writeln!(out, "{}{} = ptrtoint ptr {} to i64", indent, slot_i64, slot).ok();
                // 2026-09-23 (stateless-defn mechanism): briev_str_next_char
                // is stateless (Load#/byte_raw) — pass %state only when the
                // defn takes it.
                let st = if backend.ctx.defn_takes_state("briev_str_next_char") {
                    "ptr %state, "
                } else {
                    ""
                };
                writeln!(
                    out,
                    "{}{} = call i64 @briev_str_next_char({}ptr {}, i64 {})",
                    indent, cp, st, ptr, slot_i64
                )
                .ok();
            } else {
                writeln!(
                    out,
                    "{}{} = call i64 @briev_str_next_char(ptr {}, ptr {})",
                    indent, cp, ptr, slot
                )
                .ok();
            }
            let ch = backend.fun.gen_reg();
            writeln!(out, "{}{} = trunc i64 {} to i32", indent, ch, cp).ok();
            ch
        }
        IterKind::VectorField {
            gep, element_ty, ..
        } => {
            let elem_p = backend.fun.gen_reg();
            writeln!(
                out,
                "{}{} = getelementptr i64, ptr {}, i64 {}",
                indent, elem_p, gep, cur
            )
            .ok();
            let elem = backend.fun.gen_reg();
            writeln!(out, "{}{} = load i64, ptr {}", indent, elem, elem_p).ok();
            // 2026-08-28: a String/Blob element in the slot is a boxed
            // i64 handle — unbox to the [len][bytes] ptr so the item
            // register matches its element type.
            if backend.is_string_operand(element_ty) || backend.is_blob_operand(element_ty) {
                let p = backend.fun.gen_reg();
                backend.inttoptr_word(out, indent, &p, &elem);
                p
            } else {
                elem
            }
        }
    };
    // Bind the loop variable so the body resolves it like a `let`.
    // 2026-08-12 (Iterable protocol, Tier 2): the item type is the
    // collection's ELEMENT type (the At member's return), not a forced
    // Int — `foreach(x in strList)` binds x as String.
    let item_ty = match &iter {
        IterKind::OpCollection { element_ty, .. } => element_ty.clone(),
        IterKind::Tier1Cursor { element_ty, .. } => element_ty.clone(),
        IterKind::VectorField { element_ty, .. } => element_ty.clone(),
        // 2026-08-14 (String unification): a `String` foreach item is
        // a Char (the decode lane's codepoint), matching the
        // typechecker's `foreach_item_type` derivation.
        IterKind::String { .. } => Type::char_(),
        _ => Type::int(),
    };
    backend
        .fun
        .last_val_temps
        .insert(item.to_string(), item_reg.clone());
    backend
        .fun
        .last_val_types
        .insert(item.to_string(), item_ty.clone());
    backend
        .fun
        .let_bindings
        .insert(item.to_string(), item_reg.clone());
    backend
        .fun
        .let_binding_types
        .insert(item.to_string(), item_ty.clone());
    backend
        .fun
        .let_original_types
        .insert(item.to_string(), item_ty);
    backend.fun.terminated = false;
    // 2026-08-17 (foreach break): make the innermost foreach's `end`
    // label the break target while the body runs (popped after).
    backend.fun.foreach_break_labels.push(end_lbl.clone());
    match &body {
        ForeachBody::Ast(a) | ForeachBody::Overwrite(a, _) => {
            for stmt in a.iter() {
                emit_statement(backend, out, stmt, indent);
            }
        }
        // 2026-11-12 (H5 phase C): children through the pair walk —
        // native-first with a splice of the paired source body (pure
        // inserts flush natively; no per-child reconstruction). The
        // body pair was checked before the helper emitted.
        ForeachBody::Hir { hir, ast } => {
            super::emit_hir_stmt::emit_children_pair(
                backend,
                out,
                hir,
                ast,
                super::emit_hir_stmt::ChildPairWalk {
                    indent,
                    break_on_terminated: false,
                    thread_last: false,
                },
            );
        }
    }
    backend.fun.foreach_break_labels.pop();
    // 2026-08-18 (Phase E, BUGS.md SSA-main destructure): the loop
    // variable is scoped to the foreach BODY — remove its binding after
    // the body, or a later same-named `let`/destructure in the SAME
    // transaction resolves through the stale `last_val_temps` entry
    // (last_val_temps wins over let_bindings in emit_expr). With the
    // leak, `foreach k in ks { }` before an insert whose member
    // destructures `let (k, v) = e` bound k to the POISONED foreach
    // register in the second emission pass (the alwaysinline @txn_go
    // copy + the SSA-main replay), so the hash probe read a register
    // defined by a LATER statement (undefined forward ref, wrong
    // inserts/gets). The item's let_bindings entry is also removed —
    // the item is dead after the loop.
    backend.fun.last_val_temps.remove(item);
    backend.fun.last_val_types.remove(item);
    backend.fun.let_bindings.remove(item);
    backend.fun.let_binding_types.remove(item);
    backend.fun.let_original_types.remove(item);
    let loop_metadata = if !backend.fun.terminated && (is_parallel || is_seq) {
        let access_group = if is_parallel && parallel_facts.memory_parallel {
            let group = parallel_loop_emit::allocate_access_group(backend);
            parallel_loop_emit::tag_body_accesses(
                out,
                body_start,
                group,
                &backend.ctx.parallel_loops.env,
            );
            Some(group)
        } else {
            None
        };
        // `parallel` licenses LLVM vectorization/reordering; `seq` suppresses
        // it. The access group is present only when the frontend proved the
        // loop's state/global memory independent across iterations.
        Some(parallel_loop_emit::allocate_loop_metadata(
            backend,
            is_parallel,
            access_group,
        ))
    } else {
        None
    };
    if !backend.fun.terminated {
        // 2026-08-14 (String unification): the `String` decode lane
        // advanced the byte-offset slot IN PLACE — re-storing `cur + 1`
        // would clobber the advance (and re-loop forever). Skip the
        // store and branch straight back.
        if matches!(iter, IterKind::String { .. }) {
            write_foreach_backedge(out, indent, &header, loop_metadata);
        } else {
            if let Some(address) = &publication {
                writeln!(out, "{indent}; briev.overwrite.advance {label_n} {address}").ok();
            }
            let next = if let IterKind::Tier1Cursor { list, .. } = &iter {
                // 2026-08-12 (Iterable protocol, Tier 1): advance the
                // cursor via the collection's `op Step(cur)` member.
                let cur_tmp = "__foreach_cur".to_string();
                backend
                    .fun
                    .let_bindings
                    .insert(cur_tmp.clone(), cur.clone());
                backend
                    .fun
                    .let_binding_types
                    .insert(cur_tmp.clone(), Type::int());
                backend
                    .fun
                    .let_original_types
                    .insert(cur_tmp.clone(), Type::int());
                let arg = Expr::Identifier(cur_tmp);
                let out_tmp = backend.fun.gen_reg();
                let step = backend.emit_method_call(
                    out,
                    &out_tmp,
                    ExprView::Ast(list),
                    "Step",
                    ArgsView::Ast(&[arg]),
                    indent,
                );
                step.name
            } else {
                let n = backend.fun.gen_reg();
                writeln!(out, "{}{} = add {} {}, 1", indent, n, slot_ty, cur).ok();
                n
            };
            writeln!(out, "{}store {} {}, ptr {}", indent, slot_ty, next, slot).ok();
            write_foreach_backedge(out, indent, &header, loop_metadata);
        }
    }
    writeln!(out, "{}{}:", indent, end_lbl).ok();
    if publication.is_some() {
        writeln!(out, "{indent}; briev.overwrite.finish {label_n}").ok();
    }
    // 2026-08-17 (P4, plan 2026-08-17-hashmap-storage-tuple-correctness.md):
    // a COUNTDOWN body that ends in a `foreach` (e.g. an inlined
    // collection member's probe loop) must report the foreach's END
    // block so the countdown places its decrement + latch phi there.
    // Without this the latch phi's predecessor set includes the nested
    // loop's internal blocks where the countdown decrement is not
    // defined — llc: "Instruction does not dominate all uses! %cdm337 =
    // sub". Mirrors the Guarded/If arms (1289/1323). Verified: the pure
    // `when`-guard countdown still prints correct sums (the trailing 0
    // from a non-converging `node fin` is pre-existing baseline
    // behavior).
    backend.fun.float_licence = saved_licence;
    backend.fun.cur_block = Some(end_lbl.clone());
    backend.fun.terminated = false;
    backend.fun.invalidate_state_value_cache();
    if let Some(tmp) = materialized_iter_temp {
        backend.fun.last_val_temps.remove(&tmp);
        backend.fun.last_val_types.remove(&tmp);
    }
}

fn write_foreach_backedge(
    out: &mut String,
    indent: &str,
    header: &str,
    loop_metadata: Option<usize>,
) {
    match loop_metadata {
        Some(md) => {
            writeln!(out, "{indent}br label %{header}, !llvm.loop !{md}").ok();
        }
        None => {
            writeln!(out, "{indent}br label %{header}").ok();
        }
    }
}

/// 2026-11-05 (H4 slice D): the AST Assign arm, extracted verbatim with a
/// dual-fueled RHS — `Ast` keeps the legacy path; `Hir` emits covered leaves
/// natively through `emit_hir_operand` (the caller guarantees
/// reconstructibility before any emission; the dispatch still reads the AST
/// RHS/LHS shapes, which is what drives provenance/collection assignment).
/// Undo: inline back into emit_statement's `Assign` arm.
pub(crate) enum AssignValue<'a> {
    Ast(&'a Expr),
    Hir(&'a crate::hir::expr::HirExpr, &'a Expr),
}

fn emit_assign_value(
    backend: &mut LlvmBackend,
    out: &mut String,
    indent: &str,
    value: &AssignValue<'_>,
) -> TypedRegister {
    match value {
        AssignValue::Ast(rhs) => backend.emit_expr(out, rhs, indent),
        AssignValue::Hir(hir, ast) => {
            if backend.use_hir_value(hir)
                && let Some(reg) = backend.emit_hir_operand(out, hir, indent)
            {
                return reg;
            }
            backend.emit_expr(out, ast, indent)
        }
    }
}

/// 2026-11-09 (H5 seam refactor): an arrow operand addressed by NAME/TYPE,
/// not by AST shape. `name()` peels `AddrOf` layers to the identifier (the
/// strategy lookup and stores only ever need the variable); `emit()` prefers
/// the HIR operand and falls back losslessly to the source AST leaf.
pub(crate) enum ArrowOperand<'a> {
    Ast(&'a crate::ast::Expr),
    /// 2026-11-13 (H5 phase C): HIR operand plus the SOURCE AST expression at
    /// the same pair slot. Shape decisions read the HIR; the `#StdOut` print
    /// path and any uncovered operand leaf use the source AST directly, so the
    /// statement seam never reconstructs through `hir::to_ast`.
    HirSourced(&'a crate::hir::expr::HirExpr, &'a crate::ast::Expr),
}

impl ArrowOperand<'_> {
    fn name(&self) -> Option<&str> {
        match self {
            ArrowOperand::Ast(expr) => {
                let mut t = *expr;
                while let crate::ast::Expr::AddrOf(inner) = t {
                    t = inner;
                }
                t.as_var_name()
            }
            ArrowOperand::HirSourced(expr, _) => hir_addr_of_name(expr),
        }
    }

    fn emit(&self, backend: &mut LlvmBackend, out: &mut String, indent: &str) -> TypedRegister {
        match self {
            ArrowOperand::Ast(expr) => backend.emit_expr(out, expr, indent),
            ArrowOperand::HirSourced(expr, ast) => backend
                .emit_hir_operand(out, expr, indent)
                .unwrap_or_else(|| backend.emit_expr(out, ast, indent)),
        }
    }

    fn to_ast(&self) -> Option<crate::ast::Expr> {
        match self {
            ArrowOperand::Ast(expr) => Some((*expr).clone()),
            ArrowOperand::HirSourced(_, ast) => Some((*ast).clone()),
        }
    }

    /// The value's declared type where the emitted register would lose it: an
    /// identifier's binding type, or a tuple literal's element types. `None`
    /// means "use the emitted register's type".
    fn declared_type(&self, backend: &LlvmBackend) -> Option<crate::ast::Type> {
        match self {
            ArrowOperand::Ast(crate::ast::Expr::Identifier(n)) => backend.resolve_id_type(n),
            ArrowOperand::Ast(crate::ast::Expr::Tuple(elems)) => Some(crate::ast::Type::Tuple(
                elems
                    .iter()
                    .map(|e| {
                        e.as_var_name()
                            .and_then(|n| backend.resolve_id_type(n))
                            .unwrap_or_else(crate::ast::Type::int)
                    })
                    .collect(),
            )),
            ArrowOperand::HirSourced(expr, _) => hir_declared_value_type(expr, backend),
            _ => None,
        }
    }
}

fn hir_addr_of_name(expr: &crate::hir::expr::HirExpr) -> Option<&str> {
    use crate::hir::expr::{HirExpr, HirExprKind};
    let mut cur: &HirExpr = expr;
    while let HirExprKind::AddrOf(inner) = &cur.kind {
        cur = inner;
    }
    match &cur.kind {
        HirExprKind::Identifier(name) => Some(name),
        _ => None,
    }
}

fn hir_declared_value_type(
    expr: &crate::hir::expr::HirExpr,
    backend: &LlvmBackend,
) -> Option<crate::ast::Type> {
    use crate::hir::expr::HirExprKind;
    match &expr.kind {
        HirExprKind::Identifier(name) => backend.resolve_id_type(name),
        HirExprKind::Tuple(items) => Some(crate::ast::Type::Tuple(
            items
                .iter()
                .map(|item| match &item.kind {
                    HirExprKind::Identifier(name) => backend
                        .resolve_id_type(name)
                        .unwrap_or_else(crate::ast::Type::int),
                    _ => crate::ast::Type::int(),
                })
                .collect(),
        )),
        _ => None,
    }
}

pub(crate) struct ArrowAssignCtx<'a> {
    pub target: Option<ArrowOperand<'a>>,
    pub value: ArrowOperand<'a>,
    pub consume: bool,
}

pub(crate) fn emit_arrow_assign_statement(
    backend: &mut LlvmBackend,
    out: &mut String,
    indent: &str,
    ctx: &ArrowAssignCtx<'_>,
) -> TypedRegister {
    if let Some(done) = arrow_fire_wire(backend, out, indent, ctx) {
        return done;
    }
    if let Some(done) = arrow_stream_write(backend, out, indent, ctx) {
        return done;
    }
    if let Some(done) = arrow_insert(backend, out, indent, ctx) {
        return done;
    }
    if let Some(done) = arrow_extract(backend, out, indent, ctx) {
        return done;
    }
    arrow_plain_copy(backend, out, indent, ctx);
    if ctx.consume {
        destroy_operand(backend, out, indent, &ctx.value);
    }
    TypedRegister {
        name: backend.fun.gen_reg(),
        ty: Type::void(),
    }
}

/// `w <- v` where `w` binds an `Event<_>` (an i64 wire id).
fn arrow_fire_wire(
    backend: &mut LlvmBackend,
    out: &mut String,
    indent: &str,
    ctx: &ArrowAssignCtx<'_>,
) -> Option<TypedRegister> {
    let wname = ctx.target.as_ref().and_then(ArrowOperand::name)?;
    if !is_event_wire(backend, wname) {
        return None;
    }
    let mut id_reg = backend.fun.let_bindings.get(wname).cloned()?;
    if backend.fun.native_parameter_slots.contains(&id_reg) {
        let loaded = backend.fun.gen_reg();
        writeln!(out, "{indent}{loaded} = load i64, ptr {id_reg}").ok();
        id_reg = loaded;
    }
    let val = ctx.value.emit(backend, out, indent);
    let boxed = backend.adapt_to_i64(out, indent, &val);
    let events_i = backend.fun.gen_reg();
    writeln!(
        out,
        "{indent}{events_i} = ptrtoint ptr @__briev_events to i64"
    )
    .ok();
    let st = if backend.ctx.defn_takes_state("briev_event_fire_impl") {
        "ptr %state, "
    } else {
        ""
    };
    writeln!(
        out,
        "{indent}call i64 @briev_event_fire_impl({st}i64 {events_i}, i64 {id_reg}, i64 {boxed})"
    )
    .ok();
    Some(TypedRegister {
        name: backend.fun.gen_reg(),
        ty: Type::void(),
    })
}

/// `#StdOut <- v` / `#StdErr <- v`.
fn arrow_stream_write(
    backend: &mut LlvmBackend,
    out: &mut String,
    indent: &str,
    ctx: &ArrowAssignCtx<'_>,
) -> Option<TypedRegister> {
    let Some(name) = ctx.target.as_ref().and_then(ArrowOperand::name) else {
        return None;
    };
    match name {
        "#StdOut" => {
            let ast = ctx.value.to_ast()?;
            backend.emit_expr(
                out,
                &Expr::Call("Print#".to_string(), vec![ast], None),
                indent,
            );
        }
        "#StdErr" => {
            let v = ctx.value.emit(backend, out, indent);
            let reg = backend.fun.gen_reg();
            let sym = if backend.ctx.defn_params.contains_key("eprint_str") {
                "eprint_str".to_string()
            } else {
                backend
                    .ctx
                    .frgn_map
                    .get("frgn__eprint_str")
                    .map(|sig| sig.name.clone())
                    .unwrap_or_else(|| "__eprint_str".to_string())
            };
            let st = if backend.ctx.defn_takes_state(&sym) {
                "ptr %state, "
            } else {
                ""
            };
            writeln!(
                out,
                "{}{} = call i64 @{}({}ptr {})",
                indent, reg, sym, st, v.name
            )
            .ok();
        }
        _ => return None,
    }
    Some(TypedRegister {
        name: backend.fun.gen_reg(),
        ty: Type::void(),
    })
}

/// `&coll <- v` / `coll ~<- v` where the target declares `InsertAt`.
fn arrow_insert(
    backend: &mut LlvmBackend,
    out: &mut String,
    indent: &str,
    ctx: &ArrowAssignCtx<'_>,
) -> Option<TypedRegister> {
    let tname = ctx.target.as_ref().and_then(ArrowOperand::name)?;
    let op_def = backend.find_insert_strategy_name(tname).cloned()?;
    let mut val_buf = String::new();
    let (val, elem_ty, val_ty, dyn_push) = backend.with_width_fragment(out, |backend| {
        let val = ctx.value.emit(backend, &mut val_buf, indent);
        let elem_ty = backend.insert_element_type_name(tname);
        let val_ty = ctx
            .value
            .declared_type(backend)
            .unwrap_or_else(|| val.ty.clone());
        let dyn_push = dyn_push_pair(elem_ty.as_ref(), &val_ty);
        let accepted = insert_matches(backend, elem_ty.as_ref(), &val_ty, &dyn_push);
        (
            accepted.then_some((val, elem_ty, val_ty, dyn_push)),
            accepted,
        )
    })?;
    // 2026-11-12 (coll Float fix — supersedes the 2026-11-10 box_scalar):
    // elements flow at their NATIVE width through the typed strategy arg.
    // The old unconditional i64 bits-box made Float elements round-trip as
    // `sitofp(bits)` (List<Float> push/index BUGS.md entry); Bool/Char/Int
    // already round-trip honestly now that StrategyCall carries value_ty
    // (native arg width == synth push param width, both sides coerce once).
    // The payload block stays 8-byte-strided; native-width stores/loads hit
    // the same slot start, so Int/pointer elements are unchanged.
    out.push_str(&val_buf);
    let push_val = if let Some((trait_name, concrete)) = &dyn_push {
        let tag = backend
            .ctx
            .dyn_concrete_tag_of
            .get(&format!("{trait_name}::{concrete}"))
            .copied()
            .unwrap_or(0);
        Some(backend.coerce_to_dyn(out, &val.name, &val.name, trait_name, concrete, tag, indent))
    } else {
        None
    };
    let owned_enum = if elem_ty
        .as_ref()
        .is_some_and(|et| is_enum_handle_type(backend, et))
    {
        let mut enum_val = val.clone();
        if let Some(et) = &elem_ty {
            enum_val.ty = et.clone();
        }
        backend.own_enum_value(out, indent, &enum_val)
    } else {
        val.clone()
    };
    let pushed = push_val.as_ref().unwrap_or(&owned_enum);
    let call = StrategyCall {
        recv: tname,
        op: &op_def,
        value: Some(&pushed.name),
        value_ty: Some(&pushed.ty),
    };
    if emit_strategy_member_call_name(backend, out, indent, &call).is_none() {
        emit_strategy_fn_call_name(backend, out, indent, &call);
    }
    Some(TypedRegister {
        name: backend.fun.gen_reg(),
        ty: Type::void(),
    })
}

/// `x <- coll` / `x ~<- coll` where the value declares `ExtractFrom`/
/// `CopyFrom` (consume picks the order).
fn arrow_extract(
    backend: &mut LlvmBackend,
    out: &mut String,
    indent: &str,
    ctx: &ArrowAssignCtx<'_>,
) -> Option<TypedRegister> {
    let vname = ctx.value.name()?;
    let op_def = backend
        .find_extract_strategy_for_arrow_name(vname, ctx.consume)
        .cloned()?;
    let call = StrategyCall {
        recv: vname,
        op: &op_def,
        value: None,
        value_ty: None,
    };
    let result = emit_strategy_member_call_name(backend, out, indent, &call)
        .or_else(|| emit_strategy_fn_call_name(backend, out, indent, &call))?;
    if let Some(tname) = ctx.target.as_ref().and_then(ArrowOperand::name) {
        emit_arrow_store_name(backend, out, indent, tname, &result);
    }
    if ctx.consume {
        emit_destroy_consumed_name(backend, out, indent, vname);
    }
    Some(TypedRegister {
        name: result,
        ty: Type::int(),
    })
}

/// Plain copy into a resolvable local/state field; unresolvable targets are a
/// silent no-op (pre-Phase-3 behavior).
fn arrow_plain_copy(
    backend: &mut LlvmBackend,
    out: &mut String,
    indent: &str,
    ctx: &ArrowAssignCtx<'_>,
) {
    let Some(tname) = ctx.target.as_ref().and_then(ArrowOperand::name) else {
        return;
    };
    let slot = backend
        .fun
        .self_prefix
        .as_ref()
        .map(|(prefix, _)| format!("{}.{}", prefix, tname))
        .filter(|s| backend.ctx.field_index_map.contains_key(s));
    let resolvable = backend.fun.let_bindings.contains_key(tname)
        || backend.ctx.field_index_map.contains_key(tname)
        || slot.is_some();
    if !resolvable {
        return;
    }
    let val = ctx.value.emit(backend, out, indent);
    emit_arrow_store_local(backend, out, indent, tname, &val);
}

fn is_event_wire(backend: &LlvmBackend, name: &str) -> bool {
    backend
        .fun
        .let_original_types
        .get(name)
        .or_else(|| backend.fun.let_binding_types.get(name))
        .map(is_event_type)
        .unwrap_or(false)
}

fn dyn_push_pair(
    elem_ty: Option<&crate::ast::Type>,
    val_ty: &crate::ast::Type,
) -> Option<(String, String)> {
    let et = elem_ty?;
    let crate::ast::Type::Dyn(t) = et else {
        return None;
    };
    match (t.as_ref(), val_ty) {
        (crate::ast::Type::Custom(tr), crate::ast::Type::Custom(c)) if c != tr => {
            Some((tr.clone(), c.clone()))
        }
        _ => None,
    }
}

fn insert_matches(
    backend: &LlvmBackend,
    elem_ty: Option<&crate::ast::Type>,
    val_ty: &crate::ast::Type,
    dyn_push: &Option<(String, String)>,
) -> bool {
    let Some(et) = elem_ty else { return true };
    let bare_generic = matches!(et, crate::ast::Type::Custom(n)
        if n.len() == 1 && n.chars().next().unwrap().is_uppercase());
    let tuple_arity_match = matches!((et, val_ty),
        (crate::ast::Type::Tuple(a), crate::ast::Type::Tuple(b)) if a.len() == b.len());
    let enum_handle_ok = is_enum_handle_type(backend, et)
        && (is_enum_handle_type(backend, val_ty)
            || matches!(val_ty, crate::ast::Type::Custom(n) if n == "Int"));
    bare_generic
        || et == val_ty
        || enum_handle_ok
        || tuple_arity_match
        || (matches!(et, crate::ast::Type::Custom(n) if n == "Int")
            && matches!(val_ty, crate::ast::Type::Custom(n) if n == "Int"))
        || dyn_push.is_some()
}

fn destroy_operand(
    backend: &mut LlvmBackend,
    out: &mut String,
    indent: &str,
    operand: &ArrowOperand<'_>,
) {
    match operand.name() {
        Some(name) => emit_destroy_consumed_name(backend, out, indent, name),
        None => {
            let reg = operand.emit(backend, out, indent);
            emit_destroy_register(backend, out, indent, &reg.name);
        }
    }
}

/// Write through a typed pointer or slice index. Shared by normal assignment
/// lowering and the convergence-loop emitter so element stride, ABI width and
/// provenance stay identical in both paths. Returns false when `obj_reg` is
/// not a pointer/slice receiver.
/// Value operands for one typed pointer/slice index store. Grouped so the
/// normal assignment path and the convergence-loop emitter share one signature.
pub(crate) struct PointerIndexStore<'a> {
    pub(crate) obj: &'a Expr,
    pub(crate) obj_reg: &'a TypedRegister,
    pub(crate) idx: &'a Expr,
    pub(crate) val: &'a TypedRegister,
}

struct PointerStoreTarget {
    ptr: String,
    offset: String,
    pointee: Type,
    elem_llvm: String,
    volatile: bool,
}

/// Write through a typed pointer or slice index. Shared by normal assignment
/// lowering and the convergence-loop emitter so element stride, ABI width and
/// provenance stay identical in both paths. Returns false when `obj_reg` is
/// not a pointer/slice receiver.
pub(crate) fn emit_pointer_index_store(
    backend: &mut LlvmBackend,
    out: &mut String,
    indent: &str,
    store: &PointerIndexStore<'_>,
) -> bool {
    let Some((pointee, ptr)) = pointer_store_dest(backend, out, indent, store.obj_reg) else {
        return false;
    };
    let elem_llvm = backend.llvm_type(&pointee);
    let volatile = pointer_store_volatile(backend, store.obj);
    let offset = pointer_index_offset(backend, out, indent, store.obj, store.idx);
    let target = PointerStoreTarget {
        ptr,
        offset,
        elem_llvm,
        volatile,
        pointee,
    };
    if scalar_pointee(backend, &target.pointee) {
        store_scalar_pointer_value(backend, out, indent, &target, store.val);
    } else {
        store_word_pointer_value(backend, out, indent, &target, store.val);
    }
    true
}

fn pointer_store_dest(
    backend: &mut LlvmBackend,
    out: &mut String,
    indent: &str,
    obj_reg: &TypedRegister,
) -> Option<(Type, String)> {
    match &obj_reg.ty {
        Type::Ptr(inner) | Type::PtrConst(inner) => Some((
            (**inner).clone(),
            backend.canonical_ptr(out, indent, &obj_reg.name),
        )),
        Type::Slice { element, .. } => {
            let p = backend.fun.gen_reg();
            writeln!(
                out,
                "{indent}{p} = extractvalue {} {}, 0",
                slice_llvm_type(),
                obj_reg.name
            )
            .ok();
            Some(((**element).clone(), p))
        }
        _ => None,
    }
}

fn pointer_index_offset(
    backend: &mut LlvmBackend,
    out: &mut String,
    indent: &str,
    obj: &Expr,
    idx: &Expr,
) -> String {
    let idx_reg = backend.emit_expr(out, idx, indent);
    let gep_idx = backend.gep_index(out, indent, &idx_reg);
    let offset = backend.fun.gen_reg();
    let base = if matches!(obj, Expr::List(_) | Expr::Tuple(_)) {
        1
    } else {
        0
    };
    writeln!(
        out,
        "{indent}{offset} = add {GEP_INDEX_WORD} {gep_idx}, {base}"
    )
    .ok();
    offset
}

fn pointer_store_volatile(backend: &LlvmBackend, obj: &Expr) -> bool {
    let local = match obj {
        Expr::Identifier(n) => backend.fun.volatile_locals.contains(n),
        _ => false,
    };
    local || backend.fun.volatile_raw_ptr_params
}

fn scalar_pointee(backend: &LlvmBackend, pointee: &Type) -> bool {
    matches!(pointee, Type::Bits(_))
        || (backend.ctx.type_universe.as_ref().map_or(false, |u| {
            crate::type_universe::protocol_category(u, pointee).map_or(false, |cat| {
                matches!(cat.as_str(), "Int" | "UInt" | "Float" | "Bool" | "Char")
            })
        }) && !matches!(pointee, Type::Tuple(_)))
}

fn store_scalar_pointer_value(
    backend: &mut LlvmBackend,
    out: &mut String,
    indent: &str,
    target: &PointerStoreTarget,
    val: &TypedRegister,
) {
    let gep = backend.fun.gen_reg();
    writeln!(
        out,
        "{indent}{gep} = getelementptr {}, ptr {}, {GEP_INDEX_WORD} {}",
        target.elem_llvm, target.ptr, target.offset
    )
    .ok();
    let store_val = backend.coerce_scalar_store_value(
        out,
        indent,
        super::helpers::ScalarStoreValue {
            val,
            want_ty: &target.pointee,
            slot_llvm_ty: &target.elem_llvm,
        },
    );
    let vol_prefix = if target.volatile { "volatile " } else { "" };
    writeln!(
        out,
        "{indent}store {vol_prefix}{} {store_val}, ptr {gep}",
        target.elem_llvm
    )
    .ok();
}

fn adapt_word_store_value(
    backend: &mut LlvmBackend,
    out: &mut String,
    indent: &str,
    val: &TypedRegister,
    slot_ty: &str,
) -> String {
    backend.harvest_emitted_widths(out);
    let actual = backend
        .fun
        .value_llvm_ty
        .get(&val.name)
        .cloned()
        .unwrap_or_else(|| backend.llvm_type(&val.ty));
    if actual == "ptr" {
        let r = backend.fun.gen_reg();
        writeln!(out, "{indent}{r} = ptrtoint ptr {} to {slot_ty}", val.name).ok();
        backend
            .fun
            .record_value_width(r.clone(), slot_ty.to_string());
        return r;
    }
    if actual == slot_ty {
        return val.name.clone();
    }
    if actual.starts_with('i') && slot_ty.starts_with('i') {
        if let Some(converted) = backend.convert_int_width(out, indent, &val.name, &actual, slot_ty)
        {
            return converted;
        }
    }
    let universe = backend.ctx.type_universe.clone();
    backend.ensure_typed_value(
        out,
        indent,
        slot_ty,
        &val.name,
        Some(val.ty.clone()),
        universe.as_ref(),
    )
}

fn store_word_pointer_value(
    backend: &mut LlvmBackend,
    out: &mut String,
    indent: &str,
    target: &PointerStoreTarget,
    val: &TypedRegister,
) {
    let slot_ty = format!("i{}", backend.ctx.int_bits);
    let gep = backend.fun.gen_reg();
    writeln!(
        out,
        "{indent}{gep} = getelementptr {slot_ty}, ptr {}, {GEP_INDEX_WORD} {}",
        target.ptr, target.offset
    )
    .ok();
    let store_val = adapt_word_store_value(backend, out, indent, val, &slot_ty);
    let vol_prefix = if target.volatile { "volatile " } else { "" };
    writeln!(
        out,
        "{indent}store {vol_prefix}{slot_ty} {store_val}, ptr {gep}"
    )
    .ok();
}

/// Store through a dereferenced pointer. Shared with the convergence-loop
/// emitter; the receiver is always an address, so it is canonicalised rather
/// than assumed to already be LLVM `ptr`.
pub(crate) fn emit_pointer_deref_store(
    backend: &mut LlvmBackend,
    out: &mut String,
    indent: &str,
    ptr_reg: &TypedRegister,
    val: &TypedRegister,
) {
    let store_ptr = backend.canonical_ptr(out, indent, &ptr_reg.name);
    // 2026-12-18 (#309): a declared scalar pointee drives value semantics.
    // The old store used the RHS's emitted type, so `*p = base + i` into
    // Ptr<Float> stored i64 bits rather than converting with sitofp.
    if let Type::Ptr(inner) | Type::PtrConst(inner) = &ptr_reg.ty {
        if scalar_pointee(backend, inner) {
            let pointee = (**inner).clone();
            let store_ty = backend.llvm_type(&pointee);
            let store_val = backend.coerce_scalar_store_value(
                out,
                indent,
                super::helpers::ScalarStoreValue {
                    val,
                    want_ty: &pointee,
                    slot_llvm_ty: &store_ty,
                },
            );
            writeln!(
                out,
                "{}store {} {}, ptr {}",
                indent, store_ty, store_val, store_ptr
            )
            .ok();
            return;
        }
    }
    let store_ty = backend.llvm_type(&val.ty);
    writeln!(
        out,
        "{}store {} {}, ptr {}",
        indent, store_ty, val.name, store_ptr
    )
    .ok();
}

pub(crate) fn emit_assign_statement(
    backend: &mut LlvmBackend,
    out: &mut String,
    indent: &str,
    lhs: &Expr,
    value: &AssignValue<'_>,
) -> TypedRegister {
    // The dispatch reads the AST shapes (provenance/collection targets); the
    // dual value only changes how the RHS leaves are emitted.
    let rhs: &Expr = match value {
        AssignValue::Ast(a) => a,
        AssignValue::Hir(_, a) => a,
    };
    // PE-2 state-load cache: a direct scalar state store invalidates exactly
    // its own slot below. Every other target shape (index, deref, field,
    // pooled/self column, object seed) may alias an unknown state slice and
    // therefore clears the cache. A plain local store cannot reach `%State`.
    let local_store = matches!(
        lhs,
        Expr::Identifier(name) if backend.fun.let_bindings.contains_key(name)
    );
    let direct_state_store = matches!(
        lhs,
        Expr::Identifier(name)
            if backend.fun.self_prefix.is_none()
                && backend.ctx.field_index_map.contains_key(name)
                && !backend.fun.let_bindings.contains_key(name)
                && !backend.ctx.obj_instance_inits.contains_key(name)
    );
    if !local_store && !direct_state_store {
        backend.fun.invalidate_state_value_cache();
    }
    // 2026-12-09 (W1, plan 2026-12-09-hardware-closure-and-allocation.md):
    // Device field assignment — `uart.data = 42` emits a `VolatileStore#` at
    // the derived offset (base + field offset). The LHS is a Field access
    // whose receiver is a device declaration.
    if let Expr::Field(receiver, field_name) = lhs {
        if let Expr::Identifier(ref dev_name) = **receiver {
            if let Some(dev) = backend.devices.get(dev_name.as_str()) {
                if let Some(f) = dev.fields.iter().find(|f| f.name == *field_name) {
                    let addr = dev.base_address + f.offset as u64;
                    let field_ty = f.ty.clone();
                    let llvm_ty = backend.llvm_type(&field_ty);
                    let rhs_reg = backend.emit_expr(out, rhs, indent);
                    let ptr = backend.fun.gen_reg();
                    backend.inttoptr_word(out, indent, &ptr, &addr.to_string());
                    writeln!(
                        out,
                        "{}store volatile {} {}, ptr {}",
                        indent, llvm_ty, rhs_reg.name, ptr
                    )
                    .ok();
                    return TypedRegister {
                        name: rhs_reg.name.clone(),
                        ty: field_ty,
                    };
                }
            }
        }
    }
    // 2026-07-17: Pop: `x <- &queue` → Assign(Identifier(x), AddrOf(source)).
    // Detect this pattern BEFORE emitting the RHS (which would get the
    // address, not the popped value). Emit the ring buffer pop directly.
    // 2026-07-18: Pop — emit call @fn_name(handle), store result to lhs.
    // 2026-07-20: Uses find_extract_strategy (reads OperatorDef from context).
    if let Expr::AddrOf(source) = rhs {
        let strat = backend
            .find_extract_strategy(source)
            .or_else(|| backend.find_extract_strategy(rhs));
        let Some(op_def) = strat else {
            return TypedRegister {
                name: backend.fun.gen_reg(),
                ty: Type::void(),
            };
        };
        let Some(result) =
            emit_strategy_fn_call(backend, out, indent, source, &op_def.clone(), None, None)
        else {
            return TypedRegister {
                name: backend.fun.gen_reg(),
                ty: Type::void(),
            };
        };
        // Store popped result to the LHS variable.
        let Expr::Identifier(name) = lhs else {
            return TypedRegister {
                name: result,
                ty: Type::int(),
            };
        };
        let slot_bound = backend.fun.let_bindings.get(name).cloned();
        if let Some(reg) = slot_bound {
            // 2026-11-28 (RC1): the pop lane hardcoded `store i64` — but the
            // slot may be an i32 alloca (a wasm32 Int binding) and `result`
            // may carry an i32 record. Adapt to the SLOT's recorded type via
            // the value's record (piggybank member-exit store failure).
            let narrow = backend.fun.narrowed_slots.get(&reg).cloned();
            let slot_ty = narrow.clone().unwrap_or_else(|| {
                backend
                    .fun
                    .let_binding_types
                    .get(name)
                    .map(|t| backend.llvm_type(t))
                    .unwrap_or_else(|| "i64".to_string())
            });
            let adapted = if let Some(width) = narrow.as_deref() {
                let value = TypedRegister {
                    name: result.to_string(),
                    ty: crate::ast::Type::int(),
                };
                backend.convert_signed_int_for_slot(out, indent, &value, width)
            } else {
                backend.adapt_emitted_to_width(out, indent, &result, &slot_ty)
            };
            writeln!(out, "{}store {} {}, ptr {}", indent, slot_ty, adapted, reg).ok();
        } else if backend.ctx.field_index_map.contains_key(name) {
            backend.emit_state_store_i64(out, indent, name, &result);
        }
        return TypedRegister {
            name: result,
            ty: Type::int(),
        };
    }

    // 2026-10-25: a list literal assigned to a typed target needs the
    // target's collection witness, exactly like a typed let. Without
    // this, `server_ratings = []` reached the generic list arm and
    // panicked (recommender login reset path).
    let target_ty = match lhs {
        Expr::Identifier(name) => backend
            .fun
            .let_binding_types
            .get(name)
            .cloned()
            .or_else(|| {
                backend
                    .ctx
                    .field_index_map
                    .get(name)
                    .and_then(|idx| backend.ctx.field_briev_types.get(*idx).cloned())
            }),
        _ => None,
    };
    // 2026-12-23: assignment to a declared float binding/field lands a direct
    // literal at the target width in one step (the same rule as a `let`).
    backend.fun.pending_float_width = None;
    backend.prime_float_literal_width(target_ty.as_ref(), rhs);
    let val = if let (Some(ty), crate::ast::Expr::List(_)) = (target_ty.as_ref(), rhs) {
        if let Some((value, _)) = backend.construct_local_collection(out, indent, ty, rhs) {
            value
        } else {
            emit_assign_value(backend, out, indent, value)
        }
    } else {
        emit_assign_value(backend, out, indent, value)
    };
    backend.fun.pending_float_width = None;
    match lhs {
        Expr::Identifier(name) => {
            // 2026-08-07 (object instance pools): a bare member
            // target in an UNPACKED member body writes the instance's
            // top-level slot — `total = 1` in `st`'s member → the
            // `st.total` field.
            // 2026-08-18 (param/field shadowing, WRITE side): a
            // member-body PARAMETER or local shadows a same-named
            // instance field on WRITES too — symmetric with the read
            // guard in emit_expr.rs. Without this, `cap = cap + 100`
            // READ the param but STORED into the `{prefix}.cap`
            // column (read and write resolved to different storage —
            // lexical scoping must resolve both sides identically). A
            // shadowed name falls through to the local-binding store
            // below (which allocas the param/local). Nulling the
            // prefix is the flat way to skip the field path.
            let pooled_prefix = if backend.fun.let_bindings.contains_key(name) {
                None
            } else {
                backend.fun.self_prefix.clone()
            };
            if let Some((prefix, row_reg)) = pooled_prefix {
                let slot = format!("{}.{}", prefix, name);
                if let Some(&idx) = backend.ctx.field_index_map.get(&slot) {
                    let field_ty = backend.ctx.field_types[idx].clone();
                    // 2026-08-07 (object instance pools): a DEPENDENT
                    // column is a heap buffer — load the buffer
                    // address from the slot and GEP the row inside it
                    // (mirrors emit_instance_column_row's heap path).
                    let gep = if let Some(elem_ty) = backend.ctx.heap_columns.get(&idx).cloned() {
                        let base = backend.emit_state_gep(out, indent, "m", "%state", idx);
                        let addr = backend.fun.gen_reg();
                        writeln!(out, "{}{} = load i64, ptr {}", indent, addr, base).ok();
                        let buf = backend.fun.gen_reg();
                        backend.inttoptr_word(out, indent, &buf, &addr.to_string());
                        let row = backend.fun.gen_reg();
                        writeln!(
                            out,
                            "{}{} = getelementptr {}, ptr {}, i64 {}",
                            indent, row, elem_ty, buf, row_reg
                        )
                        .ok();
                        let field_ty = elem_ty.clone();
                        row
                    } else {
                        let base = backend.emit_state_gep(out, indent, "m", "%state", idx);
                        let gep = backend.fun.gen_reg();
                        let col_ty = backend.ctx.field_types[idx].clone();
                        writeln!(
                            out,
                            "{}{} = getelementptr {}, ptr {}, i64 0, i64 {}",
                            indent, gep, col_ty, base, row_reg
                        )
                        .ok();
                        gep
                    };
                    // 2026-11-03 (Proof 3 condition 2): a pooled column
                    // outlives the producing frame — own enum images.
                    let slot_briev_ty = backend.ctx.field_briev_types.get(idx).cloned();
                    let val = match slot_briev_ty.as_ref() {
                        Some(ty) => own_enum_for_state(backend, out, indent, ty, &val),
                        None => val,
                    };
                    // Mirror the standard top-level field store: use the
                    // slot's actual LLVM type and box Ptr/float values.
                    let val_ty = backend.llvm_type(&val.ty);
                    if val_ty == field_ty {
                        writeln!(
                            out,
                            "{}store {} {}, ptr {}",
                            indent, field_ty, val.name, gep
                        )
                        .ok();
                    } else {
                        let boxed = backend.adapt_to_i64(out, indent, &val);
                        writeln!(out, "{}store i64 {}, ptr {}", indent, boxed, gep).ok();
                    }
                    backend
                        .fun
                        .last_val_temps
                        .insert(name.clone(), val.name.clone());
                    backend
                        .fun
                        .last_val_types
                        .insert(name.clone(), val.ty.clone());
                    return TypedRegister {
                        name: val.name,
                        ty: Type::void(),
                    };
                }
            }
            // A top-level pooled/unpacked instance (`server`) is a
            // set of state columns, not one scalar slot. Assigning a
            // returned instance value must split it back into those
            // columns; otherwise the assignment is silently dropped
            // and the next node firing reads the pre-call snapshot.
            if backend.ctx.obj_instance_inits.contains_key(name)
                && backend.emit_instance_seed_from_value(out, indent, name, &val)
            {
                backend
                    .fun
                    .last_val_temps
                    .insert(name.clone(), val.name.clone());
                backend
                    .fun
                    .last_val_types
                    .insert(name.clone(), val.ty.clone());
                return TypedRegister {
                    name: val.name,
                    ty: Type::void(),
                };
            }
            // 2026-07-31 (A5): obj member `self` slot write — a bare
            // slot name in a member body stores to self+offset.
            // 2026-08-18: same shadow guard as above for the BOXED
            // self-slot write — a shadowed name writes its own alloca,
            // never the receiver's field slot.
            let self_binding = if backend.fun.let_bindings.contains_key(name) {
                None
            } else {
                backend.fun.self_binding.clone()
            };
            if let Some((self_type, self_ptr)) = &self_binding {
                let is_self_slot = backend
                    .ctx
                    .struct_types
                    .get(self_type)
                    .map_or(false, |f| f.iter().any(|(n, _)| n == name));
                if is_self_slot {
                    let offset = backend.lookup_field_offset(self_type, name);
                    let gep = backend.fun.gen_reg();
                    writeln!(
                        out,
                        "{}{} = getelementptr i8, ptr {}, i64 {}",
                        indent, gep, self_ptr, offset
                    )
                    .ok();
                    let (slot_ty, _) = backend
                        .ctx
                        .struct_types
                        .get(self_type)
                        .and_then(|f| f.iter().find(|(n, _)| n == name))
                        .map(|(_, ty)| (ty.clone(), ()))
                        .unwrap_or((Type::int(), ()));
                    // 2026-08-13 (Phase 5): an `atomic` self-slot stores
                    // with an atomic store.
                    if let Some(ordering) = backend.atomic_field_ordering(self_type, name) {
                        let salt = if matches!(slot_ty, Type::Ptr(_)) {
                            format!("i{}", backend.ctx.int_bits)
                        } else {
                            backend.llvm_type(&slot_ty)
                        };
                        let sasz = crate::backend::llvm::types::type_size(
                            &slot_ty,
                            backend.ctx.type_universe.as_ref(),
                        )
                        .max(1);
                        let store_val = backend.ensure_typed_value(
                            out,
                            indent,
                            &salt,
                            &val.name,
                            Some(val.ty.clone()),
                            backend.ctx.type_universe.clone().as_ref(),
                        );
                        writeln!(
                            out,
                            "{}store atomic {} {}, ptr {} {}, align {}",
                            indent, salt, store_val, gep, ordering, sasz
                        )
                        .ok();
                        backend
                            .fun
                            .last_val_temps
                            .insert(name.clone(), val.name.clone());
                        backend
                            .fun
                            .last_val_types
                            .insert(name.clone(), val.ty.clone());
                        return TypedRegister {
                            name: val.name,
                            ty: Type::void(),
                        };
                    }
                    // 2026-08-13 (pack): a packed self-slot stores its
                    // bit-slice (L-M-S for sub-byte, plain aligned
                    // store for whole-byte) — skip the scalar packing.
                    if let Some(pf) = backend.packed_field(self_type, name) {
                        out.push_str(&backend.emit_packed_field_store(indent, &gep, &pf, &val));
                        backend
                            .fun
                            .last_val_temps
                            .insert(name.clone(), val.name.clone());
                        backend
                            .fun
                            .last_val_types
                            .insert(name.clone(), val.ty.clone());
                        return TypedRegister {
                            name: val.name,
                            ty: Type::void(),
                        };
                    }
                    // 2026-11-03 (Proof 3 condition 2): an instance slot
                    // outlives the producing frame — own enum images.
                    let val = own_enum_for_state(backend, out, indent, &slot_ty, &val);
                    // 2026-08-01 (D3): a Ptr-typed self-slot stores the
                    // HANDLE at i{int_bits} (the value is already
                    // ptrtoint'd) — not `ptr`, matching the self-slot
                    // read. 2026-08-11: width-aware — a wasm32 pointer
                    // slot is i32, not hardcoded i64.
                    let llvm_ty = if matches!(slot_ty, Type::Ptr(_)) {
                        format!("i{}", backend.ctx.int_bits)
                    } else {
                        backend.llvm_type(&slot_ty)
                    };
                    let store_val = backend.coerce_scalar_store_value(
                        out,
                        indent,
                        super::helpers::ScalarStoreValue {
                            val: &val,
                            want_ty: &slot_ty,
                            slot_llvm_ty: &llvm_ty,
                        },
                    );
                    writeln!(
                        out,
                        "{}store {} {}, ptr {}",
                        indent, llvm_ty, store_val, gep
                    )
                    .ok();
                    backend
                        .fun
                        .last_val_temps
                        .insert(name.clone(), val.name.clone());
                    backend
                        .fun
                        .last_val_types
                        .insert(name.clone(), val.ty.clone());
                    return TypedRegister {
                        name: val.name,
                        ty: Type::void(),
                    };
                }
            }
            // 2026-08-12 (slice 4): a FLAT dotted state field
            // (`main.count = ...` from the component-instance rewrite)
            // stores through the state slot. Previously this fell
            // through and the assignment was silently DROPPED (the web
            // counter's increment never moved the count; the volatile
            // swan-song store to ptr 0 was all that remained).
            // 2026-10-17 (plain storage): a plain let stores to its
            // @global — BEFORE the field gate (this is exactly the
            // site whose `contains_key` gate silently DROPPED the
            // `stdout_buf = Alloc#(...)` seed in the first plain run;
            // R1 in the protocol's risk register).
            // A bound local/parameter shadows a same-named global storage
            // slot. Read emission already honours that lexical rule; writes
            // must too, or a pure defn emits a `%state` store without a state
            // parameter (invalid IR) and a txn silently mutates the wrong slot.
            let shadowed_by_local = backend.fun.let_bindings.contains_key(name);
            if !shadowed_by_local && backend.ctx.plain_lets.contains(name) {
                // 2026-11-03 (Proof 3 condition 2): plain globals are
                // longer-lived than the producing frame — own the image.
                let target_ty = backend
                    .ctx
                    .plain_global_types
                    .get(name)
                    .map(|(ty, _)| ty.clone())
                    .unwrap_or_else(Type::int);
                let owned = own_enum_for_state(backend, out, indent, &target_ty, &val);
                // 2026-12-18 (#309): convert to the declared global's value
                // domain before the storage/ABI boundary. The old raw store
                // emitted `store float` of an i64 register for `x = n + 1`.
                let owned = backend.coerce_register_value(out, indent, &owned, &target_ty);
                backend.emit_state_store_i64(out, indent, name, &owned.name.clone());
                // 2026-12-15 (#255): as for a reactor field, an emitted
                // store commits the value to memory. This assignment's SSA
                // value cannot be forwarded through a loop or conditional
                // merge. Reintroduce forwarding only with memory and
                // dominance facts for each use.
                return TypedRegister {
                    name: val.name,
                    ty: Type::void(),
                };
            }
            if !shadowed_by_local && backend.ctx.field_index_map.contains_key(name) {
                // 2026-08-22 (Phase 3b): a structural-sum FIELD stores
                // the tagged handle — box a member value at the seam.
                let fidx = *backend.ctx.field_index_map.get(name).unwrap();
                let field_briev_ty = backend
                    .ctx
                    .field_briev_types
                    .get(fidx)
                    .cloned()
                    .unwrap_or_else(Type::int);
                let val = if matches!(field_briev_ty, Type::Union(_)) && field_briev_ty != val.ty {
                    backend.wrap_union_value(out, indent, &val, &field_briev_ty)
                } else {
                    val
                };
                // 2026-08-13 (merge fix): adapt the value to the SLOT's
                // LLVM type before storing. A String/Data value is a
                // `ptr` that must be ptrtoint'd to the i64 slot, a Bool
                // value boxes to i64 but the slot is i8 (trunc), a Float
                // value bitcasts to the i64 slot. Struct/collection
                // HANDLES are already i64 and pass through unchanged
                // (ensure_typed_value). Previously the raw value was
                // stored (`store i64 %ptr`) — an LLVM type error on
                // String state fields (node_bridge.save, main's
                // flat-dotted branch).
                // 2026-11-03 (Proof 3 condition 2): a state slot outlives
                // the producing frame — an enum image must be owned first.
                let val = own_enum_for_state(backend, out, indent, &field_briev_ty, &val);
                let fidx = *backend.ctx.field_index_map.get(name).unwrap();
                let fty = backend
                    .ctx
                    .field_types
                    .get(fidx)
                    .cloned()
                    .unwrap_or_else(|| "i64".to_string());
                let store_val = backend.coerce_scalar_store_value(
                    out,
                    indent,
                    super::helpers::ScalarStoreValue {
                        val: &val,
                        want_ty: &field_briev_ty,
                        slot_llvm_ty: &fty,
                    },
                );
                backend.emit_state_store_i64(out, indent, name, &store_val);
                // NOTE: do NOT insert into last_val_temps here —
                // that map persists across txn emissions (only
                // emit_member_body saves/restores it), so a stale
                // register would leak into a later txn's contract
                // read (the undefined-%t12 reset_0 regression). The
                // state slot is the source of truth; a subsequent read
                // loads it.
                return TypedRegister {
                    name: val.name,
                    ty: Type::void(),
                };
            }
            // 2026-07-18: Push — emit call @fn_name(handle, val).
            // 2026-07-20: Uses find_insert_strategy (reads OperatorDef from context).
            // 2026-07-31 (A6): when the InsertAt op is bound to an obj
            // member (`op InsertAt: push(#Lh, #Rh)`), emit a self-bound
            // member call instead of the free-function marker dispatch.
            if super::collection_assignment::emit_collection_rebind(
                backend, out, indent, name, &val,
            ) {
                return TypedRegister {
                    name: val.name,
                    ty: Type::void(),
                };
            }
            let insert_strat = backend.find_insert_strategy(lhs).cloned();
            if let Some(op_def) = &insert_strat {
                if emit_strategy_member_call(
                    backend,
                    out,
                    indent,
                    lhs,
                    op_def,
                    Some(&val.name),
                    Some(&val.ty),
                )
                .is_none()
                {
                    emit_strategy_fn_call(
                        backend,
                        out,
                        indent,
                        lhs,
                        op_def,
                        Some(&val.name),
                        Some(&val.ty),
                    );
                }
            } else if let Some(reg) = backend.fun.let_bindings.get(name).cloned() {
                // 2026-07-18: If the binding is a value register (not an alloca),
                // the variable is being mutated — create an alloca and redirect.
                let slot = backend.local_storage_slot(out, indent, name, reg);
                // 2026-10-05 (BUGS.md int-literal-float-init): the
                // slot type comes from the BINDING (declared Float);
                // the value register must match it — an Int rhs into
                // a Float local stores sitofp(value), never the raw
                // i64 register under a float store.
                let bind_ty = backend
                    .fun
                    .let_binding_types
                    .get(name)
                    .cloned()
                    .unwrap_or_else(|| val.ty.clone());
                let coerced = backend.coerce_register_value(out, indent, &val, &bind_ty);
                // 2026-12-26 (PE-5 C3): store through the physical width of a
                // narrowed private scalar slot (see width_narrow.rs).
                let narrow = backend.fun.narrowed_slots.get(&slot).cloned();
                let store_ty = narrow
                    .clone()
                    .unwrap_or_else(|| backend.llvm_type(&coerced.ty));
                // The slot holds the value representation: a struct value is
                // the boxed word handle, the slot is the `ptr` image address
                // (issue #205). A fixed-array RHS may be an exposed place
                // address; load the aggregate image before storing the value.
                let store_val = if let Some(width) = narrow.as_deref() {
                    backend.convert_signed_int_for_slot(out, indent, &coerced, width)
                } else if matches!(bind_ty, Type::Vector(..)) {
                    backend.fixed_array_value(out, indent, &coerced, &store_ty)
                } else {
                    backend.adapt_emitted_to_slot(out, indent, &coerced, &store_ty)
                };
                writeln!(
                    out,
                    "{}store {} {}, ptr {}",
                    indent, store_ty, store_val, slot
                )
                .ok();
            // 2026-07-14: Handle MMIO and regular state field assignments
            } else if let Some(&addr) = backend.ctx.mmio_fields.get(name) {
                let ptr = backend.fun.gen_reg();
                backend.inttoptr_word(out, indent, &ptr, &addr.to_string());
                // 2026-07-14: volatile store type must match val.ty — hardcoded i64 breaks MMIO bools
                let store_ty = backend.llvm_type(&val.ty);
                writeln!(
                    out,
                    "{}store volatile {} {}, ptr {}",
                    indent, store_ty, val.name, ptr
                )
                .ok();
            } else if let Some(&idx) = backend.ctx.field_index_map.get(name) {
                let ptr = backend.emit_state_gep(out, indent, "as", "%state", idx);
                // 2026-07-19: Store with native type from field_types.
                // When the value's LLVM type matches the field type, store
                // directly (no boxing). Otherwise box via adapt_to_i64.
                let field_ty = &backend.ctx.field_types[idx];
                let val_ty = backend.llvm_type(&val.ty);
                if val_ty == *field_ty {
                    writeln!(
                        out,
                        "{}store {} {}, ptr {}",
                        indent, field_ty, val.name, ptr
                    )
                    .ok();
                } else {
                    let boxed = backend.adapt_to_i64(out, indent, &val);
                    writeln!(out, "{}store i64 {}, ptr {}", indent, boxed, ptr).ok();
                }
            }
        }
        // 2026-07-17: Push: `&queue <- value` → Assign(AddrOf(target), value).
        // The `&` on the LHS is optional — the type-based check above handles
        // the bare-identifier case. The AddrOf arm is kept for explicit usage.
        // 2026-07-17: Dereference-assign: `*ptr = val`. Compute the
        // pointer address and store the value through it. Supports
        // pointer-offset arithmetic (buf + N) via GEP in emit_expr.
        Expr::Deref(inner) => {
            let ptr_reg = backend.emit_expr(out, inner, indent);
            emit_pointer_deref_store(backend, out, indent, &ptr_reg, &val);
        }
        // 2026-07-17: Pointer-indexed store — data[idx] = val.
        // Emits inttoptr + GEP + store for Ptr-typed objects.
        // List/tuple literals need idx+1 (slot 0 = length header).
        Expr::Index(obj, idx) => {
            // 2026-07-31 (A4): array state-field store
            // (`f[i] = v` where f: Float[16]) and the Ptr/collection
            // store. Flattened with guard clauses — see
            // emit_array_state_store.
            if emit_array_state_store(backend, out, indent, obj, idx, &val) {
                return TypedRegister {
                    name: val.name,
                    ty: Type::void(),
                };
            }
            // 2026-07-31 (A5): obj member `self` ARRAY slot store —
            // `data[i] = v` in a member body.
            if emit_self_slot_array_store(backend, out, indent, obj, idx, &val) {
                return TypedRegister {
                    name: val.name,
                    ty: Type::void(),
                };
            }
            let obj_reg = backend.emit_expr(out, obj, indent);
            if super::collection_assignment::emit_collection_index_store(
                backend,
                out,
                indent,
                super::collection_assignment::IndexStore {
                    receiver: &obj_reg,
                    index: idx,
                    value: &val,
                },
            ) {
                return TypedRegister {
                    name: val.name,
                    ty: Type::void(),
                };
            }
            // 2026-08-07 (Phase 7): a multi-dim ROW VIEW store —
            // `m[i][j] = v`: the outer obj is `Index(m, i)`, whose
            // register is a ptr into the aggregate (typed Vector with
            // the remaining dims). GEP the row at `j` + store.
            if let Type::Vector(inner, dims) = &obj_reg.ty {
                if !dims.is_empty() {
                    let idx_reg = backend.emit_expr(out, idx, indent);
                    let agg_ty = backend
                        .vector_array_llvm_type(&obj_reg.ty)
                        .unwrap_or_else(|| "i64".to_string());
                    // 2026-12-12 (D2): the receiver's register is the loaded
                    // aggregate VALUE for a local fixed array; a GEP base must
                    // be a pointer. Same substitution as the read path.
                    let base = backend.index_base_address(out, indent, obj, &obj_reg);
                    let elem = backend.fun.gen_reg();
                    let gep_idx = backend.gep_index(out, indent, &idx_reg);
                    writeln!(
                        out,
                        "{}{} = getelementptr {}, ptr {}, i64 0, i64 {}",
                        indent, elem, agg_ty, base, gep_idx
                    )
                    .ok();
                    let inner_llvm = backend.array_element_llvm_type(inner);
                    if backend.emit_non_scalar_store(out, indent, (&elem, inner, &inner_llvm), &val)
                    {
                        return TypedRegister {
                            name: val.name,
                            ty: Type::void(),
                        };
                    }
                    let store_val = backend.coerce_scalar_store_value(
                        out,
                        indent,
                        super::helpers::ScalarStoreValue {
                            val: &val,
                            want_ty: inner,
                            slot_llvm_ty: &inner_llvm,
                        },
                    );
                    writeln!(
                        out,
                        "{}store {} {}, ptr {}",
                        indent, inner_llvm, store_val, elem
                    )
                    .ok();
                    return TypedRegister {
                        name: val.name,
                        ty: Type::void(),
                    };
                }
            }
            let store = PointerIndexStore {
                obj,
                obj_reg: &obj_reg,
                idx,
                val: &val,
            };
            if emit_pointer_index_store(backend, out, indent, &store) {
                return TypedRegister {
                    name: val.name,
                    ty: Type::void(),
                };
            }
        }
        // 2026-08-01 (D3): field store — `obj.name = val`. The receiver
        // register holds the struct ADDRESS (struct self-slot, local
        // struct, or a nested Field returning the sub-struct address);
        // GEP the field offset and store. Ptr-typed fields store the
        // i64 handle. Previously this fell to `_ => {}` and the store
        // was silently dropped (List's `inner.data = Malloc#(...)`).
        Expr::Field(obj, name) => {
            // 2026-08-12 (Iterable protocol, slice 2 gap 2): a POOLED
            // instance target (`c.count = 5`) stores into the
            // `{base}.{name}` column at row 0 — emitting the receiver
            // as a box handle produces an undefined `@c` global.
            if let Expr::Identifier(rname) = obj.as_ref() {
                if let Some((base, row_reg)) = backend.instance_prefix_for(rname) {
                    let slot = format!("{}.{}", base, name);
                    if let Some(&idx) = backend.ctx.field_index_map.get(&slot) {
                        let col_ty = backend.ctx.field_types[idx].clone();
                        let base_gep = backend.emit_state_gep(out, indent, "m", "%state", idx);
                        let gep = backend.fun.gen_reg();
                        writeln!(
                            out,
                            "{}{} = getelementptr {}, ptr {}, i64 0, i64 {}",
                            indent, gep, col_ty, base_gep, row_reg
                        )
                        .ok();
                        let field_ty = backend.ctx.field_briev_types[idx].clone();
                        let llvm_ty = backend.llvm_type(&field_ty);
                        if matches!(field_ty, Type::Ptr(_)) {
                            let handle = backend.pointer_handle_of(out, indent, &val);
                            let ptr = backend.pointer_from_handle(out, indent, &handle);
                            writeln!(out, "{}store ptr {}, ptr {}", indent, ptr, gep).ok();
                        } else {
                            let store_val = backend.coerce_scalar_store_value(
                                out,
                                indent,
                                super::helpers::ScalarStoreValue {
                                    val: &val,
                                    want_ty: &field_ty,
                                    slot_llvm_ty: &llvm_ty,
                                },
                            );
                            writeln!(
                                out,
                                "{}store {} {}, ptr {}",
                                indent, llvm_ty, store_val, gep
                            )
                            .ok();
                        }
                        return TypedRegister {
                            name: val.name,
                            ty: Type::void(),
                        };
                    }
                }
            }
            // 2026-08-23 (bugfix): `(*p).field = v` — the receiver
            // through a deref'd struct pointer is its boxed i64
            // address (see LlvmBackend::deref_struct_receiver); no
            // by-value load.
            let obj_reg = match backend.deref_struct_receiver(out, indent, obj) {
                Some(r) => r,
                None => backend.emit_expr(out, obj, indent),
            };
            let Some(obj_key) = backend.resolve_obj_key(&obj_reg.ty) else {
                return TypedRegister {
                    name: val.name,
                    ty: Type::void(),
                };
            };
            let offset = backend.lookup_field_offset(&obj_key, name);
            let ptr = backend.fun.gen_reg();
            let recv_llvm = backend.llvm_type(&obj_reg.ty);
            let recv_hw = match recv_llvm.as_str() {
                "i8" | "i16" | "i32" | "i64" => recv_llvm.clone(),
                _ => "i64".to_string(),
            };
            writeln!(
                out,
                "{}{} = inttoptr {} {} to ptr",
                indent, ptr, recv_hw, obj_reg.name
            )
            .ok();
            let gep = backend.fun.gen_reg();
            writeln!(
                out,
                "{}{} = getelementptr i8, ptr {}, i64 {}",
                indent, gep, ptr, offset
            )
            .ok();
            // 2026-08-13 (Phase 5): an `atomic` state-field store.
            // `obj.f = obj.f + c` / `obj.f = obj.f - c` lower to
            // atomicrmw add/sub (read-modify-write); anything else is
            // an atomic store (SPEC §8.2).
            if let Some(ordering) = backend.atomic_field_ordering(&obj_key, name) {
                let field_ty = backend
                    .ctx
                    .struct_types
                    .get(&obj_key)
                    .and_then(|f| f.iter().find(|(n, _)| n == name))
                    .map(|(_, ty)| ty.clone())
                    .unwrap_or_else(|| Type::int());
                let alt = if matches!(field_ty, Type::Ptr(_)) {
                    format!("i{}", backend.ctx.int_bits)
                } else {
                    backend.llvm_type(&field_ty)
                };
                // 2026-11-28 (RC1): the value's spelling is its record — an
                // i32-recorded add fed `store atomic i64 <i32>` (spsc_smoke's
                // queue cell). ensure_typed_value then converts honestly.
                backend.harvest_emitted_widths(out);
                let alt = backend
                    .fun
                    .value_llvm_ty
                    .get(&val.name)
                    .filter(|w| w.starts_with('i'))
                    .cloned()
                    .unwrap_or(alt);
                let asz = crate::backend::llvm::types::type_size(
                    &field_ty,
                    backend.ctx.type_universe.as_ref(),
                )
                .max(1);
                let rmw = match rhs {
                    Expr::BinaryOp(op, l, r)
                        if matches!(
                            op,
                            crate::ast::BinaryOpKind::Add | crate::ast::BinaryOpKind::Sub
                        ) =>
                    {
                        let same_field = matches!(l.as_ref(), Expr::Field(r2, f2) if **r2 == **obj && f2 == name);
                        if same_field {
                            let cval = backend.emit_expr(out, r, indent);
                            let op_name = if matches!(op, crate::ast::BinaryOpKind::Add) {
                                "add"
                            } else {
                                "sub"
                            };
                            Some((op_name, cval.name))
                        } else {
                            None
                        }
                    }
                    _ => None,
                };
                if let Some((op_name, cval)) = rmw {
                    let old = backend.fun.gen_reg();
                    writeln!(
                        out,
                        "{}{} = atomicrmw {} ptr {}, i64 {} {}",
                        indent, old, op_name, gep, cval, ordering
                    )
                    .ok();
                } else {
                    let store_val = backend.ensure_typed_value(
                        out,
                        indent,
                        &alt,
                        &val.name,
                        Some(val.ty.clone()),
                        backend.ctx.type_universe.clone().as_ref(),
                    );
                    writeln!(
                        out,
                        "{}store atomic {} {}, ptr {} {}, align {}",
                        indent, alt, store_val, gep, ordering, asz
                    )
                    .ok();
                }
                return TypedRegister {
                    name: val.name,
                    ty: Type::void(),
                };
            }
            // 2026-08-13 (pack): a packed state-field store writes the
            // bit-slice into the byte image (L-M-S for sub-byte, plain
            // aligned store for whole-byte).
            if let Some(pf) = backend.packed_field(&obj_key, name) {
                out.push_str(&backend.emit_packed_field_store(indent, &gep, &pf, &val));
            } else {
                let field_ty = backend
                    .ctx
                    .struct_types
                    .get(&obj_key)
                    .and_then(|f| f.iter().find(|(n, _)| n == name))
                    .map(|(_, ty)| ty.clone())
                    .unwrap_or_else(|| Type::int());
                // 2026-10-23 (generic collections): a Ptr member stores a
                // real `ptr` slot; loading/storing it as i64 truncated or
                // over-read 4-byte wasm pointers and desynchronized the
                // List data field from its read path.
                let llvm_ty = backend.llvm_type(&field_ty);
                if matches!(field_ty, Type::Vector(..))
                    && backend.store_fixed_array_value(
                        out,
                        indent,
                        super::emit_expr::FixedArrayStoreValue {
                            value: &val,
                            array_ty: &field_ty,
                            destination: &gep,
                        },
                    )
                {
                    return TypedRegister {
                        name: val.name,
                        ty: Type::void(),
                    };
                }
                if backend.emit_non_scalar_store(out, indent, (&gep, &field_ty, &llvm_ty), &val) {
                    return TypedRegister {
                        name: val.name,
                        ty: Type::void(),
                    };
                }
                if matches!(field_ty, Type::Ptr(_)) {
                    let handle = backend.pointer_handle_of(out, indent, &val);
                    let ptr = backend.pointer_from_handle(out, indent, &handle);
                    writeln!(out, "{}store ptr {}, ptr {}", indent, ptr, gep).ok();
                } else {
                    let store_val = backend.coerce_scalar_store_value(
                        out,
                        indent,
                        super::helpers::ScalarStoreValue {
                            val: &val,
                            want_ty: &field_ty,
                            slot_llvm_ty: &llvm_ty,
                        },
                    );
                    writeln!(
                        out,
                        "{}store {} {}, ptr {}",
                        indent, llvm_ty, store_val, gep
                    )
                    .ok();
                }
            }
        }
        _ => {}
    }
    TypedRegister {
        name: val.name,
        ty: Type::void(),
    }
}

/// 2026-11-05 (H4 slice D): the AST Let arm, extracted verbatim with a
/// dual-fueled initializer — `Ast` keeps the legacy path; `Hir` emits covered
/// initializer leaves natively through `emit_hir_operand` (the caller
/// guarantees reconstructibility before any emission). The dispatch still
/// reads the reconstructed AST expression's shape (spawn handles, bare-let
/// slots, collection scaffolds), which drives binding semantics. Undo: inline
/// back into emit_statement's `Let` arm.
pub(crate) enum LetValue<'a> {
    Ast(Option<&'a Expr>),
    Hir(Option<&'a crate::hir::expr::HirExpr>, &'a Expr),
}

fn emit_let_value(
    backend: &mut LlvmBackend,
    out: &mut String,
    indent: &str,
    e: &Expr,
    value: &LetValue<'_>,
) -> TypedRegister {
    if let LetValue::Hir(Some(h), _) = value
        && backend.use_hir_value(h)
        && let Some(reg) = backend.emit_hir_operand(out, h, indent)
    {
        return reg;
    }
    backend.emit_expr(out, e, indent)
}

/// 2026-11-22 (issue #153): the let-value funnel, width-primed. A literal
/// bound to a declared float type is encoded at THAT width (see
/// emit_float_literal_at) — a binary32 hop first would destroy mantissa
/// bits no later widening recovers.
fn emit_let_value_at(
    backend: &mut LlvmBackend,
    out: &mut String,
    indent: &str,
    e: &Expr,
    value: &LetValue<'_>,
    declared: Option<&Type>,
) -> TypedRegister {
    backend.prime_float_literal_width(declared, e);
    // 2026-12-14 (#196): pass this literal's applied key directly to both
    // image writers. The base may store a handle where this instance projects
    // an inline field. Retire when the operand carries its own layout key.
    let reg = backend.with_enum_input(|backend| {
        let (
            Some(Type::Applied(base, args)),
            Expr::StructLiteral {
                type_name, fields, ..
            },
        ) = (declared, e)
        else {
            return emit_let_value(backend, out, indent, e, value);
        };
        if base != type_name || args.is_empty() {
            return emit_let_value(backend, out, indent, e, value);
        }
        let layout = backend.ensure_mono(base, args);
        let key = StructImageKey {
            source: base,
            layout: &layout,
        };
        if let LetValue::Hir(Some(h), _) = value
            && crate::backend::hir_emit_enabled()
            && let crate::hir::expr::HirExprKind::StructLiteral { fields, .. } = &h.kind
        {
            return backend.emit_hir_struct_literal(out, key, fields, indent);
        }
        backend.emit_struct_literal_image(out, key, fields, indent)
    });
    // Defensive: only a literal leaf consumes the prime, so clear whatever
    // survived (a declined HIR operand path can skip the leaf entirely).
    backend.fun.pending_float_width = None;
    reg
}

/// 2026-12-19 (#317): construct a local fixed-size vector from an exact-length
/// list literal. The typechecker admits `let xs: T[N] = [..]` so the backend
/// must materialize the declared aggregate; this is the same stack slot the
/// bare `let xs: T[N];` form allocates, filled element-by-element.
fn emit_local_fixed_vector_literal(
    backend: &mut LlvmBackend,
    out: &mut String,
    indent: &str,
    ty: &Type,
    elements: &[Expr],
    hir_elements: Option<&[crate::hir::expr::HirExpr]>,
) -> Option<TypedRegister> {
    let Type::Vector(inner, dims) = ty else {
        return None;
    };
    if dims.len() != 1 {
        return None;
    }
    let agg_ty = backend.vector_array_llvm_type(ty)?;
    let count = backend.vector_dimension_extent(&dims[0])?;
    if elements.len() != count || elements.is_empty() {
        return None;
    }
    let element_llvm = backend.array_element_llvm_type(inner);
    let index_ty = format!("i{}", backend.ctx.int_bits);
    let slot = backend.fun.gen_reg();
    writeln!(out, "{indent}{slot} = alloca {agg_ty}, align 8").ok();
    for (index, element) in elements.iter().enumerate() {
        let value = hir_elements
            .filter(|_| crate::backend::hir_emit_enabled())
            .and_then(|items| items.get(index))
            .and_then(|h| backend.emit_hir_operand(out, h, indent))
            .unwrap_or_else(|| backend.emit_contextual_operand(out, element, Some(inner), indent));
        let gep = backend.fun.gen_reg();
        writeln!(
            out,
            "{indent}{gep} = getelementptr {agg_ty}, ptr {slot}, {index_ty} 0, {index_ty} {index}"
        )
        .ok();
        if backend.emit_non_scalar_store(out, indent, (&gep, inner, &element_llvm), &value) {
            continue;
        }
        let store_val = backend.coerce_scalar_store_value(
            out,
            indent,
            super::helpers::ScalarStoreValue {
                val: &value,
                want_ty: inner,
                slot_llvm_ty: &element_llvm,
            },
        );
        writeln!(out, "{indent}store {element_llvm} {store_val}, ptr {gep}").ok();
    }
    Some(TypedRegister {
        name: slot,
        ty: ty.clone(),
    })
}

fn constructable_collection(backend: &LlvmBackend, ty: &Type) -> bool {
    match ty {
        Type::Applied(n, _) | Type::Custom(n) => {
            backend.is_coll_type(ty) || backend.is_op_surface_coll(n)
        }
        _ => false,
    }
}

fn track_task_handle(backend: &mut LlvmBackend, name: &str, expr: Option<&Expr>) {
    // 2026-08-26 (async Phase C): a let bound to a defn spawn (or to
    // another task handle) carries the handle — `free` cancels it.
    match expr.as_ref() {
        Some(crate::ast::Expr::Spawn { type_name, .. })
            if backend.ctx.defn_params.contains_key(type_name.as_str()) =>
        {
            backend.fun.task_handle_names.insert(name.to_string());
        }
        Some(crate::ast::Expr::Identifier(src)) if backend.fun.task_handle_names.contains(src) => {
            backend.fun.task_handle_names.insert(name.to_string());
        }
        _ => {}
    }
}

// Bare declarations have no initializer read, so they can bind immediately.
// For initialized declarations the caller first emits the old binding's uses.
fn prepare_guarded_let(
    backend: &mut LlvmBackend,
    out: &mut String,
    indent: &str,
    binding: (&str, &[String]),
    bare: Option<Option<&Type>>,
) -> bool {
    let (name, names) = binding;
    let scoped = backend.fun.guard_declaration(name);
    for other in names.iter().filter(|n| n.as_str() != name) {
        backend.fun.guard_declaration(other);
    }
    if !scoped || names.len() > 1 || !backend.fun.reassigned_lets.contains_key(name) {
        return false;
    }
    if let Some(ty) = bare {
        backend.declare_reassigned_slot(out, indent, name, ty, None);
        return false;
    }
    true
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn emit_let_statement(
    backend: &mut LlvmBackend,
    out: &mut String,
    indent: &str,
    name: &str,
    names: &[String],
    ty: Option<&Type>,
    modifiers: &[crate::ast::Annotation],
    value: &LetValue<'_>,
) -> TypedRegister {
    let expr: Option<&Expr> = match value {
        LetValue::Ast(e) => *e,
        LetValue::Hir(_, a) => Some(a),
    };
    let private_slot = prepare_guarded_let(
        backend,
        out,
        indent,
        (name, names),
        expr.is_none().then_some(ty),
    );
    let is_vol = modifiers.iter().any(|m| m.name == "vol");
    track_task_handle(backend, name, expr);
    // 2026-10-14 (tier2 phase 2): a PRE-DECLARED bare let (the
    // SSA main's reassigned-let entry allocas, BUGS.md 9303) binds
    // the slot DIRECTLY — falling through created a SECOND alloca
    // and the reassigned branch then stored the fresh alloca
    // pointer into the slot (`type 'ptr' but expected 'i64'`).
    // A CONSTRUCTABLE collection bare-let must NOT take this path —
    // it needs the construction below (the pre-declared i64 slot is
    // not a list). Only scalar bare-lets bind the slot directly.
    let bare_coll = expr.is_none() && ty.is_some_and(|t| constructable_collection(backend, t));
    if expr.is_none() && !bare_coll && backend.fun.reassigned_lets.contains_key(name) {
        if let Some(slot) = backend.fun.let_bindings.get(name).cloned() {
            // 2026-12-04 (issue #194 regression): a bare struct let must
            // allocate the struct image and store the handle in the slot.
            // Without this, the slot holds garbage and the first field
            // projection crashes (inttoptr of an uninitialized i64).
            if let Some(t) = ty {
                if let Some(bytes) = backend.inline_struct_bytes(t) {
                    // 2026-12-04 (issue #194 regression): the struct image must
                    // live on the HEAP (not the stack) — the handle may escape
                    // the function (e.g. `term o.a[0]` returns the address).
                    // A stack alloca dangles once the function returns.
                    let image = backend.fun.gen_reg();
                    let hw = format!("i{}", backend.ctx.int_bits);
                    writeln!(
                        out,
                        "{}{} = call ptr @malloc({} {})",
                        indent, image, hw, bytes
                    )
                    .ok();
                    let handle = backend.fun.gen_reg();
                    writeln!(
                        out,
                        "{}{} = ptrtoint ptr {} to {}",
                        indent, handle, image, hw
                    )
                    .ok();
                    writeln!(out, "{}store {} {}, ptr {}", indent, hw, handle, slot).ok();
                }
            }
            return TypedRegister {
                name: slot,
                ty: ty.cloned().unwrap_or(Type::int()),
            };
        }
    }
    let mut via_scaffolded_construction = false;
    let mut via_local_fixed_vector = false;
    let inline_enum_slot = backend.fun.enum_inline_slots.get(name).cloned();
    if let Some(slot) = &inline_enum_slot {
        backend.fun.enum_construct_slot = Some(slot.clone());
    }
    let sret_slot = backend.fun.sret_call_slots.get(name).cloned();
    if let Some(slot) = &sret_slot {
        backend.fun.sret_call_slot = Some(slot.clone());
    }
    if backend.ctx.defn_object_sret.contains(name) {
        backend.fun.object_sret_call_slot = Some(backend.fun.next_reg_with_prefix("osrt"));
    }
    let saved_expected_enum = backend.fun.expected_enum_type.clone();
    if let Some(t) = ty {
        if backend.is_enum_type_name(type_bare_name(t)) {
            backend.fun.expected_enum_type = Some(t.clone());
        }
    }
    let mut val = match expr {
        Some(crate::ast::Expr::Identifier(alias))
            if backend.fun.closure_lets.contains_key(alias) =>
        {
            // 2026-08-06 (fix): `let g = f;` where f is a closure —
            // g aliases the same env block; calls to g go indirect too.
            let def = backend.fun.closure_lets.get(alias).cloned().unwrap();
            backend.fun.closure_lets.insert(name.to_string(), def);
            backend.emit_expr(out, &crate::ast::Expr::Identifier(alias.clone()), indent)
        }
        Some(crate::ast::Expr::Lambda(params, body)) => {
            // 2026-11-09 (H5 seam refactor): the binding registers the
            // closure definition and shares the HIR value emitter.
            let hir_body = crate::hir::lower_standalone_expr(body);
            let free_vars = crate::hir::free_vars::collect_free_vars(&hir_body, &params);
            backend.fun.closure_lets.insert(
                name.to_string(),
                crate::backend::llvm::context::ClosureDef {
                    params: params.clone(),
                    body: hir_body.clone(),
                    free_vars,
                },
            );
            backend.emit_lambda_value(out, indent, &params, &hir_body)
        }
        Some(e @ crate::ast::Expr::List(elements))
            if matches!(ty, Some(crate::ast::Type::Vector(_, _))) =>
        {
            let declared = ty.expect("matched fixed vector declaration");
            let hir_elements = match value {
                LetValue::Hir(Some(h), _) if crate::backend::hir_emit_enabled() => match &h.kind {
                    crate::hir::expr::HirExprKind::List(items) => Some(items.as_slice()),
                    _ => None,
                },
                _ => None,
            };
            let built = emit_local_fixed_vector_literal(
                backend,
                out,
                indent,
                declared,
                elements,
                hir_elements,
            );
            via_local_fixed_vector = built.is_some();
            built.unwrap_or_else(|| backend.emit_expr(out, e, indent))
        }
        Some(e) => {
            // 2026-08-01 (E): `vol let x = <rhs>` — loads inside the
            // RHS are emitted `load volatile` (MMIO semantics: the
            // value may change externally, so it must never be cached
            // or eliminated). Reset after the let.
            if is_vol {
                backend.fun.invalidate_state_value_cache();
                backend.fun.volatile_read = true;
            }
            // 2026-08-12 (Iterable protocol): a LOCAL collection
            // (`let xs: List<Int> = [2,4,6]`) constructs through the
            // collection's own ops (op Init/op InsertAt) — never the
            // hardcoded [len][elem] heap-seq layout the members can't
            // read. The binding below resolves the value.
            // 2026-08-15 (coll plan): a `coll obj` let has a Custom
            // type (`MyQueue`), so a coll-typed binding is a collection
            // too — construct it through the scaffolded ops.
            let constructed = {
                // 2026-08-17 (storage correctness): a LOCAL collection
                // is a `coll` keyword type OR an op-surface obj
                // (declares op Init/InsertAt/Count). is_coll_type
                // covers `coll` storage; is_op_surface_coll covers a
                // hand-written obj (HashMap). A local collection can
                // never be an unpacked column, so it constructs
                // through the ops (List literal → construct_local_collection;
                // seed → construct_local_collection_seed).
                let is_coll = ty
                    .map(|t| match t {
                        crate::ast::Type::Applied(n, _) | crate::ast::Type::Custom(n) => {
                            backend.is_coll_type(t) || backend.is_op_surface_coll(n)
                        }
                        _ => false,
                    })
                    .unwrap_or(false);
                if is_coll && matches!(e, crate::ast::Expr::List(_)) {
                    let briev = ty.cloned().unwrap_or(crate::ast::Type::int());
                    // 2026-10-12 (SPEC §8.6.1 Option B): a boxed dyn
                    // literal records the binding in
                    // `fun.dyn_boxed_bindings` — the element read path's
                    // box check consults it (per-function, keyed by the
                    // binding name the caller owns).
                    match backend.construct_local_collection(out, indent, &briev, e) {
                        Some((reg, Some(boxed))) => {
                            backend
                                .fun
                                .dyn_boxed_bindings
                                .insert(name.to_string(), boxed.info);
                            Some(reg)
                        }
                        other => other.map(|(reg, _)| reg),
                    }
                } else if is_coll {
                    // 2026-08-16 (hashmap redesign): a LOCAL collection
                    // with a SEED init (`let m: HashMap<K,V> = 0`)
                    // constructs through `op Init(seed)` — the same op
                    // the state-field path uses. Previously a scalar
                    // seed bound the raw value (NULL handle → member
                    // calls segfaulted) for ANY non-coll obj (RingBuffer,
                    // Stack, HashMap). This is the general fix.
                    // 2026-08-18 (Phase C, BUGS.md arrow-push
                    // double-construct): the previous rule routed EVERY
                    // non-list RHS through `op Init` — `let ks: List<Int>
                    // = b.keys()` became `List.init(<the returned List>)`
                    // = `[<list>]`, a 1-element wrapper (a keys() scan
                    // returned 1 of N). Only a PRIMITIVE RHS is a genuine
                    // seed. Emit the RHS ONCE, then decide by its result
                    // type: a collection value binds directly; a scalar
                    // constructs through `op Init` with the emitted
                    // register.
                    let briev = ty.cloned().unwrap_or(crate::ast::Type::int());
                    let rhs = emit_let_value_at(backend, out, indent, e, value, ty);
                    let rhs_is_coll = {
                        let base = match &rhs.ty {
                            crate::ast::Type::Vector(inner, _) => match inner.as_ref() {
                                crate::ast::Type::Custom(n) | crate::ast::Type::Applied(n, _) => {
                                    n.as_str()
                                }
                                _ => "",
                            },
                            crate::ast::Type::Custom(n) | crate::ast::Type::Applied(n, _) => {
                                n.as_str()
                            }
                            _ => "",
                        };
                        backend.is_coll_type(&rhs.ty)
                            || (!base.is_empty() && backend.is_op_surface_coll(base))
                    };
                    if rhs_is_coll {
                        Some(rhs)
                    } else {
                        backend.construct_local_collection_seed(out, indent, &briev, rhs)
                    }
                } else {
                    None
                }
            };
            via_scaffolded_construction = constructed.is_some();
            let v = match constructed {
                Some(v) => v,
                None => emit_let_value_at(backend, out, indent, e, value, ty),
            };
            backend.fun.volatile_read = false;
            if is_vol {
                backend.fun.invalidate_state_value_cache();
            }
            // 2026-12-16 (#293): an initializer can exit from an expression
            // block. The current edge has no value to convert or store.
            if backend.fun.terminated {
                return v;
            }
            // 2026-10-08 (stabilise-for-use T1, Phase 5c): a `dyn <Trait>`
            // let coerces its concrete RHS into the FAT POINTER
            // `{ i64 data, i64 table }` — `data` is the concrete heap
            // handle, `table` is `@__dyn_<Trait>_<Concrete>`. The
            // binding is re-typed to `dyn <Trait>` (the A5 rule below
            // records the declared type as the binding type).
            match ty {
                Some(crate::ast::Type::Dyn(trait_ty)) => {
                    // 2026-10-09 (dyn identity-in-value): if the RHS is
                    // ALREADY a `dyn` of the same trait (a flowed value —
                    // e.g. the return of `defn make(k) -> dyn Trait`),
                    // pass it through unchanged. The tag (the concrete's
                    // identity) is already in the value's tag slot, so
                    // no re-coercion — re-wrapping would double-box the
                    // fat pointer. The binding is re-typed to `dyn Trait`
                    // by the A5 rule below (which runs after this match).
                    let already_dyn = matches!(&v.ty, crate::ast::Type::Dyn(rhs)
                                if matches!((trait_ty.as_ref(), rhs.as_ref()),
                                    (crate::ast::Type::Custom(a), crate::ast::Type::Custom(b)) if a == b));
                    if already_dyn {
                        v
                    } else {
                        // The RHS must be a concrete value whose type is a
                        // struct/obj (the struct literal's type). Recover the
                        // concrete name from the emitted register's type.
                        let concrete = match &v.ty {
                            crate::ast::Type::Custom(n) | crate::ast::Type::Applied(n, _) => {
                                n.clone()
                            }
                            other => panic!(
                                "dyn coercion: RHS type {:?} is not a concrete struct/obj (expected a struct literal or an already-dyn value of the same trait)",
                                other
                            ),
                        };
                        let trait_name = match trait_ty.as_ref() {
                            crate::ast::Type::Custom(n) => n.clone(),
                            other => panic!(
                                "dyn <...>: inner trait type {:?} is not a named trait",
                                other
                            ),
                        };
                        // Record the concrete type of this binding so a later
                        // `g.member()` member call can recover which thunk
                        // table to load (the A5 rule below re-types the
                        // binding to `dyn Trait`, erasing the concrete).
                        backend
                            .ctx
                            .dyn_concrete_of
                            .insert(name.to_string(), concrete.clone());
                        let tag = backend
                            .ctx
                            .dyn_concrete_tag_of
                            .get(&format!("{trait_name}::{concrete}"))
                            .copied()
                            .unwrap_or(0);
                        backend
                            .ctx
                            .dyn_concrete_tag_of
                            .insert(name.to_string(), tag);
                        backend.coerce_to_dyn(
                            out,
                            indent,
                            &v.name,
                            &trait_name,
                            &concrete,
                            tag,
                            indent,
                        )
                    }
                }
                Some(declared) => backend.coerce_register_value(out, indent, &v, &declared),
                None => v,
            }
        }
        None => {
            // 2026-10-14 (tier2 phase 1, docs/plans/
            // 2026-10-14-daily-driver-tier2.md): a BARE declaration of
            // a collection type (`let xs: List<Int>;`) must CONSTRUCT.
            // The naked alloca left the handle slot uninitialized and
            // the first `<-` insert dereferenced stack garbage
            // (segfault; the working `~<-`-extract idiom constructs
            // through its own path, masking this). Same construction
            // contract as the initializer paths above: a constructable
            // coll constructs via its empty literal (op InitEmpty) or,
            // when only the seeded Init exists (hand-written
            // HashMap), via op Init(0) — the `= 0` idiom. To undo:
            // restore the naked alloca; BUGS.md carries the entry.
            let is_coll = ty
                .map(|t| match t {
                    crate::ast::Type::Applied(n, _) | crate::ast::Type::Custom(n) => {
                        backend.is_coll_type(t) || backend.is_op_surface_coll(n)
                    }
                    _ => false,
                })
                .unwrap_or(false);
            let made = if is_coll {
                let briev = ty.cloned().unwrap_or(crate::ast::Type::int());
                let base = match &briev {
                    crate::ast::Type::Custom(n) | crate::ast::Type::Applied(n, _) => n.clone(),
                    _ => String::new(),
                };
                let has_init_empty = backend
                    .ctx
                    .operator_defs
                    .get(&base)
                    .map(|defs| defs.iter().any(|d| d.op == "InitEmpty"))
                    .unwrap_or(false);
                if has_init_empty {
                    let empty = crate::ast::Expr::List(vec![]);
                    // Same result shape as the initializer path above:
                    // a dyn-boxed literal records the binding; the
                    // normal (reg, None) case binds the register
                    // directly. (The first draft pattern-matched
                    // Some((reg, Some(boxed))) and rejected the normal
                    // case — the alloca fallback returned.)
                    match backend.construct_local_collection(out, indent, &briev, &empty) {
                        Some((reg, Some(boxed))) => {
                            backend
                                .fun
                                .dyn_boxed_bindings
                                .insert(name.to_string(), boxed.info);
                            Some(reg)
                        }
                        other => other.map(|(reg, _)| reg),
                    }
                } else {
                    let zero = backend.fun.gen_reg();
                    let hw = format!("i{}", backend.ctx.int_bits);
                    writeln!(out, "{}{} = add {} 0, 0", indent, zero, hw).ok();
                    backend.construct_local_collection_seed(
                        out,
                        indent,
                        &briev,
                        TypedRegister {
                            name: zero,
                            ty: crate::ast::Type::int(),
                        },
                    )
                }
            } else {
                None
            };
            // The flag gates the alloca-binding marker below (the
            // constructed handle is a REGISTER, not a slot) and the
            // growable-read path — both must see a scaffolded
            // construction, exactly like the initializer arm sets it.
            via_scaffolded_construction = made.is_some();
            made.map(|reg| TypedRegister {
                name: reg.name,
                ty: reg.ty,
            })
            .unwrap_or_else(|| {
                let v = backend.fun.gen_reg();
                // 2026-12-04 (issue #194 regression): a struct slot holds the
                // boxed-word handle (i64), not the FFI pointer (ptr). Use
                // value_slot_llvm_type so the slot and the read path agree on
                // the storage form.
                let llvm_ty = ty
                    .map(|t| backend.value_slot_llvm_type(t))
                    .unwrap_or("i64".into());
                writeln!(out, "{}{} = alloca {}", indent, v, llvm_ty).ok();
                TypedRegister {
                    name: v,
                    ty: ty.cloned().unwrap_or(Type::int()),
                }
            })
        }
    };
    // 2026-12-18: SPEC §17.2 distinguishes a bare literal expression
    // (`Static`, not yours to free) from a bound local (`HeapGrowable`). The
    // binding coerces the immutable constant into an owned heap copy via the
    // same [len][bytes] copy door as Data→String; record Malloc so
    // ::StorageClass, Free# and the ownership pass agree on that allocation.
    // The bound copy is fresh for HIR ownership just like fresh_string().
    let string_literal_rhs = match expr {
        Some(crate::ast::Expr::Quoted(_)) => true,
        Some(crate::ast::Expr::TaggedQuotedLiteral(_, prefix)) => prefix != "b",
        _ => false,
    };
    if string_literal_rhs
        && backend.is_string_operand(&val.ty)
        && !backend.fun.reassigned_lets.contains_key(name)
    {
        let copied = backend.fun.gen_reg();
        writeln!(
            out,
            "{}{} = call ptr @briev_bits_to_str(ptr {}) ; briev.owned_return",
            indent, copied, val.name
        )
        .ok();
        backend.fun.record_value_width(copied.clone(), "ptr");
        backend
            .fun
            .alloc_strategies
            .insert(copied.clone(), crate::backend::llvm::AllocStrategy::Malloc);
        val = crate::backend::llvm::TypedRegister {
            name: copied,
            ty: val.ty.clone(),
        };
    }
    backend.fun.enum_construct_slot = None;
    backend.fun.sret_call_slot = None;
    backend.fun.object_sret_call_slot = None;
    backend.fun.expected_enum_type = saved_expected_enum;
    // 2026-08-17 (tuple correctness, plan
    // 2026-08-17-hashmap-storage-tuple-correctness.md): TUPLE
    // DESTRUCTURE `let (a, b) = t`. The parser + typechecker already
    // support it (check_let_destructure binds each name to the element
    // type); codegen DROPPED the `names` list (only `name` = names[0]
    // bound, to the WHOLE boxed handle). The value is a boxed i64
    // handle to the emit_tuple `[len, e0, e1, …]` heap block; each
    // name binds to `GEP i64 slot (i+1)` + load. The typechecker bound
    // the element types; recover them from the declared tuple type
    // (fallback Int for unannotated — most tuple elements are scalars).
    if names.len() > 1 {
        let elem_tys: Vec<Type> = match ty.unwrap_or(&val.ty) {
            crate::ast::Type::Tuple(ts) => ts.clone(),
            _ => vec![Type::int(); names.len()],
        };
        for (i, n) in names.iter().enumerate() {
            let elem_ty = elem_tys.get(i).cloned().unwrap_or_else(Type::int);
            // 2026-11-05 (#65): element extraction goes through
            // tuple_values::emit_tuple_element — same shape-aware
            // slot decode the annotated path uses.
            let bound = backend
                .emit_tuple_element(out, indent, &val, (i, &elem_ty))
                .name;
            backend.fun.let_bindings.insert(n.clone(), bound.clone());
            backend
                .fun
                .let_binding_types
                .insert(n.clone(), elem_ty.clone());
            backend.fun.let_original_types.insert(n.clone(), elem_ty);
        }
        return TypedRegister {
            name: val.name,
            ty: Type::void(),
        };
    }
    // 2026-12-27: the initializer can read the prior binding. Install
    // storage only now so its result cannot overwrite the outer slot.
    if private_slot {
        backend.declare_reassigned_slot(out, indent, name, ty.or(Some(&val.ty)), None);
        backend.fun.last_val_temps.remove(name);
        backend.fun.last_val_types.remove(name);
    }
    // 2026-08-04 (compiler-in-Briev): a top-level let that is reassigned
    // later was PRE-BOUND to an entry-block alloca (emit_definition's
    // pre-declaration). Store the value into that alloca and keep the
    // binding — reassignments then store into the same entry alloca,
    // never demoting at the assignment site (dominance violation).
    if backend.fun.reassigned_lets.contains_key(name) {
        if let Some(slot) = backend.fun.let_bindings.get(name).cloned() {
            // 2026-10-14 (tier2 phase 2): a BARE let's `val` IS the
            // pre-declared slot itself (the naked alloca — no
            // initializer to store). Storing it into itself stored a
            // pointer as i64 (`%t defined with type 'ptr' but
            // expected 'i64'`). Skip the self-store; the slot is
            // already the binding.
            let is_self_slot = expr.is_none() && slot == val.name;
            if !is_self_slot {
                // 2026-12-26 (PE-5 C3): a narrowed private scalar slot stores
                // at its physical width; the truncation is exact under the
                // proven hull and loads sign-extend back to the declared width.
                let narrow = backend.fun.narrowed_slots.get(&slot).cloned();
                let store_ty = narrow.clone().unwrap_or_else(|| backend.llvm_type(&val.ty));
                // The slot holds the value representation: a struct value is
                // the boxed word handle, the slot is the `ptr` image address
                // (issue #205). Fixed arrays may arrive as an aggregate value
                // or as a pointer to another array's storage; normalize both
                // to the aggregate image that the declared slot stores.
                let store_val = if let Some(width) = narrow.as_deref() {
                    backend.convert_signed_int_for_slot(out, indent, &val, width)
                } else if matches!(val.ty, Type::Vector(..)) {
                    backend.fixed_array_value(out, indent, &val, &store_ty)
                } else {
                    backend.adapt_emitted_to_slot(out, indent, &val, &store_ty)
                };
                writeln!(
                    out,
                    "{}store {} {}, ptr {}",
                    indent, store_ty, store_val, slot
                )
                .ok();
            }
            backend.fun.let_binding_allocas.insert(slot.clone());
            // 2026-08-28 (String ABI fix): the pre-declaration
            // (emit_definition) registered a PROVISIONAL Int type —
            // the real let knows the declared/inferred type. Update
            // both type maps so later reads (and field access on
            // boxed obj handles) resolve the true type; the Int
            // provisional made `let sb: SB = ...; sb = f(sb);`
            // reads lose the obj type permanently.
            let bind_ty = ty.cloned().unwrap_or_else(|| val.ty.clone());
            backend
                .fun
                .let_binding_types
                .insert(name.to_string(), bind_ty.clone());
            backend
                .fun
                .let_original_types
                .insert(name.to_string(), bind_ty);
            return TypedRegister {
                name: val.name,
                ty: val.ty.clone(),
            };
        }
    }
    // 2026-12-23: a fixed-array local is a mutable place. An initializer that
    // arrived as a by-value aggregate (a defn result) or as another array's
    // storage address must be copied into this binding's own slot before the
    // first indexed access; otherwise each access would materialize a fresh
    // temporary and writes would disappear. Bare declarations and the literal
    // constructor already allocated their slot above.
    let storage_ty = ty.cloned().unwrap_or_else(|| val.ty.clone());
    if expr.is_some()
        && !via_local_fixed_vector
        && !via_scaffolded_construction
        && matches!(storage_ty, Type::Vector(..))
    {
        let slot = backend.materialize_fixed_array_storage(out, indent, &val, &storage_ty);
        backend.fun.let_binding_allocas.insert(slot.clone());
        val = crate::backend::llvm::TypedRegister {
            name: slot,
            ty: storage_ty,
        };
    }
    // 2026-07-18: Track alloca bindings so identifier codegen loads values.
    // 2026-10-14 (tier2 phase 1): ONLY the naked alloca is an alloca
    // binding — a bare-let collection CONSTRUCTION binds a heap handle
    // register; marking it an alloca made is_persistent_slot treat the
    // handle as a memory slot and the first insert dereferenced it.
    if (expr.is_none() || via_local_fixed_vector) && !via_scaffolded_construction {
        backend.fun.let_binding_allocas.insert(val.name.clone());
    }
    // 2026-09-07 (swan-song dominance fix): a let-local READ by the
    // pending post-hoist binds through an alloca (deferred to the loop
    // preheader with the other struct allocas) instead of its body SSA
    // register — the exit-block hoisted print loads the slot, which
    // dominates the exit and holds the last-iteration value. A body
    // register referenced from the exit block is a dominance violation
    // (async-ready-gate: `produced` from briev_await). Mirrors the
    // reassigned-lets entry-alloca path above.
    let is_struct_ty = match &val.ty {
        Type::Custom(n) | Type::Applied(n, _) => backend.ctx.struct_types.contains_key(n.as_str()),
        _ => false,
    };
    if backend.fun.swan_song_locals.contains(name)
        && !backend.fun.let_binding_allocas.contains(&val.name)
        && !is_struct_ty
    {
        let slot_ty = backend.llvm_type(&val.ty);
        let slot = backend.fun.next_reg_with_prefix("sslv");
        if backend.fun.defer_struct_allocas {
            backend
                .fun
                .pending_struct_allocas
                .push(format!("  {} = alloca {}, align 8", slot, slot_ty));
        } else {
            writeln!(out, "{}{} = alloca {}, align 8", indent, slot, slot_ty).ok();
        }
        let store_val = backend.ensure_typed_value(
            out,
            indent,
            &slot_ty,
            &val.name,
            Some(val.ty.clone()),
            None,
        );
        writeln!(
            out,
            "{}store {} {}, ptr {}",
            indent, slot_ty, store_val, slot
        )
        .ok();
        backend.fun.let_binding_allocas.insert(slot.clone());
        val = crate::backend::llvm::TypedRegister {
            name: slot,
            ty: val.ty.clone(),
        };
    }
    // 2026-07-24: Transfer struct literal alloca tracking from result
    // register to variable name, so &let_var retrieves the stack address.
    if let Some(alloca) = backend.fun.struct_literal_allocas.remove(&val.name) {
        backend
            .fun
            .struct_literal_allocas
            .insert(name.to_string(), alloca);
    }
    backend
        .fun
        .let_bindings
        .insert(name.to_string(), val.name.clone());
    // 2026-08-01 (E): a `vol let` binds a volatile local — stores
    // THROUGH it (`x[i] = v`, `*x = v`) emit `store volatile`.
    if is_vol {
        backend.fun.volatile_locals.insert(name.to_string());
    }
    // 2026-07-31 (A5): a declared type wins over the emitted register's
    // type — a `let st: Stack = Stack()` local must bind as `Stack`
    // (the emitted struct address is i64/Int), so method calls and
    // field access on it resolve the struct.
    let bind_ty = ty.cloned().unwrap_or_else(|| val.ty.clone());
    backend
        .fun
        .let_binding_types
        .insert(name.to_string(), bind_ty.clone());
    backend
        .fun
        .let_original_types
        .insert(name.to_string(), bind_ty);
    // 2026-10-05 (json.bv): a `let` REBINDING a name must invalidate
    // the "just written" cache for it — a prior match arm / statement
    // set `last_val_temps[name]` (bind_pattern writes it) and the
    // identifier read prefers it over the fresh let binding. In
    // parse_exponent_apply arm 0 binds `f`, arm 1's `let f = n as
    // Float` did NOT override it, so arm 1 read arm 0's register
    // (dominance violation: a register from a sibling match block).
    backend.fun.last_val_temps.remove(name);
    backend.fun.last_val_types.remove(name);
    // 2026-08-16 (three-track Phase 2, D2 pre-grow): a LOCAL coll whose
    // intra-firing peak exceeds the default cap gets ONE `EnsureCap#(q,
    // peak)` here — at construction, before ANY push. Emitted at the
    // LET site (not the foreach arm) because the coll may be pushed
    // BEFORE the loop too. Only for the scaffolded op construction
    // path (the returned `val.name` is the coll handle then, not a
    // generic heap-seq value) AND a HEAP-GROWABLE coll — a fixed
    // `T[N]` coll has a fixed buffer, EnsureCap# would corrupt it.
    // The grow guard strip elsewhere keys on this same (txn, coll_name)
    // fact.
    let growable_base = ty
        .and_then(|t| match t {
            crate::ast::Type::Custom(n) => Some(n.split('<').next().unwrap_or(n)),
            crate::ast::Type::Applied(n, _) => Some(n.as_str()),
            _ => None,
        })
        .is_some_and(|b| {
            backend.ctx.coll_storage.get(b)
                == Some(&crate::backend::llvm::coll_scaffold::CollStorage::HeapGrowable)
        });
    if via_scaffolded_construction && growable_base {
        let txn_name = backend.fun.txn_name.clone();
        if let Some(peak) = backend
            .ctx
            .coll_pregrow
            .get(&(txn_name, name.to_string()))
            .copied()
        {
            let call = crate::ast::Expr::Call(
                "EnsureCap#".to_string(),
                vec![
                    crate::ast::Expr::Identifier(name.to_string()),
                    crate::ast::Expr::Decimal(peak),
                ],
                None,
            );
            backend.emit_expr(out, &call, indent);
        }
    }
    TypedRegister {
        name: val.name,
        ty: Type::void(),
    }
}

/// 2026-08-26 (async Phase C): a freed task handle cancels its scheduler
/// entry, matching the interpreter. Other values keep their strategy-aware
/// destruction path, which frees heap backings and leaves inline, arena,
/// and scalar backings alone.
pub(super) fn emit_free_hint(
    backend: &mut LlvmBackend,
    out: &mut String,
    indent: &str,
    name: &str,
) -> TypedRegister {
    if backend.fun.task_handle_names.contains(name)
        && let Some(handle) = backend.fun.let_bindings.get(name).cloned()
    {
        // 2026-12-16 (#298): the runtime takes the scheduler address and
        // the task handle, the same scheduler argument used by spawn.
        let scheduler = backend.fun.gen_reg();
        writeln!(
            out,
            "{indent}{scheduler} = ptrtoint ptr @__briev_sched to i64"
        )
        .ok();
        let state = if backend.ctx.defn_takes_state("briev_task_cancel_impl") {
            "ptr %state, "
        } else {
            ""
        };
        writeln!(
            out,
            "{indent}call i64 @briev_task_cancel_impl({state}i64 {scheduler}, i64 {handle})"
        )
        .ok();
        let _ = backend.fun.gen_reg();
    } else {
        emit_destroy_consumed_name(backend, out, indent, name);
    }
    TypedRegister {
        name: backend.fun.gen_reg(),
        ty: Type::void(),
    }
}

pub(crate) fn emit_destroy_consumed(
    backend: &mut LlvmBackend,
    out: &mut String,
    indent: &str,
    value: &crate::ast::Expr,
) {
    if let crate::ast::Expr::Identifier(name) = value {
        emit_destroy_consumed_name(backend, out, indent, name);
        return;
    }
    let reg = backend.emit_expr(out, value, indent);
    emit_destroy_register(backend, out, indent, &reg.name);
}

/// 2026-11-09 (H5 seam refactor): destroy a consumed collection addressed by
/// name (the HIR arrow path). Unresolvable names are a no-op, matching the AST
/// path; the handle is loaded through the ordinary identifier emission.
fn emit_destroy_consumed_name(
    backend: &mut LlvmBackend,
    out: &mut String,
    indent: &str,
    name: &str,
) {
    let resolvable = backend.fun.let_bindings.contains_key(name)
        || backend.ctx.field_index_map.contains_key(name)
        || backend.fun.param_slots.values().any(|s| s == name);
    if !resolvable {
        return;
    }
    let reg = backend.emit_expr(out, &crate::ast::Expr::Identifier(name.to_string()), indent);
    emit_destroy_register(backend, out, indent, &reg.name);
}

/// 2026-08-26 (async Phase D): does this declared type name the event-wire
/// surface (`Event<T>`)? The typechecker's own resolve_field_type matches
/// the `Event` base the same way (SPEC §9.5) — a wire is an i64 slot-id
/// handle at the LLVM level, so this is ABI classification, not layout
/// lookup.
pub(crate) fn is_event_type(ty: &Type) -> bool {
    matches!(ty, Type::Applied(base, _) if base == "Event")
}
