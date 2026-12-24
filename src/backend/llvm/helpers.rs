// ── Expression Codegen Helper Functions ─────────────────────────
//
// 2026-06-29: Extracted from emit_expr.rs to enable submodule extraction.
// Split via Rust's "impl block split" pattern — multiple files define
// `impl Type { ... }` within the same module without duplicating methods.
//
// 2026-07-13: Flattened to max 2-level nesting with guard clauses,
// doc comments on every definition, removed old-API references
// (IntrinsicCall → Call, Projection projection_target_name removed).
//
// Visibility convention:
//   `pub(crate)`  — visible to entire crate (semi-public API surface)
//   `pub(super)`  — visible to parent `llvm` module + children
//   (private)     — visible only within this file

use crate::ast::{BinaryOpKind, Expr, OutputType, Statement, Type};
use crate::backend::llvm::emit_stmt::emit_statement;
use crate::backend::llvm::*;
use crate::type_universe::ResolvedType;
use std::collections::HashMap;
use std::fmt::Write;
use std::sync::LazyLock;

/// Operands for one declared scalar store: value-semantic conversion to
/// `want_ty`, then storage adaptation to `slot_llvm_ty` (#309). Grouped so the
/// helper stays within the function-parameter budget.
pub(crate) struct ScalarStoreValue<'a> {
    pub val: &'a crate::backend::llvm::TypedRegister,
    pub want_ty: &'a Type,
    pub slot_llvm_ty: &'a str,
}

pub(crate) struct WordImageCopy<'a> {
    pub source: &'a str,
    pub destination: &'a str,
    pub words: usize,
}

/// True when an LLVM type string denotes an IEEE-style floating scalar.
///
/// 2026-11-26: literal-init paths (state fields, aggregate elements) that
/// store a numeric literal must not store an integer constant into a
/// floating slot — `store float 0` is invalid IR (BUGS.md 2026-11-06,
/// `let f: Float = 0;`). Covers every floating width the type universe can
/// stamp, so a Float16/Float64 field is routed through the float-literal
/// emitter too. Operates on LLVM type strings (like `tbaa_node`), never on
/// Briev type names (Golden Rule 19).
pub(crate) fn is_float_llvm_type(ty: &str) -> bool {
    matches!(ty, "float" | "double" | "half" | "bfloat" | "fp128")
}

impl LlvmBackend {
    // ═══════════════════════════════════════════════════════════════
    // Section 1: Cell Rewriting
    // ═══════════════════════════════════════════════════════════════

    /// Rewrite all `Identifier` nodes in an expression tree, prefixing
    /// each name with `cell${cell_name}$`. Used when expanding a cell
    /// definition into standalone transactions.
    ///
    /// 2026-06-29: Recursive tree walk — every compound variant recurses
    /// into its children. Leaf variants (literals, metadata) pass through.
    pub(super) fn rewrite_cell_identifiers(expr: &Expr, cell_name: &str) -> Expr {
        let prefix = |name: &str| -> String { format!("cell${}${}", cell_name, name) };
        match expr {
            // Leaves — no identifiers to rewrite
            Expr::Decimal(_)
            | Expr::Char(_)
            | Expr::Bool(_)
            | Expr::BeginProgram
            | Expr::Float(_)
            |             Expr::Quoted(_) | Expr::TaggedQuotedLiteral(_, _)
            | Expr::StructLiteral { .. }
            | Expr::FormattingAnnotation(_)
            | Expr::TaggedLiteral(_, _)
            // 2026-09-28 (E3): the `[*]` selector is a leaf — no ids to rewrite.
            | Expr::Wildcard => expr.clone(),

            // Identifier leaf
            Expr::Identifier(name) => Expr::Identifier(prefix(name)),

            // Compound — recurse into children
            Expr::BinaryOp(k, l, r) => Expr::BinaryOp(
                *k,
                Box::new(Self::rewrite_cell_identifiers(l, cell_name)),
                Box::new(Self::rewrite_cell_identifiers(r, cell_name)),
            ),
            Expr::UnaryOp(k, e) => {
                Expr::UnaryOp(*k, Box::new(Self::rewrite_cell_identifiers(e, cell_name)))
            }
            Expr::Call(name, args, _) => Expr::Call(
                name.clone(),
                args.iter()
                    .map(|a| Self::rewrite_cell_identifiers(a, cell_name))
                    .collect(),
                None,
            ),
            Expr::Spawn { type_name, args, storage } => Expr::Spawn {
                type_name: type_name.clone(),
                args: args.iter()
                    .map(|a| Self::rewrite_cell_identifiers(a, cell_name))
                    .collect(),
                storage: *storage,
            },
            Expr::Field(obj, field) => Expr::Field(
                Box::new(Self::rewrite_cell_identifiers(obj, cell_name)),
                field.clone(),
            ),
            Expr::Reflect(recv, target, kind) => Expr::Reflect(
                Box::new(Self::rewrite_cell_identifiers(recv, cell_name)),
                target.clone(),
                *kind,
            ),
            Expr::MethodCall(recv, name, args, id) => Expr::MethodCall(
                Box::new(Self::rewrite_cell_identifiers(recv, cell_name)),
                name.clone(),
                args.iter()
                    .map(|a| Self::rewrite_cell_identifiers(a, cell_name))
                    .collect(),
                *id),
            Expr::Index(obj, idx) => Expr::Index(
                Box::new(Self::rewrite_cell_identifiers(obj, cell_name)),
                Box::new(Self::rewrite_cell_identifiers(idx, cell_name)),
            ),
            Expr::Block(stmts) => Expr::Block(
                stmts
                    .iter()
                    .map(|s| Self::rewrite_cell_stmt_identifiers(s, cell_name))
                    .collect(),
            ),
            Expr::If(cond, then_, else_) => Expr::If(
                Box::new(Self::rewrite_cell_identifiers(cond, cell_name)),
                Box::new(Self::rewrite_cell_identifiers(then_, cell_name)),
                else_
                    .as_ref()
                    .map(|e| Box::new(Self::rewrite_cell_identifiers(e, cell_name))),
            ),
            Expr::Match(value, arms) => Expr::Match(
                Box::new(Self::rewrite_cell_identifiers(value, cell_name)),
                arms.iter()
                    .map(|arm| crate::ast::MatchArm {
                        pattern: arm.pattern.clone(),
                        guard: arm
                            .guard
                            .as_ref()
                            .map(|g| Self::rewrite_cell_identifiers(g, cell_name)),
                        body: Box::new(Self::rewrite_cell_identifiers(&arm.body, cell_name)),
                    })
                    .collect(),
            ),
            Expr::Tuple(items) | Expr::List(items) => {
                Self::rewrite_tuple_or_list(expr, items, cell_name)
            }
            Expr::Lambda(params, body) => Expr::Lambda(
                params.clone(),
                Box::new(Self::rewrite_cell_identifiers(body, cell_name)),
            ),
            Expr::Cast(e, ty) => Expr::Cast(
                Box::new(Self::rewrite_cell_identifiers(e, cell_name)),
                ty.clone(),
            ),
            Expr::IsType(e, ty) => Expr::IsType(
                Box::new(Self::rewrite_cell_identifiers(e, cell_name)),
                ty.clone(),
            ),
            Expr::Within(body, fallback) => Expr::Within(
                Box::new(Self::rewrite_cell_identifiers(body, cell_name)),
                Box::new(Self::rewrite_cell_identifiers(fallback, cell_name)),
            ),
            Expr::DerivationBlock(db) => Self::rewrite_derivation(db, cell_name),
            Expr::Deref(inner) => {
                Expr::Deref(Box::new(Self::rewrite_cell_identifiers(inner, cell_name)))
            }
            Expr::AddrOf(inner) => {
                Expr::AddrOf(Box::new(Self::rewrite_cell_identifiers(inner, cell_name)))
            }
            Expr::Consume(inner) => {
                Expr::Consume(Box::new(Self::rewrite_cell_identifiers(inner, cell_name)))
            }
            Expr::Await(inner) => {
                Expr::Await(Box::new(Self::rewrite_cell_identifiers(inner, cell_name)))
            }
            Expr::PluginIntercept { name, args, .. } => Expr::PluginIntercept {
                name: name.clone(),
                args: args
                    .iter()
                    .map(|a| Self::rewrite_cell_identifiers(a, cell_name))
                    .collect(),
                type_args: vec![],
                receiver: None,
            },
            Expr::Exists(name) => { panic!("compile-time existence check '{}' reached LLVM codegen", name) },
            Expr::Slice { array, start, end, stride } => {
                let new_array = Self::rewrite_cell_identifiers(array, cell_name);
                let new_start = start.as_ref().map(|e| Box::new(Self::rewrite_cell_identifiers(e, cell_name)));
                let new_end = end.as_ref().map(|e| Box::new(Self::rewrite_cell_identifiers(e, cell_name)));
                let new_stride = stride.as_ref().map(|e| Box::new(Self::rewrite_cell_identifiers(e, cell_name)));
                Expr::Slice { array: Box::new(new_array), start: new_start, end: new_end, stride: new_stride }
            }
            Expr::Range { start, end, inclusive } => {
                let new_start = Box::new(Self::rewrite_cell_identifiers(start, cell_name));
                let new_end = Box::new(Self::rewrite_cell_identifiers(end, cell_name));
                Expr::Range { start: new_start, end: new_end, inclusive: *inclusive }
            }
            Expr::UnitLiteral { value, unit } => Expr::UnitLiteral { value: *value, unit: unit.clone() },

        }
    }

    /// Shared helper for Tuple/List rewrite to avoid duplicating the
    /// match-guard logic in the parent function.
    fn rewrite_tuple_or_list(expr: &Expr, items: &[Expr], cell_name: &str) -> Expr {
        let mapped: Vec<Expr> = items
            .iter()
            .map(|a| Self::rewrite_cell_identifiers(a, cell_name))
            .collect();
        if matches!(expr, Expr::Tuple(_)) {
            Expr::Tuple(mapped)
        } else {
            Expr::List(mapped)
        }
    }

    /// Rewrite identifiers inside a DerivationBlock.
    fn rewrite_derivation(db: &crate::ast::DerivationBlock, cell_name: &str) -> Expr {
        Expr::DerivationBlock(Box::new(crate::ast::DerivationBlock {
            examples: db
                .examples
                .iter()
                .map(|ex| crate::ast::DerivationExample {
                    inputs: ex
                        .inputs
                        .iter()
                        .map(|i| Self::rewrite_cell_identifiers(i, cell_name))
                        .collect(),
                    output: Box::new(Self::rewrite_cell_identifiers(&ex.output, cell_name)),
                    // 2026-07-28: Preserve tolerance field through rewriting
                    tolerance: ex.tolerance,
                    span: ex.span,
                })
                .collect(),
            synthesized: db
                .synthesized
                .as_ref()
                .map(|s| Box::new(Self::rewrite_cell_identifiers(s, cell_name))),
            postcondition: db.postcondition.clone(),
            precondition: db.precondition.clone(),
            ref_name: db.ref_name.clone(),
            ref_tolerance: db.ref_tolerance,
            chain: db.chain.clone(),
            span: db.span,
        }))
    }

    /// Rewrite all identifiers in a statement with a cell prefix.
    pub(super) fn rewrite_cell_stmt_identifiers(stmt: &Statement, cell_name: &str) -> Statement {
        match stmt {
            Statement::Yield => stmt.clone(),
            Statement::Expect(e) => Statement::Expect(Self::rewrite_cell_identifiers(e, cell_name)),
            Statement::Check(_) => stmt.clone(),
            Statement::Assign(lhs, expr) => Statement::Assign(
                Self::rewrite_cell_identifiers(lhs, cell_name),
                Self::rewrite_cell_identifiers(expr, cell_name),
            ),
            Statement::ArrowAssign {
                target,
                value,
                consume,
            } => Statement::ArrowAssign {
                target: target
                    .as_ref()
                    .map(|t| Box::new(Self::rewrite_cell_identifiers(t, cell_name))),
                value: Box::new(Self::rewrite_cell_identifiers(value, cell_name)),
                consume: *consume,
            },
            Statement::FreeHint(name) => Statement::FreeHint(name.clone()),
            Statement::KeepHint(name) => Statement::KeepHint(name.clone()),
            Statement::Guarded(cond, stmts) => Statement::Guarded(
                Self::rewrite_cell_identifiers(cond, cell_name),
                Self::rewrite_cell_stmt_body(stmts, cell_name),
            ),
            Statement::Gate(cond) => {
                Statement::Gate(Self::rewrite_cell_identifiers(cond, cell_name))
            }
            Statement::Wait(cond) => {
                Statement::Wait(Self::rewrite_cell_identifiers(cond, cell_name))
            }
            Statement::Trap | Statement::Halt => stmt.clone(),
            Statement::Break => Statement::Break,
            Statement::Term(e) => Statement::Term(
                e.as_ref()
                    .map(|e| Self::rewrite_cell_identifiers(e, cell_name)),
            ),
            Statement::Tail(e) => Statement::Tail(Self::rewrite_cell_identifiers(e, cell_name)),
            Statement::EndProgram(e) => Statement::EndProgram(
                e.as_ref()
                    .map(|e| Self::rewrite_cell_identifiers(e, cell_name)),
            ),
            Statement::Rollback(e) => Statement::Rollback(
                e.as_ref()
                    .map(|e| Self::rewrite_cell_identifiers(e, cell_name)),
            ),
            Statement::Expression(e) => {
                Statement::Expression(Self::rewrite_cell_identifiers(e, cell_name))
            }
            Statement::Let {
                name,
                ty,
                expr,
                modifiers,
                ..
            } => Statement::Let {
                names: vec![],
                name: name.clone(),
                ty: ty.clone(),
                expr: expr
                    .as_ref()
                    .map(|e| Self::rewrite_cell_identifiers(e, cell_name)),
                modifiers: modifiers.clone(),
            },
            Statement::Block(stmts) => {
                Statement::Block(Self::rewrite_cell_stmt_body(stmts, cell_name))
            }
            Statement::SyncBlock(stmts) => {
                Statement::SyncBlock(Self::rewrite_cell_stmt_body(stmts, cell_name))
            }
            Statement::Defer(stmts) => {
                Statement::Defer(Self::rewrite_cell_stmt_body(stmts, cell_name))
            }
            Statement::Mutex(stmts) => {
                Statement::Mutex(Self::rewrite_cell_stmt_body(stmts, cell_name))
            }
            Statement::InlineAsm { .. } => stmt.clone(),
            Statement::TrgBinding { name, instance } => Statement::TrgBinding {
                name: name.clone(),
                instance: Self::rewrite_cell_identifiers(instance, cell_name),
            },
            Statement::Foreach {
                item,
                list,
                body,
                modifiers,
            } => Statement::Foreach {
                item: item.clone(),
                list: Box::new(Self::rewrite_cell_identifiers(list, cell_name)),
                body: Self::rewrite_cell_stmt_body(body, cell_name),
                modifiers: modifiers.clone(),
            },
            Statement::MetadataAssignment(..)
            | Statement::InlineDefn(_)
            | Statement::Match { .. } => stmt.clone(),
            // 2026-09-22 (D16 p3b): `open` — rewrite identifiers in its
            // expressions, else keep intact.
            Statement::Open(lhs, rhs) => Statement::Open(
                Box::new(Self::rewrite_cell_identifiers(lhs, cell_name)),
                Box::new(Self::rewrite_cell_identifiers(rhs, cell_name)),
            ),
        }
    }

    /// Map `rewrite_cell_stmt_identifiers` over a statement slice — the
    /// recursive-body arm shared by guarded/block/sync/defer/mutex/barrier/
    /// foreach. Extracted to keep the caller under the function-length gate.
    fn rewrite_cell_stmt_body(stmts: &[Statement], cell_name: &str) -> Vec<Statement> {
        stmts
            .iter()
            .map(|s| Self::rewrite_cell_stmt_identifiers(s, cell_name))
            .collect()
    }

    // ═══════════════════════════════════════════════════════════════
    // Section 2: Metadata & Structure
    // ═══════════════════════════════════════════════════════════════

    /// Extract all output variable names from an `OutputType` tree.
    /// Recursively collects names from Named, Tuple, and Union wrappers.
    pub(super) fn extract_output_names_llvm(ot: &Option<OutputType>) -> Vec<String> {
        let Some(ot) = ot else {
            return Vec::new();
        };
        match ot {
            OutputType::Named(name, inner) => {
                let mut names = vec![name.clone()];
                names.extend(Self::extract_output_names_llvm(&Some(
                    inner.as_ref().clone(),
                )));
                names
            }
            OutputType::Tuple(types) | OutputType::Union(types) => types
                .iter()
                .flat_map(|t| Self::extract_output_names_llvm(&Some(t.clone())))
                .collect(),
            OutputType::Single(_) | OutputType::Array(_) => Vec::new(),
        }
    }

    /// Emit the `main` function header with CLI argv capture.
    ///
    /// 2026-08-01 (Phase 3): every loop-engine main is emitted as
    /// `define i32 @main(i32 %argc, ptr %argv)` and stores argc/argv into the
    /// module globals `@__briev_argc` / `@__briev_argv`, which the runtime
    /// argv helpers (briev_rt.c) read. The `entry:` label is emitted here
    /// (with the captures inside it) so callers do not write it again.
    /// `capture` is false for the precomputed main (pure-compile-time fold,
    /// no runtime argv needed — it still takes argv params for a uniform
    /// signature so the runtime can link).
    pub(crate) fn emit_main_header(&mut self, out: &mut String, attrs: &str, capture: bool) {
        self.fun.invalidate_state_value_cache();
        // 2026-09-07 (init-block phi predecessor fix): a fresh function starts
        // with NO current block — the previous function's cur_block (a txn's
        // guard.end_N or a match's .match_end_N) is a label in that function,
        // not this one. Citing it as a phi predecessor here would name a
        // cross-function block (hash_ops_idio: %guard.end232 in txn_work cited
        // from main's phi). Reset so init_pred resolves to "entry" unless a
        // block-emitting init runs IN THIS function.
        self.fun.cur_block = None;
        // 2026-09-13 (defn-liveness emission, embedded main): on bare-metal
        // targets the argv capture is dead — nothing reads __briev_argc/
        // __briev_argv, and without LTO the surviving stores emit HI20
        // relocations against the 0x80000000-resident globals, which fail
        // the signed-range check at link time. Embedded main takes the
        // uniform signature (QEMU/_start pass junk in a0/a1) but captures
        // nothing.
        let capture = capture && !self.ctx.is_embedded;
        writeln!(
            out,
            "define i32 @main(i32 %argc, ptr %argv) local_unnamed_addr {} {{",
            attrs
        )
        .ok();
        writeln!(out, "entry:").ok();
        if capture {
            writeln!(out, "  store i32 %argc, ptr @__briev_argc").ok();
            writeln!(out, "  store ptr %argv, ptr @__briev_argv").ok();
            // 2026-09-10 (Family F): captured environ — hosted capture. The
            // kernel lays out envp right after argv's NULL terminator:
            // envp = &argv[argc + 1]. (The freestanding _start captures the
            // same pointer from the raw stack; both paths fill the same
            // global, so the getenv adapters work on every target.)
            writeln!(out, "  %argc64 = sext i32 %argc to i64").ok();
            writeln!(out, "  %envp_slot = getelementptr ptr, ptr %argv, i64 1").ok();
            writeln!(
                out,
                "  %envp_slot2 = getelementptr ptr, ptr %envp_slot, i64 %argc64"
            )
            .ok();
            // environ = the ADDRESS of the envp[0] slot (the array base),
            // NOT the first entry loaded from it.
            writeln!(out, "  store ptr %envp_slot2, ptr @__briev_environ").ok();
        }
    }

    /// 2026-12-15 (#256): process-scoped hosted state can exceed the
    /// thread's stack budget when LTO cannot scalarize it. Reserve at most
    /// 1 MiB of stack for this aggregate; use private zero-fill storage
    /// above that ceiling. This is a placement decision for this executable,
    /// independent of the language layout and library state ownership.
    pub(super) fn large_host_state_uses_static_storage(&self) -> bool {
        const HOST_STACK_STATE_LIMIT: u64 = 1024 * 1024;
        self.ctx.state_size_bytes > HOST_STACK_STATE_LIMIT
            && !self.ctx.is_embedded
            && !self.ctx.library_mode
            && !self.ctx.is_shared_lib
            && !self.ctx.target_triple.starts_with("wasm")
    }

    /// 2026-09-06 (ISR plan): the program's state base — an alloca in the
    /// ordinary case, a zero-GEP alias of the GLOBAL `@__briev_state` when
    /// the program declares ISR handlers. ISR bodies run on the hardware
    /// stack, outside main's frame — they can only share state through a
    /// global. The alias keeps every downstream `%state` reference
    /// unchanged (zero-GEP of a global is a valid ptr with the same
    /// provenance; SROA sees an address-taken local either way).
    pub(crate) fn emit_state_base(&mut self, out: &mut String) {
        if self.ctx.state_is_global || self.large_host_state_uses_static_storage() {
            writeln!(
                out,
                "  %state = getelementptr %State, ptr @__briev_state, i64 0"
            )
            .ok();
        } else {
            writeln!(out, "  %state = alloca %State, align 8").ok();
        }
        // 2026-10-21 (plain-context experiment): allocate and zero the
        // separate plain aggregate, then publish its address. Only literal
        // zero/false initializers are admitted by plain_context_active(), so
        // a zero store is the correct initializer for this experiment.
        if self.plain_context_active() {
            writeln!(out, "  %plain = alloca %PlainState, align 8").ok();
            writeln!(out, "  store ptr %plain, ptr @__briev_plain_ptr, align 8").ok();
            self.fun.plain_ptr = Some("%plain".to_string());
            let mut names: Vec<String> = self.ctx.plain_index_map.keys().cloned().collect();
            names.sort_by_key(|n| self.ctx.plain_index_map[n]);
            for name in names {
                let (ty, _) = self.ctx.plain_global_types.get(&name).unwrap();
                let llvm_ty = self.plain_global_llvm_type(ty);
                let zero = match llvm_ty.as_str() {
                    "float" | "double" | "half" => "0.0",
                    "ptr" => "null",
                    _ => "0",
                };
                let slot = self.emit_plain_slot_addr(out, "  ", &name).unwrap();
                writeln!(out, "  store {} {}, ptr {}, align 8", llvm_ty, zero, slot).ok();
            }
        }
    }

    /// Emit a `main()` that stores final precomputed values and returns.
    /// EmitPureCounterFold: no runtime loop, no iteration. The region analyzer simulated
    /// all transactions within `--optimize-budget` and produced final values.
    /// This is the most extreme optimization: zero runtime memory traffic.
    pub(crate) fn emit_precomputed_main(
        &mut self,
        out: &mut String,
        final_values: &[(Vec<String>, HashMap<String, i64>)],
    ) {
        self.emit_main_header(out, "#0", false);
        // 2026-09-25 (bug 13): exactly ONE state base — the 243288ef ISR
        // refactor replaced the old `%state = alloca` line with two
        // emit_state_base calls, emitting a duplicate `%state` definition
        // (clang: "instruction redefinition") whenever a program fully
        // precomputed. The ISR plan needs the zero-GEP alias form, not a
        // second definition.
        self.emit_state_base(out);
        self.emit_inline_init_stores(out, "%state");
        let mut seen: std::collections::HashSet<&str> = std::collections::HashSet::new();
        for (_txn_id, bindings) in final_values {
            for (var, val) in bindings {
                if !seen.insert(var) {
                    continue;
                }
                if let Some(&idx) = self.ctx.field_index_map.get(var) {
                    let ty = self.ctx.field_types[idx].clone();
                    let gp = self.emit_state_gep(out, "  ", "gp", "%state", idx);
                    Self::emit_precomputed_store(out, &gp, &ty, val);
                } else if let Some(&addr) = self.ctx.mmio_fields.get(var) {
                    let gp = format!("%gp_{}", var);
                    self.emit_inttoptr(out, "  ", &gp, &addr.to_string());
                    writeln!(
                        out,
                        "  store volatile i64 {}, ptr %gp_{}, align 1",
                        val, var
                    )
                    .ok();
                }
            }
        }
        // 2026-09-25 (bug 12): host exit — flush the buffered stdout lane
        // (sub-CAP output was lost at ret; same tail the counter engines
        // emit, has_stdout_flush gates presence + liveness).
        self.emit_stdout_flush_tail(out);
        writeln!(out, "  ret i32 0").ok();
        writeln!(out, "}}").ok();
        writeln!(out).ok();
    }

    /// Emit a single store for a precomputed field value.
    fn emit_precomputed_store(out: &mut String, gp: &str, ty: &str, val: &i64) {
        match ty.as_ref() {
            "float" => {
                let bits = *val as i32 as u32;
                writeln!(
                    out,
                    "  store float bitcast (i32 {} to float), ptr {}, align 4",
                    bits, gp
                )
                .ok();
            }
            "i8" => {
                writeln!(out, "  store i8 {}, ptr {}, align 1", val, gp).ok();
            }
            _ => {
                writeln!(out, "  store i64 {}, ptr {}, align 8", val, gp).ok();
            }
        }
    }

    /// Emit LLVM wake trigger metadata.
    /// 2026-07-13: Currently emits empty metadata (wake_triggers pending
    /// implementation in the reactive scheduler).
    pub(crate) fn emit_wake_metadata(&self, out: &mut String) {
        let wake_symbols: Vec<&str> = Vec::new();
        if wake_symbols.is_empty() {
            return;
        }
        let count = wake_symbols.len();
        let sym_list = wake_symbols
            .iter()
            .map(|s| format!("ptr @{}", s))
            .collect::<Vec<_>>()
            .join(", ");
        writeln!(
            out,
            "@llvm.wake_triggers = constant [{} x ptr] [{}]",
            count, sym_list
        )
        .ok();
        writeln!(out, "!llvm.wake_triggers = !{{!6}}").ok();
        write!(out, "!6 = !{{").ok();
        for (i, sym) in wake_symbols.iter().enumerate() {
            if i > 0 {
                write!(out, ", ").ok();
            }
            write!(out, "!\"{}\"", sym).ok();
        }
        writeln!(out, "}}").ok();
    }

    /// Emit LLVM thread pool metadata for async transactions.
    /// Generates a constant array of function pointers consumed by
    /// `briev_thread_pool_init` at startup.
    /// 2026-09-10 (Family H): the pthread pool is GONE — the async phase
    /// emits direct sequential body calls (deterministic order), so the
    /// @llvm.thread_pool / @thread_pool_fns globals are dead. Kept as a
    /// no-op to preserve the call-site shape.
    pub(crate) fn emit_thread_pool_metadata(&self, _out: &mut String) {
        if !self.has_async_txns || self.is_lightweight_async {
            return;
        }
    }

    /// Emit the async phase calls in main: set state for workers, release
    /// workers, wait for workers.
    ///
    /// 2026-07-01: `reactor_tick` is now a no-op when the thread pool is
    /// active. Worker threads execute async bodies on the correct state
    /// snapshot (set via `__set_async_state__`), synchronized by barriers.
    pub(crate) fn emit_async_phase(&mut self, out: &mut String, state_var: &str) {
        if !self.has_async_txns || self.is_lightweight_async {
            self.refuse_lightweight_watchdogs();
            return;
        }
        let deadline_start = self.async_phase_deadline_start(out);
        let phase_watchdogs: Vec<(String, Option<crate::ast::top::WatchdogSpec>)> =
            self.ctx.async_phase_watchdogs.clone();
        for (name, wd) in &phase_watchdogs {
            writeln!(
                out,
                "  call void @async_body_{}(ptr noalias nocapture {})",
                name, state_var
            )
            .ok();
            if let Some(wd) = wd {
                self.emit_async_node_watchdog_gate(out, name, wd, deadline_start.as_deref());
            }
        }
        writeln!(
            out,
            "  call void @reactor_tick(ptr noalias nocapture {})",
            state_var
        )
        .ok();
    }

    /// Detect pairs of reactive transactions that can be fused.
    /// Fusion requires: both reactive, non-async, non-overlapping writes,
    /// no trigger references in the second's precondition.
    pub(crate) fn resolve_fusable_pairs(
        &self,
        txns: &[(String, &crate::ast::Transaction)],
    ) -> Vec<(String, String)> {
        // #278: traced builds keep one observable dispatch per authored node.
        if self.reactor_trace_active() {
            return Vec::new();
        }
        let items: Vec<crate::ast::TopLevel> = txns
            .iter()
            .map(|(_, t)| crate::ast::TopLevel::Transaction((*t).clone()))
            .collect();
        let mut pairs = crate::backend::detect_fusable_pairs(&items);
        pairs.retain(|(a, b)| {
            let Some((_, ta)) = txns.iter().find(|(n, _)| n == a) else {
                return false;
            };
            let Some((_, tb)) = txns.iter().find(|(n, _)| n == b) else {
                return false;
            };
            if ta.is_async || tb.is_async {
                return false;
            }
            if !ta.is_reactive || !tb.is_reactive {
                return false;
            }
            let aw = crate::backend::collect_assigned_identifiers(&ta.body);
            let bw = crate::backend::collect_assigned_identifiers(&tb.body);
            // 2026-07-30: Write-write AND read-write conflicts block fusion.
            // Fusion would recreate a composite node — if A writes a field B
            // reads (or vice versa), fusing them puts the read and write in
            // the same loop body, reintroducing the interleaving the flat-node
            // decomposition removes. Per Briev's reactor design, writing is a
            // XOR condition; a shared read-write dependency means the nodes
            // must stay sequential.
            let ar = crate::backend::collect_read_identifiers(&ta.body);
            let br = crate::backend::collect_read_identifiers(&tb.body);
            if aw.iter().any(|w| bw.contains(w)) {
                return false;
            }
            if aw.iter().any(|w| br.contains(w)) {
                return false;
            }
            if bw.iter().any(|w| ar.contains(w)) {
                return false;
            }
            if self.trg_in_pre(&tb.contract.pre_condition) {
                return false;
            }
            true
        });
        pairs
    }

    /// Check if any trigger name appears in a precondition expression.
    pub(crate) fn trg_in_pre(&self, pre: &Expr) -> bool {
        let mut ids = std::collections::HashSet::new();
        crate::backend::collect_expr_identifiers(pre, &mut ids);
        ids.iter().any(|id| self.ctx.trigger_names.contains(id))
    }

    // ═══════════════════════════════════════════════════════════════
    // Section 3: Cast & Type Conversion
    // ═══════════════════════════════════════════════════════════════

    /// Convert an i64 boxed float to a native float register.
    /// Checks the `reg_float_cache` first to avoid duplicate bitcast chains.
    /// Truncate an i64 (Int) register to i1 (Bool) for branch conditions.
    /// Non-Int types pass through as-is (already bool-width).
    pub(super) fn as_bool_reg(
        &mut self,
        out: &mut String,
        indent: &str,
        reg: &TypedRegister,
    ) -> String {
        // 2026-07-26: Protocol-driven dispatch — no name matching.
        // Int values are i64 — trunc to i1.
        if self.is_protocol_member(&reg.ty, "Int") {
            let t = self.next_reg_with_prefix("tb");
            writeln!(out, "{}{} = trunc i64 {} to i1", indent, t, reg.name).ok();
            t
        } else if self.is_protocol_member(&reg.ty, "Bool") {
            // 2026-07-14: Bool is i8 — trunc to i1 for br
            let t = self.next_reg_with_prefix("tb");
            writeln!(out, "{}{} = trunc i8 {} to i1", indent, t, reg.name).ok();
            t
        } else {
            reg.name.clone()
        }
    }

    /// Convert a String/Data typed register to i64 for C ABI calls.
    /// Int/Bool/Char/Float registers pass through as-is.
    fn ptrtoint_if_string(
        &mut self,
        out: &mut String,
        indent: &str,
        reg: &TypedRegister,
    ) -> String {
        if self.is_protocol_member(&reg.ty, "String") || self.is_protocol_member(&reg.ty, "Blob") {
            let p = self.next_reg_with_prefix("ptri");
            writeln!(out, "{}{} = ptrtoint ptr {} to i64", indent, p, reg.name).ok();
            p
        } else {
            reg.name.clone()
        }
    }

    /// Allocate a register name with a counter-based prefix.
    /// Convenience wrapper around `next_reg_with_prefix` from the function context.
    fn next_reg_with_prefix(&mut self, prefix: &str) -> String {
        self.fun.next_reg_with_prefix(prefix)
    }

    /// Check if a type is `Ptr<T>` or a layout-constrained pointer.
    fn is_ptr_ty(ty: &Type) -> bool {
        if let Type::Applied(name, _) = ty {
            name == "Ptr"
        } else {
            matches!(ty, Type::LayoutPtr(_))
        }
    }

    /// Look up the LLVM codegen type for a Briev type.
    /// 2026-07-19: Uses stamped `llvm_type` from universe (set by normalizer's
    /// category inference). For float types, this returns the actual LLVM type
    /// (float, double, bfloat, half) instead of guessing from byte width.
    /// Falls back to the previous byte-width heuristic if no universe.
    fn operator_llvm_type(&self, ty: &Type) -> String {
        // 2026-07-19: Read stamped llvm_type from universe first.
        // The normalizer sets this for ALL types via category inference + config.
        if let Some(ref universe) = self.ctx.type_universe {
            if let Some(rt) = ty.universe_key().and_then(|k| universe.get(k)) {
                if let Some(crate::ast::PropertyValue::String(s)) = rt.properties.get("llvm_type") {
                    return s.clone();
                }
                // Fallback: use protocol membership + byte-width for types that
                // bypassed the normalizer.
                // 2026-07-31: Phase 3 (§8.4-D10) — float detection via
                // is_protocol_member(ty, "Float") instead of the legacy `alu`
                // property string match.
                let is_float = self.is_protocol_member(ty, "Float");
                if is_float && rt.bytes <= 4 {
                    return "float".to_string();
                }
                if is_float {
                    return "double".to_string();
                }
                return "i64".to_string();
            }
        }
        // No universe or type not found: hardcoded fallback
        if ty == &Type::float() {
            "float".to_string()
        } else if ty == &Type::float64() {
            "double".to_string()
        } else {
            "i64".to_string()
        }
    }

    /// Check if an expression is a reference to a linked String-like trigger.
    fn is_linked_string_trigger(&self, expr: &Expr) -> bool {
        let Expr::Identifier(name) = expr else {
            return false;
        };
        let Some(trg) = self.ctx.triggers.get(name) else {
            return false;
        };
        // 2026-08-01 (B4): is_string_like (the 2-field structural heuristic)
        // retired — protocol membership only. A trigger whose type is a
        // String or Blob member carries a pointer-typed payload.
        self.is_protocol_member(&trg.ty, "String") || self.is_protocol_member(&trg.ty, "Blob")
    }

    /// Emit a cached projection: load valid flag, branch on hit/miss.
    /// Hit: load cached value. Miss: compute, store in cache, set flag.
    /// Phi merges hit/miss paths. Cache slots are appended to %State by
    /// dead-field elimination (apply_field_modes).
    pub(crate) fn try_cached_projection(
        &mut self,
        out: &mut String,
        source_expr: &Expr,
        src_val: &TypedRegister,
        target_name: &str,
        indent: &str,
    ) -> Option<TypedRegister> {
        let field_name = match source_expr {
            Expr::Identifier(n) => n.clone(),
            _ => return None,
        };
        let &(cache_idx, valid_idx) = self
            .ctx
            .cache_slots
            .get(&field_name)
            .and_then(|targets| targets.get(target_name))?;

        let v = self.next_reg_with_prefix("t");
        let valid_gep = self.next_reg_with_prefix("cvp");
        writeln!(
            out,
            "{}{} = getelementptr inbounds %State, ptr %state, i32 0, i32 {}",
            indent, valid_gep, valid_idx
        )
        .ok();
        let valid_load = self.next_reg_with_prefix("cvv");
        writeln!(
            out,
            "{}{} = load i8, ptr {}, align 1",
            indent, valid_load, valid_gep
        )
        .ok();
        let valid_cond = self.next_reg_with_prefix("cvc");
        writeln!(
            out,
            "{}{} = icmp ne i8 {}, 0",
            indent, valid_cond, valid_load
        )
        .ok();

        let hit_label = format!(".chit{}", self.fun.txn_counter);
        let miss_label = format!(".cmiss{}", self.fun.txn_counter);
        let merge_label = format!(".cmerge{}", self.fun.txn_counter);
        self.fun.txn_counter += 1;
        writeln!(
            out,
            "{}br i1 {}, label %{}, label %{}",
            indent, valid_cond, hit_label, miss_label
        )
        .ok();
        writeln!(out, "{}:", hit_label).ok();
        let cache_gep = self.next_reg_with_prefix("cve");
        writeln!(
            out,
            "{}{} = getelementptr inbounds %State, ptr %state, i32 0, i32 {}",
            indent, cache_gep, cache_idx
        )
        .ok();
        let cache_val = self.next_reg_with_prefix("cvv");
        writeln!(
            out,
            "{}{} = load i64, ptr {}, align 8, !tbaa !1",
            indent, cache_val, cache_gep
        )
        .ok();
        writeln!(out, "{}br label %{}", indent, merge_label).ok();
        writeln!(out, "{}:", miss_label).ok();
        writeln!(out, "{}{} = add i64 0, {}", indent, v, src_val.name).ok();
        let store_gep = self.next_reg_with_prefix("cse");
        writeln!(
            out,
            "{}{} = getelementptr inbounds %State, ptr %state, i32 0, i32 {}",
            indent, store_gep, cache_idx
        )
        .ok();
        writeln!(
            out,
            "{}store i64 {}, ptr {}, align 8, !tbaa !1",
            indent, v, store_gep
        )
        .ok();
        let valid_store_gep = self.next_reg_with_prefix("csve");
        writeln!(
            out,
            "{}{} = getelementptr inbounds %State, ptr %state, i32 0, i32 {}",
            indent, valid_store_gep, valid_idx
        )
        .ok();
        writeln!(
            out,
            "{}store i8 1, ptr {}, align 1",
            indent, valid_store_gep
        )
        .ok();
        writeln!(out, "{}br label %{}", indent, merge_label).ok();
        writeln!(out, "{}:", merge_label).ok();
        let phi_reg = self.next_reg_with_prefix("cp");
        writeln!(
            out,
            "{}{} = phi i64 [ {}, %{} ], [ {}, %{} ]",
            indent, phi_reg, cache_val, hit_label, v, miss_label
        )
        .ok();
        self.fun.invalidate_state_value_cache();
        Some(TypedRegister {
            name: phi_reg,
            ty: Type::int(),
        })
    }

    // ═══════════════════════════════════════════════════════════════
    // Section 4: String Operations
    // ═══════════════════════════════════════════════════════════════

    /// Emit inline string concatenation: malloc + header setup + memcpy.
    /// Both operands are i8* (Briev header pointers). Returns i64-tagged.
    ///
    /// Tag convention (2026-06-19):
    ///   bit 0 = static string constant (don't free, don't read header at -16)
    ///   bit 1 = temporary concat result (safe to free when consumed)
    ///   State-loaded strings have both bits clear (heap, state-owned).
    ///
    /// Why inline instead of sprintf/strcat: the compiler knows each
    /// operand's length at emit time (from header slot 1), so it computes
    /// the total allocation and emits memcpy calls that LLVM lowers to
    /// `rep movsb` or inline. sprintf scans for null terminators at runtime,
    /// losing length information.
    pub(crate) fn emit_inline_concat(
        &mut self,
        out: &mut String,
        indent: &str,
        a: &TypedRegister,
        b: &TypedRegister,
    ) -> TypedRegister {
        // 2026-08-01 (B4): the SSO concat path was retired — a String is a
        // ptr to [len][bytes] under the bits model.
        // 2026-10-23 (wasm32 concat): string operands are pointer-sized
        // handles, not the generic i64 boxed-word ABI. Box them at
        // ctx.int_bits so wasm32 gets a valid i32 conversion; native remains
        // i64. The result arena handle is likewise narrowed before inttoptr.
        let mut pointer_handle = |reg: &TypedRegister| -> String {
            if self.llvm_type(&reg.ty) == "ptr" {
                let boxed = self.fun.gen_reg();
                let hw = format!("i{}", self.ctx.int_bits);
                writeln!(
                    out,
                    "{}{} = ptrtoint ptr {} to {}",
                    indent, boxed, reg.name, hw
                )
                .ok();
                boxed
            } else {
                self.adapt_to_i64(out, indent, reg)
            }
        };
        let a_boxed = pointer_handle(a);
        let b_boxed = pointer_handle(b);
        let a_clean = self.emit_mask_tag(out, indent, &a_boxed, "cam");
        let b_clean = self.emit_mask_tag(out, indent, &b_boxed, "cbm");
        let ha = self.emit_inttoptr_reg(out, indent, "cha", &a_clean);
        let la = self.emit_load_length(out, indent, &ha, "clp", "cla");
        let hb = self.emit_inttoptr_reg(out, indent, "chb", &b_clean);
        let lb = self.emit_load_length(out, indent, &hb, "clq", "clb");
        let total = self.emit_add_const(out, indent, &la, &lb, "ctl");
        let alloc_size = self.compute_alloc_size(out, indent, &total, "chs", "cas");
        // 2026-11-16 (thread-lane E3): a partitioned arena has no single
        // `arena_ptr_idx` — the slots are per worker — so the gate must ask the
        // accessor, or every allocation in a pinned program silently falls back
        // to `malloc` and the partition is never used.
        let result_i64 = if self.arena_slots().is_some() && !self.fun.stateless_body {
            self.emit_arena_alloc(out, indent, &alloc_size)
        } else {
            // 2026-10-25: String headers and compute_alloc_size use i64 on
            // every target. Widening this as a native Int breaks wasm32 IR.
            // Retire with a coordinated change to the String length ABI.
            let size64 = alloc_size.clone();
            let ptr = self.fun.gen_reg();
            writeln!(out, "{}{} = call ptr @malloc(i64 {})", indent, ptr, size64).ok();
            let handle = self.fun.gen_reg();
            writeln!(out, "{}{} = ptrtoint ptr {} to i64", indent, handle, ptr).ok();
            self.fun
                .alloc_strategies
                .insert(handle.clone(), crate::backend::llvm::AllocStrategy::Malloc);
            handle
        };
        // Allocation follows the same state-aware policy as Alloc#.
        let result_handle = self.fun.gen_reg();
        let hw = format!("i{}", self.ctx.int_bits);
        if hw == "i32" {
            writeln!(
                out,
                "{}{} = trunc i64 {} to i32",
                indent, result_handle, result_i64
            )
            .ok();
        } else {
            writeln!(
                out,
                "{}{} = add i64 0, {}",
                indent, result_handle, result_i64
            )
            .ok();
        }
        let result_ptr = self.fun.next_reg_with_prefix("crp");
        self.emit_inttoptr(out, indent, &result_ptr, &result_handle);
        self.emit_write_header(out, indent, &result_ptr, &total, "chp", "cls");
        // First data copy: dest = result + 8 (after length prefix)
        let dest1 = self.fun.next_reg_with_prefix("cd1");
        writeln!(
            out,
            "{}{} = getelementptr i8, ptr {}, i64 8",
            indent, dest1, result_ptr
        )
        .ok();
        self.emit_copy_data(out, indent, &dest1, &ha, &la, "cac", "cds");
        // Second data copy: dest = result + 8 + la (after first string's data)
        let dest2_off = self.fun.next_reg_with_prefix("cd2");
        writeln!(out, "{}{} = add i64 8, {}", indent, dest2_off, la).ok();
        let dest2 = self.fun.next_reg_with_prefix("cdr");
        writeln!(
            out,
            "{}{} = getelementptr i8, ptr {}, i64 {}",
            indent, dest2, result_ptr, dest2_off
        )
        .ok();
        self.emit_copy_data(out, indent, &dest2, &hb, &lb, "cbc", "cdo");
        self.emit_null_terminate(out, indent, &result_ptr, &total, "cnt");
        self.emit_free_temporaries(out, indent, &a_boxed, &b_boxed, "cta", "cia", "ctb", "cib");
        self.emit_box_concat_result(out, indent, &result_ptr, "t")
    }

    /// Mask off tag bits (bit 0 = static, bit 1 = temp) from a boxed string.
    fn emit_mask_tag(&mut self, out: &mut String, indent: &str, val: &str, prefix: &str) -> String {
        let r = self.fun.next_reg_with_prefix(prefix);
        // 2026-08-01 (B4): the SSO 3-bit tagging was retired — a String is an
        // untagged ptr under the bits model; only the legacy 2-bit temp flag
        // remains (bit 1 = temporary concat result).
        // 2026-10-23 (wasm32 concat): masked handles follow the pointer width.
        let hw = format!("i{}", self.ctx.int_bits);
        writeln!(out, "{}{} = and {} {}, -4", indent, r, hw, val).ok();
        r
    }

    /// Ptrtoint for a string register: load data pointer.
    fn emit_inttoptr_reg(
        &mut self,
        out: &mut String,
        indent: &str,
        prefix: &str,
        val: &str,
    ) -> String {
        let r = self.fun.next_reg_with_prefix(prefix);
        self.emit_inttoptr(out, indent, &r, &val);
        r
    }

    /// Load the length from a string header's slot at index 1.
    fn emit_load_length(
        &mut self,
        out: &mut String,
        indent: &str,
        header_ptr: &str,
        gep_prefix: &str,
        load_prefix: &str,
    ) -> String {
        let lp = self.fun.next_reg_with_prefix(gep_prefix);
        writeln!(
            out,
            "{}{} = getelementptr i64, ptr {}, i64 0",
            indent, lp, header_ptr
        )
        .ok();
        let l = self.fun.next_reg_with_prefix(load_prefix);
        writeln!(out, "{}{} = load i64, ptr {}, align 8", indent, l, lp).ok();
        l
    }

    /// Emit `add i64 a, b`.
    fn emit_add_const(
        &mut self,
        out: &mut String,
        indent: &str,
        a: &str,
        b: &str,
        prefix: &str,
    ) -> String {
        let r = self.fun.next_reg_with_prefix(prefix);
        writeln!(out, "{}{} = add i64 {}, {}", indent, r, a, b).ok();
        r
    }

    /// Compute total allocation size: 8 (length prefix) + total_chars + 1 (null).
    fn compute_alloc_size(
        &mut self,
        out: &mut String,
        indent: &str,
        total_chars: &str,
        header_prefix: &str,
        alloc_prefix: &str,
    ) -> String {
        let hs = self.fun.next_reg_with_prefix(header_prefix);
        writeln!(out, "{}{} = add i64 8, {}", indent, hs, total_chars).ok();
        let as_ = self.fun.next_reg_with_prefix(alloc_prefix);
        writeln!(out, "{}{} = add i64 {}, 1", indent, as_, hs).ok();
        as_
    }

    /// Write the length + data to a new string allocation.
    /// Format: [i64 length][chars\0] — same as C heap string format.
    fn emit_write_header(
        &mut self,
        out: &mut String,
        indent: &str,
        result: &str,
        total: &str,
        hp_prefix: &str,
        len_prefix: &str,
    ) {
        let hp = self.fun.next_reg_with_prefix(hp_prefix);
        writeln!(out, "{}{} = bitcast ptr {} to ptr", indent, hp, result).ok();
        let ls = self.fun.next_reg_with_prefix(len_prefix);
        writeln!(
            out,
            "{}{} = getelementptr i64, ptr {}, i64 0",
            indent, ls, hp
        )
        .ok();
        writeln!(out, "{}store i64 {}, ptr {}, align 8", indent, total, ls).ok();
    }

    /// Copy string data from one allocation to another via memcpy.
    /// dest_ptr is the pre-computed destination pointer (e.g., result+8, result+8+la).
    fn emit_copy_data(
        &mut self,
        out: &mut String,
        indent: &str,
        dest_ptr: &str,
        header: &str,
        length: &str,
        src_prefix: &str,
        dest_prefix: &str,
    ) {
        // Source data is at header + 8 (skip length prefix)
        let src = self.fun.next_reg_with_prefix(src_prefix);
        writeln!(
            out,
            "{}{} = getelementptr i8, ptr {}, i64 8",
            indent, src, header
        )
        .ok();
        // Destination is the provided dest_ptr (caller computes the offset)
        let dest = self.fun.next_reg_with_prefix(dest_prefix);
        writeln!(out, "{}{} = bitcast ptr {} to ptr", indent, dest, dest_ptr).ok();
        self.emit_memcpy(out, indent, &dest, &src, length);
    }

    /// Write a null terminator at the end of the string data.
    fn emit_null_terminate(
        &mut self,
        out: &mut String,
        indent: &str,
        result: &str,
        total: &str,
        prefix: &str,
    ) {
        let nt = self.fun.next_reg_with_prefix(prefix);
        let nt_off = self.fun.next_reg_with_prefix("no");
        writeln!(out, "{}{} = add i64 8, {}", indent, nt_off, total).ok();
        writeln!(
            out,
            "{}{} = getelementptr i8, ptr {}, i64 {}",
            indent, nt, result, nt_off
        )
        .ok();
        writeln!(out, "{}store i8 0, ptr {}, align 1", indent, nt).ok();
    }

    /// Free heap-allocated temporaries (bit 1 set) when arena is not active.
    /// Static constants (bit 0=1) and state fields (bit 0=0,bit 1=0) preserved.
    fn emit_free_temporaries(
        &mut self,
        out: &mut String,
        indent: &str,
        a_boxed: &str,
        b_boxed: &str,
        tag_a_prefix: &str,
        is_a_prefix: &str,
        tag_b_prefix: &str,
        is_b_prefix: &str,
    ) {
        if self.fun.arena_slots.is_some() {
            return;
        }
        self.emit_free_one_temp(
            out,
            indent,
            a_boxed,
            tag_a_prefix,
            is_a_prefix,
            "free_a",
            "af_a",
        );
        self.emit_free_one_temp(
            out,
            indent,
            b_boxed,
            tag_b_prefix,
            is_b_prefix,
            "free_b",
            "af_b",
        );
    }

    /// Check tag bit 1 (legacy) or bit 2 (SSO) and conditionally free a
    /// temporary string allocation.
    fn emit_free_one_temp(
        &mut self,
        out: &mut String,
        indent: &str,
        boxed: &str,
        tag_prefix: &str,
        is_prefix: &str,
        free_label: &str,
        after_label: &str,
    ) {
        let tag = self.fun.next_reg_with_prefix(tag_prefix);
        // 2026-08-01 (B4): the SSO bit-2 temporary flag was retired; only the
        // legacy bit-1 (value 2) temporary-concat-result flag remains.
        // 2026-10-23 (wasm32 concat): the boxed handle and its temporary tag
        // share the pointer width. The tag bit itself remains value 2.
        let hw = format!("i{}", self.ctx.int_bits);
        writeln!(out, "{}{} = and {} {}, 2", indent, tag, hw, boxed).ok();
        let is_temp = self.fun.next_reg_with_prefix(is_prefix);
        writeln!(out, "{}{} = icmp ne {} {}, 0", indent, is_temp, hw, tag).ok();
        let fl = format!("{}_{}", free_label, self.fun.txn_counter);
        let afl = format!("{}_{}", after_label, self.fun.txn_counter);
        self.fun.txn_counter += 1;
        writeln!(
            out,
            "{}br i1 {}, label %{}, label %{}",
            indent, is_temp, fl, afl
        )
        .ok();
        writeln!(out, "{}{}:", indent, fl).ok();
        let clean = self.emit_mask_tag(out, indent, boxed, &format!("cc{}", tag_prefix));
        // Free temporary malloc results directly. `rt_free` is the arena
        // no-op and must not receive heap allocations created by a stateless
        // concat path (2026-10-25).
        if self.ctx.defn_params.contains_key("rt_free") {
            // 2026-09-23 (stateless-defn mechanism): rt_free's body is
            // `term 0;` — it takes NO state. Gate on defn_takes_state so a
            // stateless caller does not reference an undefined %state.
            let st = if self.ctx.defn_takes_state("rt_free") {
                "ptr %state, "
            } else {
                ""
            };
            // 2026-10-07 (wasm32): the defn is `(p: Int) -> Int` — param and
            // return are i{int_bits} (i64 native, i32 wasm32). The old
            // hardcoded `call i64 @__briev_free(ptr ...)` mismatched the
            // wasm32 define (i32) in both positions; LLVM lowers a funcref
            // signature mismatch to an unreachable trap stub.
            let param_ll = self
                .ctx
                .defn_params
                .get("rt_free")
                .and_then(|ps| ps.first())
                .map(|t| self.llvm_type(t))
                .unwrap_or_else(|| self.llvm_type(&Type::int()));
            let ret_ll = self.defn_call_ret_ll("rt_free");
            // `clean` is the address as an i64 int (emit_mask_tag); adapt it
            // to the defn's param LLVM type (i64 → no-op, ptr → inttoptr,
            // narrower iN → trunc). i64 is the widest — never zext here.
            let clean_ll = format!("i{}", self.ctx.int_bits);
            let p = if param_ll == clean_ll {
                clean.clone()
            } else if param_ll == "i64" {
                let t = self.fun.gen_reg();
                writeln!(out, "{}{} = zext {} {} to i64", indent, t, clean_ll, clean).ok();
                t
            } else {
                let t = self.fun.gen_reg();
                if param_ll == "ptr" {
                    self.emit_inttoptr(out, indent, &t, &clean);
                } else {
                    writeln!(
                        out,
                        "{}{} = trunc {} {} to {}",
                        indent, t, clean_ll, clean, param_ll
                    )
                    .ok();
                }
                t
            };
            writeln!(
                out,
                "{}call {} @rt_free({}{} {})",
                indent, ret_ll, st, param_ll, p
            )
            .ok();
        } else {
            let free_ptr =
                self.emit_inttoptr_reg(out, indent, &format!("cf{}", tag_prefix), &clean);
            writeln!(out, "{}call void @free(ptr {})", indent, free_ptr).ok();
        }
        writeln!(out, "{}br label %{}", indent, afl).ok();
        writeln!(out, "{}{}:", indent, afl).ok();
        // 2026-10-23 (match phi predecessor): concat cleanup creates blocks
        // inside the current expression. The continuation now starts at the
        // after-free block; stale arm labels are invalid phi predecessors.
        self.fun.cur_block = Some(afl);
    }

    /// Box a concat result pointer to i64 with temporary tag (bit 1 set).
    fn emit_box_concat_result(
        &mut self,
        out: &mut String,
        indent: &str,
        result: &str,
        prefix: &str,
    ) -> TypedRegister {
        // 2026-08-01 (B4): a String value is an UNTAGGED ptr to [len][bytes]
        // under the bits model — the concat result is the allocated buffer ptr
        // itself. The old OR 2 (temp-bit tag) boxing returned an i64, which
        // broke consumers expecting a ptr (`__print_str(ptr)`).
        let v = self.fun.next_reg_with_prefix(prefix);
        writeln!(out, "{}{} = bitcast ptr {} to ptr", indent, v, result).ok();
        TypedRegister {
            name: v,
            ty: Type::string(),
        }
    }

    /// Check if an identifier resolves to String/Data type via let bindings
    /// or struct field type hints.
    /// 2026-08-01 (B4): is_string_like (2-field structural heuristic) retired
    /// — protocol membership only.
    fn is_string_identifier(&self, name: &str) -> bool {
        let is_like = |t: &Type| -> bool {
            let is_data = self
                .ctx
                .type_universe
                .as_ref()
                .and_then(|u| t.universe_key().and_then(|k| u.get(k)))
                .map(|rt| rt.properties.contains_key("Cast.Blob"))
                .unwrap_or(false);
            self.is_protocol_member(t, "String") || is_data
        };
        if self
            .fun
            .let_binding_types
            .get(name)
            .map_or(false, |t| is_like(t))
        {
            return true;
        }
        if self
            .fun
            .let_original_types
            .get(name)
            .map_or(false, |t| is_like(t))
        {
            return true;
        }
        self.ctx
            .field_index_map
            .get(name)
            .and_then(|&idx| self.ctx.field_types.get(idx))
            .map(|ft| ft == "i8*" || ft == "ptr")
            .unwrap_or(false)
    }

    // ═══════════════════════════════════════════════════════════════
    // Section 5: Binary Operations
    // ═══════════════════════════════════════════════════════════════

    /// Emit LLVM IR for a binary operation between two expressions.
    /// Handles constant folding, native float ops, mixed float/int,
    /// fixed-width integer ops, and a generic i64 fallback.
    ///
    /// 2026-07-13: Phase 7B (custom operator dispatch) removed — the
    /// `phase7b_l`/`phase7b_r` variables were always `None` during the
    /// rewrite period. Operators are resolved via the projection system
    /// before reaching this function.
    pub(crate) fn emit_binop(
        &mut self,
        out: &mut String,
        indent: &str,
        l: &Expr,
        r: &Expr,
        int_op: &str,
        float_op: &str,
    ) -> TypedRegister {
        // Constant-fold integer binops at compile time
        let int_op_clean = int_op.strip_suffix(" nsw").unwrap_or(int_op);
        if let Some(folded) = self.try_fold_binop_constants(out, indent, l, r, int_op_clean) {
            return folded;
        }
        let a = self.emit_expr(out, l, indent);
        let b = self.emit_expr(out, r, indent);
        let a_is_native = self.is_native_float(&a.ty);
        let b_is_native = self.is_native_float(&b.ty);
        let dedup_key = self.build_dedup_key(
            Self::dedup_op(a_is_native, b_is_native, int_op, float_op),
            &a,
            &b,
        );
        if let Some(cached) = self.check_dedup_cache(&dedup_key) {
            let result_ty = a.ty.clone();
            return TypedRegister {
                name: cached,
                ty: result_ty,
            };
        }
        let ptr_ty = self.infer_ptr_type(&a.ty, &b.ty);
        if a_is_native && b_is_native && a.ty == b.ty {
            return self.emit_native_float_binop(out, indent, &a, &b, float_op, &dedup_key);
        }
        if a_is_native || b_is_native {
            return self.emit_mixed_binop(out, indent, &a, &b, int_op, &dedup_key, ptr_ty);
        }
        if !self.is_native_float(&a.ty) && a.ty == b.ty {
            return self.emit_fixed_width_binop(out, indent, &a, &b, int_op, &dedup_key);
        }
        self.emit_boxed_fallback_binop(out, indent, &a, &b, int_op, &dedup_key, ptr_ty)
    }

    /// Try to constant-fold a binary operation where both operands are Decimal.
    fn try_fold_binop_constants(
        &mut self,
        out: &mut String,
        indent: &str,
        l: &Expr,
        r: &Expr,
        int_op: &str,
    ) -> Option<TypedRegister> {
        let (Expr::Decimal(li), Expr::Decimal(ri)) = (l, r) else {
            return None;
        };
        let result = match int_op {
            "add" => Some(li.wrapping_add(*ri)),
            "sub" => Some(li.wrapping_sub(*ri)),
            "mul" => Some(li.wrapping_mul(*ri)),
            "sdiv" if *ri != 0 => Some(li / ri),
            "and" => Some(li & ri),
            "or" => Some(li | ri),
            "xor" => Some(li ^ ri),
            // 2026-12-06 (typed-asm plan C4b): a count outside the word is the
            // TOTAL answer, not a wrapped one. `wrapping_shl(64)` shifts by 0
            // and returns the operand, which contradicts both the typechecker
            // (it rejects that literal) and the emitted dynamic form (zero
            // fill). One semantic everywhere: every bit shifted out leaves 0.
            "shl" | "lshr" if *ri < 0 || *ri >= 64 => Some(0),
            "shl" => Some(li.wrapping_shl(*ri as u32)),
            "lshr" => Some((*li as u64).wrapping_shr(*ri as u32) as i64),
            _ => None,
        };
        let folded = result?;
        let v = self.fun.next_reg();
        writeln!(out, "{}{} = add i64 0, {}", indent, v, folded).ok();
        Some(TypedRegister {
            name: v,
            ty: Type::int(),
        })
    }

    /// Check if a type is a native float via the universe.
    /// 2026-07-19: Reads `category` property (set by normalizer's structural
    /// inference) instead of ALU. This handles all float-like types uniformly
    /// (Float, Float64, Bfloat16, FP16, user-defined float types).
    /// 2026-07-26: Check if a type implements a protocol by looking for
    /// Cast.<protocol> in its ResolvedType properties. No name matching.
    pub(super) fn is_protocol_member(&self, ty: &Type, protocol: &str) -> bool {
        // 2026-07-30: Check casting graph first — resolves protocol membership
        // from (type → protocol) via type_to_protocol. Only EXACT category match
        // qualifies as membership (is_protocol_member(Int, "Float") = false,
        // even though Int can be cast to Float — castability ≠ membership).
        if let Some(graph) = self.ctx.casting_graph.as_ref() {
            if let Some(universe) = self.ctx.type_universe.as_ref() {
                let (cat, var) = graph.type_to_protocol(universe, ty);
                let target = protocol.strip_prefix('#').unwrap_or(protocol);
                if cat == target {
                    return true;
                }
                // Variant membership: String<UTF8> is member of String if
                // UTF8 is the default variant for String.
                if !var.is_empty() && target == cat {
                    return true;
                }
            }
        }
        // Fallback: check Cast.* universe properties (primordial backward compat)
        // 2026-08-15 (fundamentals): property keys are `Cast.<Cat>` — strip the
        // `#` so a `Float` hashword matches the `Cast.Float` key.
        let prop_key = format!("Cast.{}", protocol.trim_start_matches('#'));
        self.ctx
            .type_universe
            .as_ref()
            .and_then(|u| ty.universe_key().and_then(|k| u.get(k)))
            .map(|rt| rt.properties.contains_key(&prop_key))
            .unwrap_or(false)
    }

    fn is_native_float(&self, ty: &Type) -> bool {
        self.is_protocol_member(ty, "Float")
    }

    /// Float-category width of a type — `Some(bits)` when the type is a
    /// Float member, read from its bits/maxbits universe metadata
    /// (16 → half, 32 → float, 64 → double; other widths fall through to
    /// the float spelling — the double branch is split off first). `None`
    /// for non-float types. 2026-09-02 (plan fundamental-parent-membership):
    /// the shape-driven replacement for emit_binary_op's type-name equality
    /// (rule 19) — Half, Float16, and every future float width flow the one
    /// path. Undo: restore the name matches in emit_binary_op.
    pub(super) fn float_category_bits(&self, ty: &Type) -> Option<u64> {
        if !self.is_protocol_member(ty, "Float") {
            return None;
        }
        let universe = self.ctx.type_universe.as_ref()?;
        let rt = ty.universe_key().and_then(|k| universe.get(k))?;
        rt.properties
            .iter()
            .find_map(|(k, pv)| match (k.as_str(), pv) {
                ("bits", crate::ast::PropertyValue::Int(n))
                | ("maxbits", crate::ast::PropertyValue::Int(n)) => Some(*n as u64),
                _ => None,
            })
            .or(Some(rt.max_bits))
    }

    /// 2026-08-01 (B1): Central String operand check — a Briev String value
    /// is a `ptr` to a length-prefixed `[len: i64][bytes]` buffer (bits model).
    /// This is the single decision point every String op default uses (Eq/Ne
    /// content compare, band/bor/bxor/bnot content ops). Rule #16: the pattern
    /// appeared 7× inline; it lives here so changing the String representation
    /// (or adding a sub-protocol) touches one place. Undo: replace with a bare
    /// is_protocol_member call at each site if the protocol check ever differs
    /// per op.
    pub(super) fn is_string_operand(&self, ty: &Type) -> bool {
        self.is_protocol_member(ty, "String")
    }

    /// 2026-10-12 (SPEC §8.6.1 Option B): is `elem_ty` a `dyn Trait` element of
    /// an analyzed collection — i.e. its buffer slot holds a 16-byte TAGGED BOX
    /// `[tag, payload]` that the read site must reconstruct into the 24-byte
    /// fat pointer the dispatch machinery consumes? Construction boxes EVERY
    /// element of an analyzed collection (any dispatch form), so the pair
    /// (element is `dyn`, collection has a `dyn_collection_info` entry) is the
    /// exact box contract. `false` for non-`dyn` elements and any index not
    /// reached through the tier2 `op At` dispatch (the enclosing collection is
    /// unknown, so the box shape cannot be assumed). Matched by the frontend's
    /// per-collection decision, never by a collection type name (Rule 19).
    pub(super) fn is_tagged_dyn_element(&self, elem_ty: &Type) -> bool {
        if !matches!(elem_ty, Type::Dyn(_)) {
            return false;
        }
        // The enclosing collection must be recorded (tier2 `op At` dispatch set
        // it) and its construction must have boxed every element — top-level
        // bindings live in `ctx.dyn_collection_info`, function-locals in
        // `fun.dyn_boxed_bindings`.
        match self.fun.current_dyn_collection.as_ref() {
            Some(name) => {
                self.ctx.dyn_collection_info.contains_key(name)
                    || self.fun.dyn_boxed_bindings.contains_key(name)
            }
            None => false,
        }
    }

    /// 2026-10-12 (SPEC §8.6.1 Option B): the concrete type whose per-trait
    /// thunk table a tagged-dyn read's fat-pointer table slot points at. The
    /// tag is the concrete's GLOBAL per-trait index; the per-collection set
    /// (from `dyn_collection_info`) maps the tag back to its concrete. For the
    /// Switch form the slot is unused (the switch inlines the impl bodies
    /// directly) — the value is a fallback for the Vtable form. Returns the
    /// first concrete in the per-collection set when the tag is not a
    /// compile-time constant (the switch form never reads this slot, so any
    /// concrete's table is a valid fallback address).
    pub(super) fn tag_concrete_for_read(&self, trait_name: &str, tag_reg: &str) -> String {
        // The per-collection concrete set: top-level bindings live in
        // `ctx.dyn_collection_info`, function-locals in `fun.dyn_boxed_bindings`.
        let concretes: Vec<String> = match self.fun.current_dyn_collection.as_ref() {
            Some(name) => {
                if let Some(info) = self.ctx.dyn_collection_info.get(name) {
                    info.concrete_set.iter().cloned().collect()
                } else if let Some(info) = self.fun.dyn_boxed_bindings.get(name) {
                    info.concrete_set.iter().cloned().collect()
                } else {
                    vec![trait_name.to_string()]
                }
            }
            None => vec![trait_name.to_string()],
        };
        let mut concretes = concretes;
        concretes.sort();
        // Prefer the tag's concrete if the tag is a compile-time constant
        // (a fresh element's tag is known at the read site for a literal);
        // else the first concrete (the switch form never uses this slot).
        if let Some(tag) = self.constant_value_of(tag_reg) {
            if (tag as usize) < concretes.len() {
                return concretes[tag as usize].clone();
            }
        }
        concretes
            .into_iter()
            .next()
            .unwrap_or_else(|| trait_name.to_string())
    }

    /// 2026-08-07 (Phase 7): is `ty` a Blob operand (the [len][bytes]
    /// byte-buffer protocol)? Resolved via the casting graph — never by type
    /// name (rules 14/18). 2026-08-15 (fundamentals): `Blob` → `Blob`.
    pub(super) fn is_blob_operand(&self, ty: &Type) -> bool {
        self.is_protocol_member(ty, "Blob")
    }

    /// 2026-08-28 (String ABI fix, obj params): the base obj name when `ty`
    /// is a registered struct/obj type (`Custom` or `Applied`) — `None` for
    /// anything else. Used to gate the boxed-obj-param recovery arm (an i64
    /// handle of obj type is a heap block, inttoptr recovers the self ptr).
    pub(super) fn boxed_obj_base(
        ty: &Type,
        struct_types: &std::collections::HashMap<String, Vec<(String, Type)>>,
    ) -> Option<String> {
        match ty {
            Type::Custom(n) | Type::Applied(n, _) if struct_types.contains_key(n) => {
                Some(n.clone())
            }
            _ => None,
        }
    }

    /// 2026-08-04 (compiler-in-Briev): is the receiver of a String operation
    /// semantically a String, even if its emitted register was boxed to an
    /// i64 handle (String param, frgn result) and is now typed Int/Custom?
    /// The physical value is still the [len][bytes] pointer. Check the reg
    /// first, then the binding's DECLARED type (a `let line: String = X`
    /// binds line→reg with let_original_types[line] = String).
    pub(super) fn is_semantic_string(&self, recv: &Expr, reg: &TypedRegister) -> bool {
        let name = if let Expr::Identifier(name) = recv {
            Some(name.as_str())
        } else {
            None
        };
        self.is_semantic_string_ident(name, reg)
    }

    /// 2026-11-13 (H5 phase C): identifier-keyed twin of `is_semantic_string`
    /// for HIR views (the HIR side probes its own identifier without an AST
    /// reconstruction).
    pub(super) fn is_semantic_string_ident(&self, name: Option<&str>, reg: &TypedRegister) -> bool {
        if self.is_string_operand(&reg.ty) {
            return true;
        }
        if let Some(name) = name {
            if let Some(orig) = self.fun.let_original_types.get(name) {
                return self.is_string_operand(orig);
            }
            if let Some(orig) = self.fun.let_binding_types.get(name) {
                return self.is_string_operand(orig);
            }
        }
        false
    }

    /// 2026-08-04 (compiler-in-Briev): the pointer form of a string operand
    /// for a content compare. A String operand that survived unboxed (a
    /// literal's `@str.N` global) is already a `ptr`; a boxed one
    /// (adapt_to_i64 lost the String type → i64 handle) must be inttoptr'd
    /// back to the [len][bytes] pointer before `briev_str_eq`.
    pub(super) fn string_ptr(
        &mut self,
        out: &mut String,
        indent: &str,
        reg: &TypedRegister,
    ) -> String {
        if self.is_string_operand(&reg.ty) {
            return reg.name.clone();
        }
        let p = self.fun.gen_reg();
        writeln!(out, "{}{} = inttoptr i64 {} to ptr", indent, p, reg.name).ok();
        p
    }

    /// 2026-11-03: static structs occupy their complete image in containers,
    /// although their callable ABI is a pointer. Keep storage sizing distinct
    /// from the callable carrier until destination layouts own both queries.
    pub(super) fn inline_struct_bytes(&self, ty: &Type) -> Option<u64> {
        let base = match ty {
            Type::Custom(name) | Type::Applied(name, _) => name,
            _ => return None,
        };
        if self.ctx.obj_types.contains(base) || self.is_enum_type_name(base) {
            return None;
        }
        let key = ty.to_string();
        if !self.ctx.struct_types.contains_key(&key) {
            return None;
        }
        Some(self.struct_type_size(&key))
    }

    pub(super) fn array_element_llvm_type(&self, ty: &Type) -> String {
        if let Some(bytes) = self.inline_struct_bytes(ty) {
            return format!("[{bytes} x i8]");
        }
        // 2026-11-03: arrays preserve the existing word-sized pointer-handle
        // storage ABI; scalar floating widths come from the casting graph.
        if matches!(ty, Type::Ptr(_) | Type::PtrConst(_)) {
            return "i64".into();
        }
        self.llvm_type(ty)
    }

    /// 2026-08-07 (Phase 7): the nested LLVM array type for a Vector —
    /// `Int[2][3]` → `[2 x [3 x i64]]`. Resolves each dimension (anonymous or
    /// a compile-time constant), mirroring push_field_type. Used by the
    /// multi-dim row-view GEPs.
    pub(super) fn vector_array_llvm_type(&self, ty: &Type) -> Option<String> {
        let Type::Vector(inner, dims) = ty else {
            return None;
        };
        if dims.is_empty() {
            return None;
        }
        let resolved = dims
            .iter()
            .map(|dim| self.vector_dimension_extent(dim))
            .collect::<Option<Vec<_>>>()?;
        let inner_llvm = self.array_element_llvm_type(inner);
        let mut arr_ty = inner_llvm;
        for n in resolved.iter().rev() {
            arr_ty = format!("[{} x {}]", n, arr_ty);
        }
        Some(arr_ty)
    }

    /// 2026-12-19 (#317): allocation, slicing and reflection consume the same
    /// dimension. Keep the 2026-10-03 folded-constant fallback for callers
    /// that hand the backend an AST without the typed frontend.
    pub(super) fn vector_dimension_extent(
        &self,
        dimension: &crate::ast::Dimension,
    ) -> Option<usize> {
        match dimension {
            crate::ast::Dimension::Anonymous(n) => Some(*n),
            crate::ast::Dimension::Named(_, n) if *n > 0 => Some(*n),
            crate::ast::Dimension::Named(name, _) => self
                .ctx
                .const_values
                .get(name)
                .copied()
                .filter(|value| *value > 0)
                .and_then(|value| usize::try_from(value).ok()),
            crate::ast::Dimension::Expression(_, n) if *n > 0 => Some(*n),
            crate::ast::Dimension::Expression(expr, _) => {
                crate::analysis::gemm_shape::lit(expr, &self.ctx.const_values)
                    .filter(|value| *value > 0)
                    .and_then(|value| usize::try_from(value).ok())
            }
        }
    }

    /// Choose the dedup opcode based on float vs int.
    fn dedup_op<'a>(
        a_is_native: bool,
        b_is_native: bool,
        int_op: &'a str,
        float_op: &'a str,
    ) -> &'a str {
        if a_is_native || b_is_native {
            float_op
        } else {
            int_op
        }
    }

    /// Build the dedup cache key if the opcode is long enough.
    fn build_dedup_key(
        &self,
        op: &str,
        a: &TypedRegister,
        b: &TypedRegister,
    ) -> Option<(String, String, String)> {
        if op.len() >= 3 {
            Some((op.to_string(), a.name.clone(), b.name.clone()))
        } else {
            None
        }
    }

    /// Check the expression dedup cache for a previously emitted result.
    fn check_dedup_cache(&self, key: &Option<(String, String, String)>) -> Option<String> {
        let key = key.as_ref()?;
        self.fun.expr_dedup_cache.get(key).cloned()
    }

    /// Infer pointer type preservation through arithmetic.
    fn infer_ptr_type(&self, a_ty: &Type, b_ty: &Type) -> Option<Type> {
        if Self::is_ptr_ty(a_ty) {
            Some(a_ty.clone())
        } else if Self::is_ptr_ty(b_ty) {
            Some(b_ty.clone())
        } else {
            None
        }
    }

    /// Emit a native float binary operation (fadd/fsub/fmul/fdiv).
    fn emit_native_float_binop(
        &mut self,
        out: &mut String,
        indent: &str,
        a: &TypedRegister,
        b: &TypedRegister,
        float_op: &str,
        dedup_key: &Option<(String, String, String)>,
    ) -> TypedRegister {
        let fa = self.ensure_float_reg(out, indent, a);
        let fb = self.ensure_float_reg(out, indent, b);
        let llvm_ty = self.operator_llvm_type(&a.ty);
        let fr = self.fun.next_reg_with_prefix("bfr");
        writeln!(
            out,
            "{}{} = {} {} {}, {}",
            indent, fr, float_op, llvm_ty, fa, fb
        )
        .ok();
        self.fun.reg_float_cache.insert(fr.clone(), fr.clone());
        if let Some(key) = dedup_key {
            self.fun.expr_dedup_cache.insert(key.clone(), fr.clone());
        }
        TypedRegister {
            name: fr,
            ty: a.ty.clone(),
        }
    }

    /// Emit a mixed float/int binary operation (box both to i64).
    fn emit_mixed_binop(
        &mut self,
        out: &mut String,
        indent: &str,
        a: &TypedRegister,
        b: &TypedRegister,
        int_op: &str,
        dedup_key: &Option<(String, String, String)>,
        ptr_ty: Option<Type>,
    ) -> TypedRegister {
        let v = self.fun.next_reg_with_prefix("t");
        let a_i64 = self.adapt_to_i64(out, indent, a);
        let b_i64 = self.adapt_to_i64(out, indent, b);
        writeln!(out, "{}{} = {} i64 {}, {}", indent, v, int_op, a_i64, b_i64).ok();
        if let Some(key) = dedup_key {
            self.fun.expr_dedup_cache.insert(key.clone(), v.clone());
        }
        TypedRegister {
            name: v,
            ty: ptr_ty.unwrap_or(Type::int()),
        }
    }

    /// Emit a fixed-width integer binary operation (native width, no boxing).
    fn emit_fixed_width_binop(
        &mut self,
        out: &mut String,
        indent: &str,
        a: &TypedRegister,
        b: &TypedRegister,
        int_op: &str,
        dedup_key: &Option<(String, String, String)>,
    ) -> TypedRegister {
        let v = self.fun.next_reg_with_prefix("t");
        let llvm_ty_str = self.llvm_type(&a.ty).to_string();
        writeln!(
            out,
            "{}{} = {} {} {}, {}",
            indent, v, int_op, llvm_ty_str, a.name, b.name
        )
        .ok();
        if let Some(key) = dedup_key {
            self.fun.expr_dedup_cache.insert(key.clone(), v.clone());
        }
        TypedRegister {
            name: v,
            ty: a.ty.clone(),
        }
    }

    /// Emit a generic i64 boxed binary operation fallback.
    fn emit_boxed_fallback_binop(
        &mut self,
        out: &mut String,
        indent: &str,
        a: &TypedRegister,
        b: &TypedRegister,
        int_op: &str,
        dedup_key: &Option<(String, String, String)>,
        ptr_ty: Option<Type>,
    ) -> TypedRegister {
        let v = self.fun.next_reg_with_prefix("t");
        let a_i64 = self.adapt_to_i64(out, indent, a);
        let b_i64 = self.adapt_to_i64(out, indent, b);
        writeln!(out, "{}{} = {} i64 {}, {}", indent, v, int_op, a_i64, b_i64).ok();
        if let Some(key) = dedup_key {
            self.fun.expr_dedup_cache.insert(key.clone(), v.clone());
        }
        TypedRegister {
            name: v,
            ty: ptr_ty.unwrap_or(Type::int()),
        }
    }

    /// Emit a resolved operator call.
    /// 2026-07-08: Phase 2D — handles Native storage (float/double) by
    /// calling ensure_float_reg on operands before emitting the opcode.
    ///
    /// The `implementation` expression is one of:
    ///   - `Identifier(name)` → call to function `name`
    ///   - `Quoted(llvm_op)` → inline LLVM instruction (e.g. "add nsw")
    ///   - Fallback → identity (no-op)
    fn emit_operator_call(
        &mut self,
        out: &mut String,
        indent: &str,
        a: &TypedRegister,
        b: &TypedRegister,
        implementation: &Expr,
    ) -> TypedRegister {
        let v = self.fun.next_reg();
        // 2026-07-31: Phase 3 (§8.4-D10) — native-float detection via protocol
        // membership (is_protocol_member(ty, "Float")) instead of the legacy
        // `alu` property string match.
        let is_native = self.is_protocol_member(&a.ty, "Float");
        let (op_a, op_b) = if is_native {
            (
                self.ensure_float_reg(out, indent, a),
                self.ensure_float_reg(out, indent, b),
            )
        } else {
            (a.name.clone(), b.name.clone())
        };
        let llvm_ty = self.operator_llvm_type(&a.ty);
        match implementation {
            Expr::Identifier(name) => {
                writeln!(
                    out,
                    "{}{} = call i64 @{}(i64 {}, i64 {})",
                    indent, v, name, op_a, op_b
                )
                .ok();
            }
            Expr::Quoted(llvm_op) => {
                let llvm_op_str = String::from_utf8_lossy(llvm_op);
                writeln!(
                    out,
                    "{}{} = {} {} {}, {}",
                    indent, v, llvm_op_str, llvm_ty, op_a, op_b
                )
                .ok();
                if is_native {
                    self.fun.reg_float_cache.insert(v.clone(), v.clone());
                }
            }
            _ => {
                writeln!(out, "{}{} = {} 0, {}", indent, v, llvm_ty, op_a).ok();
            }
        }
        TypedRegister {
            name: v,
            ty: a.ty.clone(),
        }
    }

    /// Emit LLVM IR for a comparison between two expressions.
    /// Handles constant folding, string trigger comparisons (compare first
    /// byte), and general float/int dispatch.
    pub(crate) fn emit_fcmp(
        &mut self,
        out: &mut String,
        indent: &str,
        l: &Expr,
        r: &Expr,
        cond: &str,
    ) -> TypedRegister {
        if let Some(folded) = self.try_fold_fcmp_constants(out, indent, l, r, cond) {
            return folded;
        }
        if let Some(result) = self.try_string_trigger_cmp(out, indent, l, r, cond) {
            return result;
        }
        let (a, b) = (
            self.emit_expr(out, l, indent),
            self.emit_expr(out, r, indent),
        );
        let c = self.fun.next_reg_with_prefix("c");
        if self.is_native_float(&a.ty) || self.is_native_float(&b.ty) {
            let fa = self.ensure_float_reg(out, indent, &a);
            let fb = self.ensure_float_reg(out, indent, &b);
            writeln!(out, "{}{} = fcmp {} float {}, {}", indent, c, cond, fa, fb).ok();
        } else {
            let icmp_cond = self.fcmp_to_icmp(cond);
            let a_i64 = self.adapt_to_i64(out, indent, &a);
            let b_i64 = self.adapt_to_i64(out, indent, &b);
            writeln!(
                out,
                "{}{} = icmp {} i64 {}, {}",
                indent, c, icmp_cond, a_i64, b_i64
            )
            .ok();
        }
        // 2026-10-15 (bool-width canonicalization): both branches above emit
        // an i1 (fcmp/icmp); I1 requires the canonical i8 Bool. (Note: this
        // path currently has no callers — the emit_binary_op comparison arms
        // carry their own fcmp+zext — fixed anyway so the helper upholds the
        // invariant if ever wired.)
        let z = self.fun.gen_reg();
        writeln!(out, "{}{} = zext i1 {} to i8", indent, z, c).ok();
        TypedRegister {
            name: z,
            ty: Type::bool_(),
        }
    }

    /// Fold constant integer comparisons at compile time.
    fn try_fold_fcmp_constants(
        &mut self,
        out: &mut String,
        indent: &str,
        l: &Expr,
        r: &Expr,
        cond: &str,
    ) -> Option<TypedRegister> {
        let (Expr::Decimal(li), Expr::Decimal(ri)) = (l, r) else {
            return None;
        };
        let result = match cond {
            "oeq" => li == ri,
            "one" => li != ri,
            "olt" => li < ri,
            "ole" => li <= ri,
            "ogt" => li > ri,
            "oge" => li >= ri,
            _ => false,
        };
        let v = self.fun.next_reg_with_prefix("t");
        if result {
            writeln!(out, "{}{} = and i8 1, 1", indent, v).ok();
        } else {
            writeln!(out, "{}{} = xor i8 1, 1", indent, v).ok();
        }
        Some(TypedRegister {
            name: v,
            ty: Type::bool_(),
        })
    }

    /// Try to compare a string trigger's first byte against a quoted literal.
    fn try_string_trigger_cmp(
        &mut self,
        out: &mut String,
        indent: &str,
        l: &Expr,
        r: &Expr,
        cond: &str,
    ) -> Option<TypedRegister> {
        let (trigger_expr, quoted) = if let Expr::Quoted(s) = r {
            if self.is_linked_string_trigger(l) {
                (l, s)
            } else {
                return None;
            }
        } else if let Expr::Quoted(s) = l {
            if self.is_linked_string_trigger(r) {
                (r, s)
            } else {
                return None;
            }
        } else {
            return None;
        };
        let a = self.emit_expr(out, trigger_expr, indent);
        let icmp_cond = self.fcmp_to_icmp(cond);
        let p = self.fun.next_reg_with_prefix("fp");
        self.emit_inttoptr(out, indent, &p, &a.name);
        let b = self.fun.next_reg_with_prefix("fb");
        writeln!(out, "{}{} = load i8, ptr {}, align 1", indent, b, p).ok();
        let z = self.fun.next_reg_with_prefix("fz");
        writeln!(out, "{}{} = zext i8 {} to i64", indent, z, b).ok();
        let byte_val = quoted.first().copied().unwrap_or(0u8) as i64;
        let c = self.fun.next_reg_with_prefix("fc");
        writeln!(
            out,
            "{}{} = icmp {} i64 {}, {}",
            indent, c, icmp_cond, z, byte_val
        )
        .ok();
        Some(TypedRegister {
            name: c,
            ty: Type::bool_(),
        })
    }

    /// Convert LLVM float comparison condition to integer icmp condition.
    fn fcmp_to_icmp(&self, cond: &str) -> &'static str {
        match cond {
            "oeq" => "eq",
            "one" => "ne",
            "olt" => "slt",
            "ole" => "sle",
            "ogt" => "sgt",
            "oge" => "sge",
            _ => "eq",
        }
    }

    // ═══════════════════════════════════════════════════════════════
    // Section 6: Projection Fast Path
    // ═══════════════════════════════════════════════════════════════

    /// Emit native LLVM IR for function metadata projections (Address, Name).
    /// Returns `Some(register)` if the target is a function name identifier.
    pub(super) fn try_emit_fn_projection(
        &mut self,
        out: &mut String,
        source: &Expr,
        _target: &str,
        indent: &str,
    ) -> Option<TypedRegister> {
        let name = match source {
            Expr::Identifier(n) => n.clone(),
            _ => return None,
        };
        let v = self.fun.next_reg_with_prefix("fnm");
        writeln!(out, "{}{} = or i64 {}, 0", indent, v, 0).ok();
        Some(TypedRegister {
            name: v,
            ty: Type::int(),
        })
    }

    /// Emit native LLVM IR for well-known projection operations
    /// (Add/Sub/Mul/Div/Eq/Ne/Lt/Le/Gt/Ge on Int/Float/Bool).
    ///
    /// Why this exists: Briev's projection system is generic (any operator
    /// on any type dispatches through UserDefinedWithArg). But for primitive
    /// types, the generic dispatch would load i64 → convert to native →
    /// exec op → convert back. This fast path skips both conversions.
    pub(super) fn try_projection_fast_path(
        &mut self,
        out: &mut String,
        src_val: &TypedRegister,
        name: &str,
        arg_expr: &Expr,
        indent: &str,
        v: &str,
    ) -> Option<TypedRegister> {
        let rhs = self.emit_expr(out, arg_expr, indent);
        // 2026-07-31: Phase 3 (§8.4) — fast-path selection via canonical
        // bootstrap types (Type::int()/float()/bool_()) instead of type-name
        // matching. Only the exact 64-bit Int / 32-bit Float / i8 Bool types
        // take the fast path: the fast-path opcodes are width-specific
        // (add i64 / icmp) and must not fire for Int8/Int32/Float64.
        if src_val.ty == Type::int() {
            self.projection_int_fast_path(out, src_val, &rhs, name, v, indent)
        } else if src_val.ty == Type::float() {
            self.projection_float_fast_path(out, src_val, &rhs, name, v, indent)
        } else if src_val.ty == Type::bool_() {
            self.projection_bool_fast_path(out, src_val, &rhs, name, v, indent)
        } else {
            None
        }
    }

    /// Emit a shift whose count is a runtime value.
    ///
    /// 2026-12-06 (typed-asm plan C4b): the shift instruction is REFLEXIVE and
    /// UNDEFINED at or beyond the operand width — LLVM makes it `poison`, and
    /// the hardware wraps the count. Neither is a language semantic, so the
    /// count is clamped to a defined value and the mathematical result is
    /// selected: every bit shifted out leaves 0 for `shl`/`lshr`, and the sign
    /// bit for `ashr` (which shifting by `width-1` produces exactly).
    ///
    /// A count the prover knows is in range (`Int in 0..W`, or a constant)
    /// makes both selects dead: the fact, not this guard, is the contract.
    pub(super) fn emit_total_shift(
        &mut self,
        out: &mut String,
        result: &str,
        op: &str,
        width: &str,
        lhs: &str,
        rhs: &str,
        indent: &str,
    ) {
        let bits: u64 = width.trim_start_matches('i').parse().unwrap_or(64);
        let in_range = self.fun.next_reg_with_prefix("shc");
        writeln!(out, "{indent}{in_range} = icmp ult {width} {rhs}, {bits}").ok();
        let clamped = self.fun.next_reg_with_prefix("shk");
        if op == "ashr" {
            writeln!(
                out,
                "{indent}{clamped} = select i1 {in_range}, {width} {rhs}, {width} {}",
                bits.saturating_sub(1)
            )
            .ok();
            writeln!(out, "{indent}{result} = ashr {width} {lhs}, {clamped}").ok();
            return;
        }
        writeln!(
            out,
            "{indent}{clamped} = select i1 {in_range}, {width} {rhs}, {width} 0"
        )
        .ok();
        let raw = self.fun.next_reg_with_prefix("shv");
        writeln!(out, "{indent}{raw} = {op} {width} {lhs}, {clamped}").ok();
        writeln!(
            out,
            "{indent}{result} = select i1 {in_range}, {width} {raw}, {width} 0"
        )
        .ok();
    }

    /// Fast-path projections for Int type.
    fn projection_int_fast_path(
        &mut self,
        out: &mut String,
        src: &TypedRegister,
        rhs: &TypedRegister,
        name: &str,
        v: &str,
        indent: &str,
    ) -> Option<TypedRegister> {
        let (op, is_cmp) = match name {
            "Add" => ("add", false),
            "Sub" => ("sub", false),
            "Mul" => ("mul", false),
            "Div" => ("sdiv", false),
            "Mod" => ("srem", false),
            "Eq" => ("icmp eq", true),
            "Ne" => ("icmp ne", true),
            "Lt" => ("icmp slt", true),
            "Le" => ("icmp sle", true),
            "Gt" => ("icmp sgt", true),
            "Ge" => ("icmp sge", true),
            "BitAnd" | "And" => ("and", false),
            "BitOr" | "Or" => ("or", false),
            "BitXor" => ("xor", false),
            "Shl" => ("shl", false),
            "Shr" => ("lshr", false),
            _ => return None,
        };
        // 2026-11-25 (P2b): the width comes from the OPERANDS, not from a
        // literal. `i64` here was wrong the moment a target's word is 32 bits:
        // `clock_monotonic_smoke` compared two i64 runtime results and the
        // comparison declared `i64` (fine) — but `arena`/`slice` paths produce
        // i32 registers that this same line declared i64, which LLVM rejects as
        // "defined as i32 but this instruction uses it as i64".
        let w = self.operand_width(src);
        if is_cmp {
            let cmp = self.fun.next_reg_with_prefix("pcmp");
            writeln!(
                out,
                "{}{} = {} {} {}, {}",
                indent, cmp, op, w, src.name, rhs.name
            )
            .ok();
            writeln!(out, "{}{} = zext i1 {} to {}", indent, v, cmp, w).ok();
            self.fun.record_value_width(v.to_string(), &w);
            Some(TypedRegister {
                name: v.to_string(),
                ty: Type::int(),
            })
        } else if matches!(op, "shl" | "lshr") {
            // 2026-12-06 (typed-asm plan C4b): the count is a runtime value, so
            // the hardware shift (undefined at or beyond the width) must not
            // be emitted bare.
            self.emit_total_shift(out, v, op, &w, &src.name, &rhs.name, indent);
            self.fun.record_value_width(v.to_string(), &w);
            Some(TypedRegister {
                name: v.to_string(),
                ty: Type::int(),
            })
        } else {
            writeln!(
                out,
                "{}{} = {} {} {}, {}",
                indent, v, op, w, src.name, rhs.name
            )
            .ok();
            self.fun.record_value_width(v.to_string(), &w);
            Some(TypedRegister {
                name: v.to_string(),
                ty: Type::int(),
            })
        }
    }

    /// Fast-path projections for Float type.
    fn projection_float_fast_path(
        &mut self,
        out: &mut String,
        src: &TypedRegister,
        rhs: &TypedRegister,
        name: &str,
        v: &str,
        indent: &str,
    ) -> Option<TypedRegister> {
        let (op, is_cmp) = match name {
            "Add" => ("fadd", false),
            "Sub" => ("fsub", false),
            "Mul" => ("fmul", false),
            "Div" => ("fdiv", false),
            "Eq" => ("fcmp oeq", true),
            "Ne" => ("fcmp one", true),
            "Lt" => ("fcmp olt", true),
            "Le" => ("fcmp ole", true),
            "Gt" => ("fcmp ogt", true),
            "Ge" => ("fcmp oge", true),
            _ => return None,
        };
        if is_cmp {
            let cmp = self.fun.next_reg_with_prefix("pcmp");
            writeln!(
                out,
                "{}{} = {} float {}, {}",
                indent, cmp, op, src.name, rhs.name
            )
            .ok();
            let ext = self.fun.next_reg_with_prefix("pce");
            writeln!(out, "{}{} = zext i1 {} to i64", indent, ext, cmp).ok();
            writeln!(out, "{}{} = sitofp i64 {} to float", indent, v, ext).ok();
            Some(TypedRegister {
                name: v.to_string(),
                ty: Type::float(),
            })
        } else {
            writeln!(
                out,
                "{}{} = {} float {}, {}",
                indent, v, op, src.name, rhs.name
            )
            .ok();
            Some(TypedRegister {
                name: v.to_string(),
                ty: Type::float(),
            })
        }
    }

    /// Fast-path projections for Bool type.
    /// 2026-11-28 (daily_use_smoke regression): canonicalize one Bool operand
    /// to i1 before the fast-path's i1 opcodes. Record-first: an i1/i8 record
    /// passes; a wider record truncs (and records); an absent record with the
    /// bool type + i8 spelling passes as before.
    fn canon_bool_operand(
        &mut self,
        out: &mut String,
        indent: &str,
        reg: &TypedRegister,
    ) -> String {
        self.harvest_emitted_widths(out);
        let recorded = self.fun.value_llvm_ty.get(&reg.name).cloned();
        match recorded.as_deref() {
            Some("i1") | Some("i8") => reg.name.clone(),
            Some(w) if w.starts_with('i') => {
                let t = self.fun.gen_reg();
                writeln!(out, "{}{} = trunc {} {} to i1", indent, t, w, reg.name).ok();
                self.fun.record_value_width(&t, "i1");
                t
            }
            _ if reg.ty == Type::bool_() && self.llvm_type(&reg.ty) == "i8" => reg.name.clone(),
            _ => reg.name.clone(),
        }
    }

    fn projection_bool_fast_path(
        &mut self,
        out: &mut String,
        src: &TypedRegister,
        rhs: &TypedRegister,
        name: &str,
        v: &str,
        indent: &str,
    ) -> Option<TypedRegister> {
        // 2026-11-28 (daily_use_smoke regression): the i1 opcodes here assume
        // BOTH operands are canonical i1 — the dispatch only checked src.ty.
        // A Bool-typed scrutinee whose register was emitted `add i64` (a
        // match literal, an i64 word) produced `icmp eq i1 <i64>`
        // (test_hashmap_rehash__foreach-dominance). Consult the RECORD of
        // each operand: an i1/i8 record is canonical; anything wider is
        // truncated to i1 first (an i1 compare of wide words is not the same
        // predicate). Records absent + bool type → the historic i8 path is
        // trusted as before.
        self.harvest_emitted_widths(out);
        let s = self.canon_bool_operand(out, indent, src);
        let r = self.canon_bool_operand(out, indent, rhs);
        match name {
            "And" => {
                writeln!(out, "{}{} = and i1 {}, {}", indent, v, s, r).ok();
                Some(TypedRegister {
                    name: v.to_string(),
                    ty: Type::bool_(),
                })
            }
            "Or" => {
                writeln!(out, "{}{} = or i1 {}, {}", indent, v, s, r).ok();
                Some(TypedRegister {
                    name: v.to_string(),
                    ty: Type::bool_(),
                })
            }
            "Eq" => {
                writeln!(out, "{}{} = icmp eq i1 {}, {}", indent, v, s, r).ok();
                Some(TypedRegister {
                    name: v.to_string(),
                    ty: Type::bool_(),
                })
            }
            "Ne" => {
                writeln!(out, "{}{} = icmp ne i1 {}, {}", indent, v, s, r).ok();
                Some(TypedRegister {
                    name: v.to_string(),
                    ty: Type::bool_(),
                })
            }
            _ => None,
        }
    }

    // Section 8: Cast Optimization (EOR)
    // ═══════════════════════════════════════════════════════════════

    /// Try to emit an EOR-optimized cast:
    /// `Cast(BinaryOp(Cast(a, T), Cast(b, T)), U)` where U -> T.
    /// If matched, emits the binary op directly without redundant casts.
    ///
    /// 2026-07-03: Cast elimination optimization — when both operands of a
    /// binary op are already the target type (cast_ty), and the outer cast
    /// target has a meld with cast_ty, emit the binary op directly in the
    /// inner types. This eliminates the inner casts entirely.
    pub(super) fn try_emit_eor(
        &mut self,
        out: &mut String,
        v: &str,
        inner: &Expr,
        target_ty: &Type,
        indent: &str,
    ) -> Option<TypedRegister> {
        let (kind, lhs, rhs) = match inner {
            Expr::BinaryOp(k, l, r) => (k, l.as_ref().clone(), r.as_ref().clone()),
            _ => return None,
        };
        let (Expr::Cast(_, lt), Expr::Cast(_, rt)) = (&lhs, &rhs) else {
            return None;
        };
        if lt != rt {
            return None;
        }
        let cast_ty = lt.clone();
        let target_name = target_ty.universe_key()?;
        let tu = self.ctx.type_universe.as_ref()?;
        // 2026-08-09 (Phase 12, SPEC §18.2): the meld gate is removed. The EOR
        // cast optimization now fires only when the cast type IS the target
        // type (the identity case the meld previously admitted).
        if cast_ty.universe_key()? != target_name {
            return None;
        }
        let _ = tu;
        let a = self.emit_expr(out, &lhs, indent);
        let b = self.emit_expr(out, &rhs, indent);
        if self.is_native_float(&cast_ty) {
            self.emit_eor_float_path(out, indent, v, kind, &a, &b, &cast_ty)
        } else {
            self.emit_eor_int_path(out, indent, v, kind, &a, &b, &cast_ty)
        }
    }

    /// Emit EOR float path: emit float binary op, bitcast/zext result to i64.
    fn emit_eor_float_path(
        &mut self,
        out: &mut String,
        indent: &str,
        v: &str,
        kind: &crate::ast::BinaryOpKind,
        a: &TypedRegister,
        b: &TypedRegister,
        cast_ty: &Type,
    ) -> Option<TypedRegister> {
        let fl_a = self.ensure_float_reg(out, indent, a);
        let fl_b = self.ensure_float_reg(out, indent, b);
        let fl_op = match kind {
            crate::ast::BinaryOpKind::Add => "fadd",
            crate::ast::BinaryOpKind::Sub => "fsub",
            crate::ast::BinaryOpKind::Mul => "fmul",
            crate::ast::BinaryOpKind::Div => "fdiv",
            _ => return None,
        };
        writeln!(out, "{}{} = {} float {}, {}", indent, v, fl_op, fl_a, fl_b).ok();
        let bi = self.fun.next_reg_with_prefix("eor_bi");
        writeln!(out, "{}{} = bitcast float {} to i32", indent, bi, v).ok();
        let ze = self.fun.next_reg_with_prefix("eor_ze");
        writeln!(out, "{}{} = zext i32 {} to i64", indent, ze, bi).ok();
        self.fun.reg_float_cache.insert(ze.clone(), v.to_string());
        let ret_ty = if cast_ty == &Type::float64() {
            Type::float64()
        } else {
            Type::float()
        };
        Some(TypedRegister {
            name: ze,
            ty: ret_ty,
        })
    }

    /// Emit EOR integer path: emit integer binary op directly.
    fn emit_eor_int_path(
        &mut self,
        out: &mut String,
        indent: &str,
        v: &str,
        kind: &crate::ast::BinaryOpKind,
        a: &TypedRegister,
        b: &TypedRegister,
        cast_ty: &Type,
    ) -> Option<TypedRegister> {
        let i_op = match kind {
            crate::ast::BinaryOpKind::Add => "add",
            crate::ast::BinaryOpKind::Sub => "sub",
            crate::ast::BinaryOpKind::Mul => "mul",
            crate::ast::BinaryOpKind::Div => "sdiv",
            _ => return None,
        };
        writeln!(out, "{}{} = {} i64 {}, {}", indent, v, i_op, a.name, b.name).ok();
        Some(TypedRegister {
            name: v.to_string(),
            ty: cast_ty.clone(),
        })
    }

    // ═══════════════════════════════════════════════════════════════
    // Section 9: Utility Methods (added 2026-07-14 for AST compat)
    // ═══════════════════════════════════════════════════════════════

    /// Width spelling for a Float-category bit width — the shared
    /// half/float/double(/i64-fallback) ladder. 2026-09-02 (plan
    /// fundamental-parent-membership): was repeated at the slot-derivation
    /// site and inside emit_binary_op.
    pub(crate) fn float_spelling(bits: u64) -> &'static str {
        if bits <= 16 {
            "half"
        } else if bits <= 32 {
            "float"
        } else if bits <= 64 {
            "double"
        } else {
            "i64"
        }
    }

    /// Mixed float/int binop operands: convert the integer side to the
    /// float width (sitofp) so both fcmp/fadd sides agree. Returns None
    /// when no conversion is needed (same-width Float operands, non-float
    /// ops). Ptr sides are left alone — the pointer arms handle them.
    /// 2026-09-02 (plan fundamental-parent-membership): the category
    /// protocol AUTHORIZES `y < 100`-style mixed comparisons (`y:
    /// Float16`, contract literals), and both the config templates and
    /// the fallback arms otherwise emit raw-mixed fcmp/fadd (invalid
    /// IR) — masked for Float32 by the folded-contract path taking those
    /// programs. Undo: delete and restore the unconverted operands.
    pub(crate) fn adapt_mixed_float_operands(
        &mut self,
        out: &mut String,
        indent: &str,
        l: &TypedRegister,
        r: &TypedRegister,
    ) -> Option<(TypedRegister, TypedRegister)> {
        let l_fbits = self.float_category_bits(&l.ty);
        let r_fbits = self.float_category_bits(&r.ty);
        if let Some(pair) = self.adapt_float_width_operands(out, indent, l, r) {
            return Some(pair);
        }
        let mixed = l_fbits.is_some() != r_fbits.is_some();
        if !mixed {
            return None;
        }
        let width = Self::float_spelling(l_fbits.or(r_fbits).unwrap_or(32));
        let fty = if l_fbits.is_some() {
            l.ty.clone()
        } else {
            r.ty.clone()
        };
        let lc = if l_fbits.is_some() || matches!(l.ty, Type::Ptr(_)) {
            l.clone()
        } else {
            let t = self.fun.gen_reg();
            let src_ty = self.llvm_type(&l.ty);
            writeln!(
                out,
                "{}{} = sitofp {} {} to {}",
                indent, t, src_ty, l.name, width
            )
            .ok();
            TypedRegister {
                name: t,
                ty: fty.clone(),
            }
        };
        let rc = if r_fbits.is_some() || matches!(r.ty, Type::Ptr(_)) {
            r.clone()
        } else {
            let t = self.fun.gen_reg();
            let src_ty = self.llvm_type(&r.ty);
            writeln!(
                out,
                "{}{} = sitofp {} {} to {}",
                indent, t, src_ty, r.name, width
            )
            .ok();
            TypedRegister { name: t, ty: fty }
        };
        Some((lc, rc))
    }

    /// 2026-11-19: comparisons and arithmetic may combine two Float protocol
    /// widths. Promote to the wider operand before either template or fallback
    /// emission; otherwise a Float64 result compared to a literal emits an
    /// invalid mixed-width fcmp. Retire when typed operands arrive promoted.
    fn adapt_float_width_operands(
        &mut self,
        out: &mut String,
        indent: &str,
        left: &TypedRegister,
        right: &TypedRegister,
    ) -> Option<(TypedRegister, TypedRegister)> {
        let left_bits = self.float_category_bits(&left.ty)?;
        let right_bits = self.float_category_bits(&right.ty)?;
        if left_bits == right_bits {
            return None;
        }
        let (narrow, wide) = if left_bits < right_bits {
            (left, right)
        } else {
            (right, left)
        };
        let source = self.llvm_type(&narrow.ty);
        let target = self.llvm_type(&wide.ty);
        // Non-IEEE formats use declared conversion lanes, not LLVM fpext.
        if !matches!(source.as_str(), "half" | "bfloat" | "float" | "double")
            || !matches!(target.as_str(), "half" | "bfloat" | "float" | "double")
            || source == target
        {
            return None;
        }
        let name = self.fun.gen_reg();
        writeln!(
            out,
            "{indent}{name} = fpext {} {} to {}",
            source, narrow.name, target
        )
        .ok();
        let promoted = TypedRegister {
            name,
            ty: wide.ty.clone(),
        };
        Some(if left_bits < right_bits {
            (promoted, right.clone())
        } else {
            (left.clone(), promoted)
        })
    }

    /// Normalize mixed integer operands to the wider declared LLVM width.
    /// Integer literals may retain their minimal physical width (for example
    /// i16 for 65535) while ordinary Int expressions use the target width.
    /// Binary operations require both registers to agree before emission.
    pub(crate) fn adapt_mixed_integer_operands(
        &mut self,
        out: &mut String,
        indent: &str,
        left: &TypedRegister,
        right: &TypedRegister,
    ) -> Option<(TypedRegister, TypedRegister)> {
        let left_ty = self.llvm_type(&left.ty);
        let right_ty = self.llvm_type(&right.ty);
        let left_bits = left_ty.strip_prefix('i')?.parse::<u32>().ok()?;
        let right_bits = right_ty.strip_prefix('i')?.parse::<u32>().ok()?;
        let target_bits = left_bits.max(right_bits).max(self.ctx.int_bits as u32);
        if left_bits == target_bits && right_bits == target_bits {
            return None;
        }
        let target_ty = format!("i{target_bits}");
        let normalize = |backend: &mut Self,
                         reg: &TypedRegister,
                         width: u32,
                         ty: &str,
                         output: &mut String|
         -> TypedRegister {
            if width == target_bits {
                return reg.clone();
            }
            let converted = backend.fun.gen_reg();
            let opcode = if backend.is_protocol_member(&reg.ty, "UInt") {
                "zext"
            } else {
                "sext"
            };
            writeln!(
                output,
                "{indent}{converted} = {opcode} {ty} {} to {target_ty}",
                reg.name
            )
            .ok();
            TypedRegister {
                name: converted,
                ty: Type::int(),
            }
        };
        Some((
            normalize(self, left, left_bits, &left_ty, out),
            normalize(self, right, right_bits, &right_ty, out),
        ))
    }

    /// Box a typed register to i64 for uniform state storage.
    /// Handles Float64(double)→bitcast→i64, Float(float)→bitcast→i32→zext→i64,
    /// Bool(i8)→zext→i64, String/Data(i8*)→ptrtoint→i64. Int is already i64 (identity).
    /// 2026-10-20 (obj-globals instance seeding): the INVERSE of
    /// `adapt_to_i64` for ONE boxed word — the instance box stores every
    /// member as an i64 word (see `box_pooled_instance_value`), and seeding a
    /// pool row must store each member at its COLUMN's native type. Returns
    /// the value register converted to `llvm_type(ty)`; aggregates (nested
    /// arrays) are returned unchanged and the caller skips them.
    pub(crate) fn adapt_from_i64(
        &mut self,
        out: &mut String,
        indent: &str,
        reg: &str,
        ty: &Type,
    ) -> String {
        let target = self.llvm_type(ty);
        match target.as_str() {
            "i64" => reg.to_string(),
            "i8" | "i16" | "i32" => {
                let r = self.fun.gen_reg();
                writeln!(out, "{}{} = trunc i64 {} to {}", indent, r, reg, target).ok();
                r
            }
            "float" => {
                let bits = self.fun.gen_reg();
                writeln!(out, "{}{} = trunc i64 {} to i32", indent, bits, reg).ok();
                let f = self.fun.gen_reg();
                writeln!(out, "{}{} = bitcast i32 {} to float", indent, f, bits).ok();
                f
            }
            "double" => {
                let d = self.fun.gen_reg();
                writeln!(out, "{}{} = bitcast i64 {} to double", indent, d, reg).ok();
                d
            }
            "ptr" => {
                let p = self.fun.gen_reg();
                writeln!(out, "{}{} = inttoptr i64 {} to ptr", indent, p, reg).ok();
                p
            }
            _ => reg.to_string(),
        }
    }

    /// Adapt a call argument to the callee's declared parameter representation.
    ///
    /// Returns `Some(reg)` when a representation conversion was EMITTED, `None`
    /// when the argument already matches (or no rule applies). Today the one
    /// rule is integer -> float: the typechecker admits a Decimal literal at a
    /// Float parameter (`try_coerce_via_parse` — `fround(7)` is designed to
    /// work), and the emitter must keep that promise with a `sitofp`/`fpext`
    /// instead of passing the integer bits into a float register. Widths are
    /// taken from the callee's declared LLVM type, so Float32 and Float64
    /// parameters both convert correctly.
    pub(crate) fn adapt_arg_to_param(
        &mut self,
        out: &mut String,
        indent: &str,
        reg: &TypedRegister,
        param_ty: &Type,
    ) -> Option<TypedRegister> {
        // 2026-12-18 (#274): a fixed `&T[N]` slice coerces to a typed pointer
        // at a `Ptr<T>` / `Ptr<T[N]>` parameter boundary by extracting the
        // data word. The length is proved at the typechecker; the ABI only
        // needs the address. This also preserves existing buffer-pointer APIs
        // that took `&array` as `Ptr<T[N]>` before slices landed.
        if matches!(reg.ty, Type::Slice { .. }) && matches!(param_ty, Type::Ptr(_)) {
            let ptr = self.fun.gen_reg();
            writeln!(
                out,
                "{indent}{ptr} = extractvalue {} {}, 0",
                slice_llvm_type(),
                reg.name
            )
            .ok();
            self.fun.record_value_width(ptr.clone(), "ptr");
            return Some(TypedRegister {
                name: ptr,
                ty: param_ty.clone(),
            });
        }
        let param_ll = self.llvm_type(param_ty);
        let param_is_float = param_ll == "float" || param_ll == "double";
        if !param_is_float {
            // 2026-11-25 (S3) — ATTEMPTED, MEASURED, REVERTED. Integer parameters ask
            // the same question this float arm answers, and ten of the wasm32 debt
            // programs are exactly that (`call i32 @briev_getenv_int_impl(i32 %t5)`
            // where `%t5` is i64). Two variants were tried and neither is shippable:
            //
            //  * converting every integer argument (zext and trunc) broke four more
            //    programs: the extra register changed which defns the liveness pass
            //    emits (`@put_bytes` / `@put_u8` lost their definition);
            //  * narrowing only, by the argument's DECLARED width, left
            //    `net_stack_helpers` red — `%ac3` is declared `Int` but emitted i64
            //    and reaches a call site that does not pass through here at all.
            //
            // So the missing piece is not this arm: it is a call-argument path that
            // every call site shares, and records that describe the emitted width.
            // Until then, converting here is a guess, and a guess at an ABI boundary
            // is worse than the known defect. Tracked in
            // docs/plans/2026-11-25-wasm32-debt-27-to-zero.md.
            return None;
        }
        let src_ll = self.llvm_type(&reg.ty);
        let src_is_int = src_ll.starts_with('i');
        if !src_is_int {
            return None; // already float-class, or pointer/aggregate: no rule
        }
        let converted = self.fun.gen_reg();
        if param_ll == "double" && src_ll == "i32" {
            // sitofp has no i32->double form issue, but keep the order explicit.
            writeln!(
                out,
                "{}{} = sitofp {} {} to double",
                indent, converted, src_ll, reg.name
            )
            .ok();
        } else {
            writeln!(
                out,
                "{}{} = sitofp {} {} to {}",
                indent, converted, src_ll, reg.name, param_ll
            )
            .ok();
        }
        Some(TypedRegister {
            name: converted,
            ty: param_ty.clone(),
        })
    }

    // 2026-12-21: tuple and boxed stores require a complete word even when
    // a cast emitted a narrower integer. Retire with typed slot conversion.
    fn widen_int_to_i64(
        &mut self,
        out: &mut String,
        indent: &str,
        reg: &TypedRegister,
        from: &str,
    ) -> String {
        let widened = self.fun.gen_reg();
        let val = &reg.name;
        let op = if self.is_protocol_member(&reg.ty, "UInt") {
            "zext"
        } else {
            "sext"
        };
        writeln!(out, "{indent}{widened} = {op} {from} {val} to i64").ok();
        self.fun.record_value_width(widened.clone(), BOXED_WORD);
        widened
    }

    pub(crate) fn adapt_to_i64(
        &mut self,
        out: &mut String,
        indent: &str,
        reg: &TypedRegister,
    ) -> String {
        // 2026-11-28 (RC1): the RECORD decides before the type. An argv word
        // load is i64 by ABI even where the bound param's Briev type is Int
        // (i32 on wasm32) — `sext i32 <i64 reg>` was the spawn/echo failure.
        self.harvest_emitted_widths(out);
        if let Some(word) = self.box_recorded_value(out, indent, reg) {
            return word;
        }
        // 2026-07-30: If already i64 (from state load), return as-is.
        // State fields are always stored as i64 regardless of Briev type,
        // so loads from %State produce i64 values that need no conversion.
        if self.llvm_type(&reg.ty) == "i64" {
            return reg.name.clone();
        }
        // Object and collection values use the target pointer-width integer as
        // their local handle, but boxed tuple/enum payload slots are always
        // i64 words. Widen that handle at the boxing boundary; treating it as
        // an already-boxed value emits an i32 register into an i64 store on
        // wasm32.
        let is_narrow_handle = match &reg.ty {
            Type::Tuple(_) => true,
            Type::Custom(name) | Type::Applied(name, _) => {
                self.ctx.obj_types.contains(name) || self.ctx.coll_storage.contains_key(name)
            }
            _ => false,
        };
        if is_narrow_handle {
            let llvm_ty = self.llvm_type(&reg.ty);
            if llvm_ty.starts_with('i') {
                let widened = self.fun.gen_reg();
                writeln!(
                    out,
                    "{}{} = zext {} {} to i64",
                    indent, widened, llvm_ty, reg.name
                )
                .ok();
                return widened;
            }
        }
        self.box_protocol_value(out, indent, reg)
    }

    fn narrow_box_operand(width: &str) -> bool {
        width
            .strip_prefix('i')
            .and_then(|n| n.parse::<u32>().ok())
            .is_some_and(|bits| (1..64).contains(&bits))
    }

    fn box_recorded_value(
        &mut self,
        out: &mut String,
        indent: &str,
        reg: &TypedRegister,
    ) -> Option<String> {
        let w = self.fun.value_llvm_ty.get(&reg.name)?.clone();
        if w == BOXED_WORD {
            return Some(reg.name.clone());
        }
        if w == "ptr" {
            // adapt_to_i64's contract: the caller stores into a BOXED
            // i64 slot. A real ptr register converts to i64 (with
            // record) — the target-word spelling broke 77 store sites
            // (accel_lane_report `store i64 %t45`).
            let conv = self.fun.gen_reg();
            writeln!(out, "{indent}{conv} = ptrtoint ptr {} to i64", reg.name).ok();
            self.fun.record_value_width(conv.clone(), BOXED_WORD);
            return Some(conv);
        }
        if Self::narrow_box_operand(&w)
            && (self.is_protocol_member(&reg.ty, "Int") || self.is_protocol_member(&reg.ty, "UInt"))
        {
            return Some(self.widen_int_to_i64(out, indent, reg, &w));
        }
        None
    }

    fn box_float_bits(&mut self, out: &mut String, indent: &str, reg: &TypedRegister) -> String {
        let maxbits = self
            .ctx
            .type_universe
            .as_ref()
            .and_then(|u| reg.ty.universe_key().and_then(|k| u.get(k)))
            .map(|rt| rt.max_bits)
            .unwrap_or(32);
        if maxbits > 32 {
            let tr = self.fun.gen_reg();
            writeln!(out, "{}{} = bitcast double {} to i64", indent, tr, reg.name).ok();
            tr
        } else {
            let tr = self.fun.gen_reg();
            writeln!(out, "{}{} = bitcast float {} to i32", indent, tr, reg.name).ok();
            let ze = self.fun.gen_reg();
            writeln!(out, "{}{} = zext i32 {} to i64", indent, ze, tr).ok();
            ze
        }
    }

    fn box_protocol_value(
        &mut self,
        out: &mut String,
        indent: &str,
        reg: &TypedRegister,
    ) -> String {
        // 2026-07-26: Protocol-driven dispatch. No name matching.
        let ty = &reg.ty;
        // Float protocol: convert float/double to i64
        if self.is_protocol_member(ty, "Float") {
            return self.box_float_bits(out, indent, reg);
        }
        // Bool protocol: zext i8 to i64
        if self.is_protocol_member(ty, "Bool") {
            let tr = self.fun.gen_reg();
            writeln!(out, "{}{} = zext i8 {} to i64", indent, tr, reg.name).ok();
            return tr;
        }
        // Char protocol: a Char reg is native i32 (literal/let/field/cast);
        // boxed Char params are i64 and typed Int in SSA, so they never reach
        // this arm (they hit the `llvm_type == i64` early return above).
        if self.is_protocol_member(ty, "Char") {
            let tr = self.fun.gen_reg();
            writeln!(out, "{}{} = zext i32 {} to i64", indent, tr, reg.name).ok();
            return tr;
        }
        // String / Blob protocol: a String is a ptr to [len][bytes] (B0),
        // so adapting to i64 is a ptrtoint. The SSO handle-extraction branch
        // was retired in B4.
        let is_string = self.is_protocol_member(ty, "String");
        let is_data = self.is_protocol_member(ty, "Blob");
        if is_string || is_data {
            let tr = self.fun.gen_reg();
            writeln!(out, "{}{} = ptrtoint ptr {} to i64", indent, tr, reg.name).ok();
            return tr;
        }
        // Int / UInt protocol: widen if narrower than i64
        if self.is_protocol_member(ty, "Int") || self.is_protocol_member(ty, "UInt") {
            let llvm_ty = self.llvm_type(ty);
            if Self::narrow_box_operand(&llvm_ty) {
                return self.widen_int_to_i64(out, indent, reg, &llvm_ty);
            }
        }
        // 2026-11-03: pointer handles have target width; boxed storage has
        // 64 bits. Preserve address bits rather than assuming a native i64.
        // Retire this conversion only with a coordinated boxed-ABI change.
        if matches!(ty, Type::Ptr(_) | Type::PtrConst(_)) {
            return self.pointer_handle_to_word(out, indent, reg);
        }
        reg.name.clone()
    }

    fn pointer_handle_to_word(
        &mut self,
        out: &mut String,
        indent: &str,
        reg: &TypedRegister,
    ) -> String {
        // 2026-11-17 (class C1): a `Ptr`-stamped value is USUALLY an i64 handle,
        // but not when it came from a ptr-typed global (`const UART_RX:
        // Ptr<Int>`), which loads as a real `ptr`. Returning the register
        // unchanged then stored a pointer into an i64 slot
        // (`store i64 %t0, ptr %ip_0`). The recorded width decides.
        if self
            .fun
            .value_llvm_ty
            .get(&reg.name)
            .map(|w| w == "ptr")
            .unwrap_or(false)
        {
            let converted = self.fun.gen_reg();
            // 2026-11-28 (RC1): the handle lives at the TARGET WORD (i32 on
            // wasm32) — `ptrtoint ptr -> i64` hardcoded the boxed width, and
            // the next consumer adapted from a wrong record (the rehash
            // `zext i32 %t100` over an i64 record). Record what was emitted.
            let hw = format!("i{}", self.ctx.int_bits);
            writeln!(
                out,
                "{indent}{converted} = ptrtoint ptr {} to {hw}",
                reg.name
            )
            .ok();
            self.fun.record_value_width(converted.clone(), hw);
            return converted;
        }
        if self.ctx.int_bits == 64 {
            return reg.name.clone();
        }
        let widened = self.fun.gen_reg();
        let opcode = if self.ctx.int_bits < 64 {
            "zext"
        } else {
            "trunc"
        };
        writeln!(
            out,
            "{indent}{widened} = {opcode} i{} {} to i64",
            self.ctx.int_bits, reg.name
        )
        .ok();
        widened
    }

    /// Emit a getelementptr for a state field and return the GEP register name.
    /// `prefix` is used to make register names unique within a function.
    /// 2026-07-31 (A4): Is a state field an LLVM aggregate (array) type?
    /// Aggregate fields are memory-resident — they are never loop-carried as
    /// scalar phis (a phi cannot hold a runtime-indexed array). The loop
    /// engines access them via the %State GEP path instead.
    pub(crate) fn is_aggregate_field(&self, name: &str) -> bool {
        self.ctx
            .field_index_map
            .get(name)
            .and_then(|idx| self.ctx.field_types.get(*idx))
            .map_or(false, |t| t.starts_with('['))
    }

    pub(crate) fn emit_state_gep(
        &mut self,
        out: &mut String,
        indent: &str,
        _prefix: &str,
        state_ptr: &str,
        idx: usize,
    ) -> String {
        // 2026-10-23 (webstack stateless fn): callable wrappers and pure defns
        // are emitted without %state. Web flush only applies to machine-state
        // transactions; stale webstack_enabled made LLVM reject their IR.
        if state_ptr == "%state" && self.fun.stateless_body {
            return String::new();
        }
        let r = self.fun.gen_reg();
        writeln!(
            out,
            "{}{} = getelementptr inbounds %State, ptr {}, i32 0, i32 {}",
            indent, r, state_ptr, idx
        )
        .ok();
        r
    }

    // 2026-07-19: DRY consolidation helpers — centralized state field access.
    // All 44 hand-rolled GEP+load/store sites should migrate to these.

    /// Load a state field as i64. Returns (register_name, briev_type).
    /// The briev type can be passed to ensure_typed_value for float unboxing.
    /// Load a state field with its native LLVM type. Returns (register_name, briev_type).
    pub(crate) fn emit_state_load_i64(
        &mut self,
        out: &mut String,
        indent: &str,
        name: &str,
    ) -> Option<(String, Type)> {
        let idx = *self.ctx.field_index_map.get(name)?;
        self.load_field_type(out, indent, idx)
    }

    /// LLVM storage type for a `plain let` global. Pointer handles use the
    /// i64 representation, matching `%State` Ptr slots and every consumer;
    /// the ptr conversion happens at call/index boundaries (P1-2).
    pub(crate) fn plain_global_llvm_type(&self, ty: &Type) -> String {
        if matches!(ty, Type::Ptr(_) | Type::PtrConst(_)) {
            return "i64".to_string();
        }
        if matches!(ty, Type::Slice { .. }) {
            return self.llvm_type(ty);
        }
        if *ty == Type::int() {
            return format!("i{}", self.ctx.int_bits);
        }
        protocol_llvm_type(ty, self.ctx.type_universe.as_ref())
    }

    /// 2026-10-21 (plain-context experiment): when enabled, plain fields are
    /// lowered through a stack `%PlainState` aggregate whose address is stashed
    /// in `@__briev_plain_ptr`, not through module-scope globals. This keeps
    /// the effect memory separate from machine `%State` for the mixed-loop
    /// experiment. Gated by `BRIEV_DIAG_PLAIN_CONTEXT=1`; unsupported
    /// non-literal plain initializers fall back to globals.
    pub(crate) fn plain_context_active(&self) -> bool {
        if std::env::var_os("BRIEV_DIAG_PLAIN_CONTEXT").is_none()
            || self.ctx.plain_index_map.is_empty()
        {
            return false;
        }
        self.ctx.plain_global_types.values().all(|(_, init)| {
            init.as_ref().map_or(true, |e| match e {
                crate::ast::Expr::Decimal(0) => true,
                crate::ast::Expr::Float(f) => *f == 0.0,
                crate::ast::Expr::Bool(false) => true,
                _ => false,
            })
        })
    }

    /// A usable `ptr` to the plain aggregate: the current `%plain` parameter
    /// when present, otherwise load the main-published pointer. Txn/cold
    /// bodies without a plain parameter use the latter during the experiment.
    pub(crate) fn emit_plain_ptr_value(&mut self, out: &mut String, indent: &str) -> String {
        if let Some(p) = &self.fun.plain_ptr {
            return p.clone();
        }
        let r = self.fun.gen_reg();
        writeln!(
            out,
            "{}{} = load ptr, ptr @__briev_plain_ptr, align 8",
            indent, r
        )
        .ok();
        r
    }

    /// Address of one field in the stack `%PlainState` aggregate.
    pub(crate) fn emit_plain_slot_addr(
        &mut self,
        out: &mut String,
        indent: &str,
        name: &str,
    ) -> Option<String> {
        let idx = *self.ctx.plain_index_map.get(name)?;
        let base = self.emit_plain_ptr_value(out, indent);
        let slot = self.fun.gen_reg();
        writeln!(
            out,
            "{}{} = getelementptr %PlainState, ptr {}, i32 0, i32 {}",
            indent, slot, base, idx
        )
        .ok();
        Some(slot)
    }

    pub(crate) fn is_enum_type_name(&self, name: &str) -> bool {
        self.ctx
            .generalized_destination_ownership
            .enums
            .contains_key(name)
    }

    /// Joined enum layout view. `EnumLoweringPlan` is the sole runtime source;
    /// `EnumLayoutPlanner` is retained only to build that plan.
    pub(crate) fn enum_layout(
        &self,
        ty: &crate::ast::Type,
    ) -> Option<crate::analysis::enum_layout::EnumLayout> {
        self.ctx.enum_lowering.layout(ty).cloned()
    }

    pub(crate) fn enum_value_repr_for(
        &self,
        ty: &crate::ast::Type,
    ) -> Option<crate::analysis::enum_layout::EnumValueRepr> {
        self.ctx
            .enum_lowering
            .entry(ty)
            .map(|entry| entry.representation)
    }

    /// 2026-10-25: an aggregate can outlive the caller-owned temporary image
    /// returned by an enum call. Give stored enum values an independent image;
    /// retain stack-backed calls for local consumers. Retire with an ownership
    /// proof that the source image already outlives the destination aggregate.
    pub(crate) fn own_enum_value(
        &mut self,
        out: &mut String,
        indent: &str,
        reg: &TypedRegister,
    ) -> TypedRegister {
        let Some(layout) = self.enum_layout(&reg.ty) else {
            return reg.clone();
        };
        let bytes = layout.image_words * 8;
        let bytes_str = bytes.to_string();
        let handle = self.adapt_to_i64(out, indent, reg);
        let source = self.fun.gen_reg();
        let destination = self.fun.gen_reg();
        let result = self.fun.gen_reg();
        writeln!(out, "{indent}{source} = inttoptr i64 {handle} to ptr").ok();
        writeln!(out, "{indent}{destination} = call ptr @malloc(i64 {bytes})").ok();
        self.emit_memcpy(out, indent, &destination, &source, &bytes_str);
        let hw = format!("i{}", self.ctx.int_bits);
        writeln!(out, "{indent}{result} = ptrtoint ptr {destination} to {hw}").ok();
        TypedRegister {
            name: result,
            ty: reg.ty.clone(),
        }
    }

    /// Centralised `llvm.memcpy` emission (Rule 17, issue #14).
    /// 2026-11-15: the three `llvm.memcpy.p0.p0.i64` call sites were
    /// independent `writeln!` copies; this method is the single point of
    /// emission. Aligned copies use `value_lowering::emit_copy_to_destination`.
    ///
    /// # Parameters
    /// - `destination` / `source`: LLVM pointer values (e.g. `"%dst"`).
    /// - `bytes`: byte count (already formatted as an integer literal).
    pub(crate) fn emit_memcpy(
        &self,
        out: &mut String,
        indent: &str,
        destination: &str,
        source: &str,
        bytes: &str,
    ) {
        writeln!(
            out,
            "{}call void @llvm.memcpy.p0.p0.i64(ptr {}, ptr {}, i64 {}, i1 false)",
            indent, destination, source, bytes
        )
        .ok();
    }

    /// 2026-10-25: returning a local enum must transfer its image to the
    /// caller-owned result slot before the local frame dies. Constructors may
    /// already use that slot; loading the full image first also permits aliasing.
    /// 2026-10-28: an exact source==destination handle is already caller-owned;
    /// copying it again dominated ws_frame by 3.85x.
    pub(crate) fn retain_enum_return(
        &mut self,
        out: &mut String,
        indent: &str,
        reg: &TypedRegister,
    ) -> TypedRegister {
        let Some(destination) = self.fun.enum_out_slot.clone() else {
            return reg.clone();
        };
        let words = self.enum_image_words(self.fun.item_return_type.as_ref());
        let handle = self.adapt_to_i64(out, indent, reg);
        let source_is_destination = self.fun.gen_reg();
        let destination_handle = self.fun.gen_reg();
        writeln!(
            out,
            "{indent}{destination_handle} = ptrtoint ptr {destination} to i64"
        )
        .ok();
        writeln!(
            out,
            "{indent}{source_is_destination} = icmp eq i64 {handle}, {destination_handle}"
        )
        .ok();
        let same_block = self.fun.next_label("ret_same");
        let copy_block = self.fun.next_label("ret_copy");
        let done_block = self.fun.next_label("ret_done");
        writeln!(
            out,
            "{indent}br i1 {source_is_destination}, label %{same_block}, label %{copy_block}"
        )
        .ok();
        writeln!(out, "{indent}{same_block}:").ok();
        writeln!(out, "{indent}  br label %{done_block}").ok();
        writeln!(out, "{indent}{copy_block}:").ok();
        let source = self.fun.gen_reg();
        writeln!(out, "{indent}{source} = inttoptr i64 {handle} to ptr").ok();
        let mut values = Vec::with_capacity(words);
        for word in 0..words {
            let address = self.fun.gen_reg();
            let value = self.fun.gen_reg();
            writeln!(
                out,
                "{indent}  {address} = getelementptr i64, ptr {source}, i64 {word}"
            )
            .ok();
            writeln!(out, "{indent}  {value} = load i64, ptr {address}").ok();
            values.push(value);
        }
        for (word, value) in values.iter().enumerate() {
            let address = self.fun.gen_reg();
            writeln!(
                out,
                "{indent}  {address} = getelementptr i64, ptr {destination}, i64 {word}"
            )
            .ok();
            writeln!(out, "{indent}  store i64 {value}, ptr {address}").ok();
        }
        writeln!(out, "{indent}  br label %{done_block}").ok();
        writeln!(out, "{indent}{done_block}:").ok();
        let result = self.fun.gen_reg();
        let hw = format!("i{}", self.ctx.int_bits);
        writeln!(out, "{indent}{result} = ptrtoint ptr {destination} to {hw}").ok();
        TypedRegister {
            name: result,
            ty: reg.ty.clone(),
        }
    }

    /// 2026-10-21 (B2 nested enum layout): image width in i64 words for a
    /// concrete enum type. Unknown/non-enum types use the legacy 2-word
    /// `{tag,payload}` floor.
    pub(crate) fn enum_image_words(&self, ty: Option<&crate::ast::Type>) -> usize {
        ty.and_then(|t| self.enum_layout(t))
            .map(|l| l.image_words)
            .unwrap_or(2)
            .max(2)
    }

    /// Proof-derived foreach slot obligations. The destination plan is a
    /// required pipeline input; an absent owner means this callable had no
    /// loop-carried bindings. A binding absent from the attached plan is
    /// iteration-local and must stay SSA.
    pub(crate) fn foreach_carrier_obligations(
        &self,
    ) -> Result<
        std::collections::BTreeMap<
            String,
            crate::analysis::destination_model::ForeachCarrierObligation,
        >,
        &'static str,
    > {
        if !self.ctx.destination_plan_attached {
            return Err("the compiler did not attach destination ownership before loop lowering");
        }
        let Some(owner) = self.fun.destination_owner.as_deref() else {
            return Ok(std::collections::BTreeMap::new());
        };
        Ok(self
            .ctx
            .generalized_destination_ownership
            .foreach_carrier_obligations(owner))
    }

    pub(crate) fn current_loop_field(
        &self,
        field: &str,
    ) -> Option<crate::analysis::destination_model::LoopFieldRepresentation> {
        self.fun
            .current_loop_engine
            .as_ref()
            .and_then(|engine| engine.fields.get(field))
            .map(|plan| plan.representation)
    }

    pub(crate) fn loop_field_is_phi(&self, field: &str) -> bool {
        matches!(
            self.current_loop_field(field),
            Some(
                crate::analysis::destination_model::LoopFieldRepresentation::Phi
                    | crate::analysis::destination_model::LoopFieldRepresentation::StateCarrier,
            )
        )
    }

    /// Whether a folded loop must publish `field` to `%State` at loop exit.
    ///
    /// A `Phi` is loop-local: its value is dead once the loop ends, unless a
    /// post-loop hoist still reads it. A `StateCarrier` is machine state read
    /// after the loop (another transaction, an observable contract, or an
    /// `out`/exit sink) and must be materialized. Unknown fields are stored
    /// conservatively; `Dead` and `LoopInvariant` are not.
    pub(crate) fn loop_field_needs_exit_store(&self, field: &str) -> bool {
        if !self.fun.pending_post_hoist.is_empty() {
            return true;
        }
        !matches!(
            self.current_loop_field(field),
            Some(
                crate::analysis::destination_model::LoopFieldRepresentation::Phi
                    | crate::analysis::destination_model::LoopFieldRepresentation::Dead
                    | crate::analysis::destination_model::LoopFieldRepresentation::LoopInvariant,
            )
        )
    }

    /// Shared word-image copy for stable carriers and inline enum images.
    /// Source and destination are already-resolved LLVM pointers.
    pub(crate) fn emit_word_image_copy(
        &mut self,
        out: &mut String,
        indent: &str,
        image: WordImageCopy<'_>,
    ) {
        let WordImageCopy {
            source,
            destination,
            words,
        } = image;
        for word in 0..words {
            let value = self.fun.gen_reg();
            let src_gep = self.fun.gen_reg();
            let dst_gep = self.fun.gen_reg();
            writeln!(
                out,
                "{indent}{src_gep} = getelementptr i64, ptr {source}, i64 {word}"
            )
            .ok();
            writeln!(
                out,
                "{indent}{dst_gep} = getelementptr i64, ptr {destination}, i64 {word}"
            )
            .ok();
            writeln!(out, "{indent}{value} = load i64, ptr {src_gep}").ok();
            writeln!(out, "{indent}store i64 {value}, ptr {dst_gep}").ok();
        }
    }

    /// True when this owner/type group has no observed escape, so the literal
    /// may live in the current function frame.
    pub(crate) fn object_literal_can_stack(&self, type_name: &str) -> bool {
        let Some(owner) = self.fun.destination_owner.as_deref() else {
            return false;
        };
        self.ctx
            .stack_object_types
            .get(owner)
            .is_some_and(|types| types.contains(type_name))
    }

    /// Exact byte image for an object-returning defn's declared result.
    pub(crate) fn object_image_bytes_for_defn(&self, name: &str) -> u64 {
        self.ctx
            .defn_return_types
            .get(name)
            .and_then(|types| types.first())
            .and_then(|ty| ty.universe_key())
            .map(|name| self.struct_type_size(name))
            .unwrap_or(0)
    }

    /// Image width for an enum-returning defn's declared return type.
    pub(crate) fn enum_image_words_for_defn(&self, name: &str) -> usize {
        self.ctx
            .defn_return_types
            .get(name)
            .and_then(|v| v.first())
            .map(|t| self.enum_image_words(Some(t)))
            .unwrap_or(2)
    }

    /// Store a value to a state field with the native LLVM type.
    /// The value should match the field's LLVM type (float, double, i64, etc.).
    pub(crate) fn emit_state_store_i64(
        &mut self,
        out: &mut String,
        indent: &str,
        name: &str,
        val: &str,
    ) -> Option<()> {
        // 2026-10-17 (plain storage): a plain let stores to its module-scope
        // @global — same value, no %State access (the alloca must never
        // escape through plumbing writes).
        if self.ctx.plain_lets.contains(name) {
            let ty = self
                .ctx
                .plain_global_types
                .get(name)
                .map(|(t, _)| t.clone())
                .unwrap_or(crate::ast::Type::int());
            let llvm_ty = self.plain_global_llvm_type(&ty);
            // 2026-11-24 (BUGS.md wasm32 width class): a plain slot is i64
            // (plain_global_llvm_type) but a handle value lives at the TARGET
            // word width in SSA — i32 on wasm32. Storing it verbatim emitted
            // `store i64 %t21` for an i32 `%t21` and LLVM rejected the module.
            // Box at this boundary, which is the design's rule for handles
            // ("narrow in SSA, widened at the boxing boundary", adapt_to_i64);
            // on a 64-bit target the widths already agree and nothing is
            // emitted.
            let val = self.box_handle_for_slot(out, indent, val, &ty, &llvm_ty);
            if self.plain_context_active() {
                let slot = self.emit_plain_slot_addr(out, indent, name)?;
                writeln!(
                    out,
                    "{}store {} {}, ptr {}, align 8",
                    indent, llvm_ty, val, slot
                )
                .ok();
            } else {
                writeln!(
                    out,
                    "{}store {} {}, ptr @{}, align 8",
                    indent, llvm_ty, val, name
                )
                .ok();
            }
            return Some(());
        }
        let idx = *self.ctx.field_index_map.get(name)?;
        // 2026-11-28 (router): a ptr-RECORDED value at an i64 state word is a
        // ptrtoint — a String-returning call (`let path: String =
        // current_path()`) returns a ptr register while the column is the
        // boxed i64 word; storing it verbatim emitted `store i64 <ptr>`
        // (router fixture, pre-existing on main).
        {
            self.harvest_emitted_widths(out);
            let recorded = self.fun.value_llvm_ty.get(val).cloned();
            let field_ty = self.ctx.field_types.get(idx).cloned().unwrap_or_default();
            if recorded.as_deref() == Some("ptr") && field_ty == BOXED_WORD {
                let t = self.fun.gen_reg();
                writeln!(out, "{indent}{t} = ptrtoint ptr {val} to {BOXED_WORD}").ok();
                self.fun.record_value_width(&t, BOXED_WORD);
                return self.store_field_type(out, indent, idx, &t);
            }
        }
        self.store_field_type(out, indent, idx, val)
    }

    /// Load a state field with its native LLVM type by index. Returns (register_name, briev_type).
    pub(crate) fn emit_state_load_i64_by_idx(
        &mut self,
        out: &mut String,
        indent: &str,
        idx: usize,
    ) -> (String, Type) {
        self.load_field_type(out, indent, idx).unwrap_or_else(|| {
            let v = self.fun.next_reg_with_prefix("slf");
            writeln!(out, "{}{} = add i64 0, 0", indent, v).ok();
            (v, Type::int())
        })
    }

    /// Store a value to a state field by index with the native LLVM type.
    pub(crate) fn emit_state_store_i64_by_idx(
        &mut self,
        out: &mut String,
        indent: &str,
        idx: usize,
        val: &str,
    ) {
        self.store_field_type(out, indent, idx, val);
    }

    /// A scalar state slot whose value the PE-2 load cache may carry across
    /// a summary-checked direct call. Pointer slots keep their separate
    /// provenance cache; aggregates/atomic/volatile slots are never cached.
    fn state_field_value_cacheable(&self, idx: usize) -> bool {
        if !self.fun.state_value_cache_enabled || self.fun.volatile_read {
            return false;
        }
        let Some(llvm_ty) = self.ctx.field_types.get(idx).map(String::as_str) else {
            return false;
        };
        let scalar = matches!(
            llvm_ty,
            "i8" | "i16" | "i32" | "i64" | "i128" | "float" | "double" | "half" | "bfloat"
        );
        if !scalar {
            return false;
        }
        let Some(name) = self
            .ctx
            .field_index_map
            .iter()
            .find_map(|(name, &field_idx)| (field_idx == idx).then_some(name))
        else {
            return false;
        };
        !self
            .ctx
            .atomic_fields
            .keys()
            .any(|key| key.rsplit_once('.').is_some_and(|(_, field)| field == name))
    }

    /// Internal helper: load a state field with its native LLVM type.
    pub(crate) fn load_field_type(
        &mut self,
        out: &mut String,
        indent: &str,
        idx: usize,
    ) -> Option<(String, Type)> {
        let briev_ty = self
            .ctx
            .field_briev_types
            .get(idx)
            .cloned()
            .unwrap_or(Type::int());
        let cacheable = self.state_field_value_cacheable(idx);
        if cacheable {
            if let Some((val, ty)) = self.fun.state_value_cache.get(&idx) {
                return Some((val.clone(), ty.clone()));
            }
        }
        // 2026-10-20 (pointer provenance): reuse the field's cached i64/ptr
        // pair. A Ptr field is not reassigned between nodes, and an
        // intra-function store invalidates the entry below.
        if matches!(briev_ty, Type::Ptr(_) | Type::PtrConst(_)) {
            if let Some((val, _)) = self.fun.state_ptr_cache.get(&idx) {
                return Some((val.clone(), briev_ty));
            }
        }
        let llvm_ty = self
            .ctx
            .field_types
            .get(idx)
            .cloned()
            .unwrap_or_else(|| "i64".to_string());
        if let Some((old_val, _)) = self.fun.state_ptr_cache.remove(&idx) {
            self.fun.canonical_ptrs.remove(&old_val);
        }
        let gep = self.fun.gen_reg();
        writeln!(
            out,
            "{}{} = getelementptr inbounds %State, ptr %state, i32 0, i32 {}",
            indent, gep, idx
        )
        .ok();
        let val = self.fun.gen_reg();
        write!(
            out,
            "{}{} = load {}, ptr {}, align {}",
            indent,
            val,
            llvm_ty,
            gep,
            self.align_of(&llvm_ty)
        )
        .ok();
        // 2026-07-27: Append !range metadata if this field has contract-driven or
        // type-driven bounds. The metadata node was created in emit_transaction.
        if let Some(field_name) = self.ctx.idx_to_field_name.get(&idx) {
            if let Some(mi) = self.ctx.field_to_meta_idx.get(field_name) {
                write!(out, ", !range !{}", mi).ok();
            }
        }
        writeln!(out).ok();
        // 2026-11-24 (BUGS.md wasm32 width class): record the loaded register's
        // physical width so handle consumers derive instead of assuming the
        // target word.
        self.fun.record_value_width(val.clone(), llvm_ty.clone());
        if cacheable {
            self.fun
                .state_value_cache
                .insert(idx, (val.clone(), briev_ty.clone()));
        }
        // 2026-10-20 (pointer provenance): Ptr-field caching is seeded once
        // at function entry by `preload_state_ptr_fields`; a load after a
        // store is emitted fresh and not re-cached, so it cannot be reused
        // from a non-dominating block. Do NOT emit !invariant.load here:
        // state fields can be reassigned (e.g. a linked-list head).
        Some((val, briev_ty))
    }

    /// Internal helper: store a value to a state field with its native LLVM type.
    fn store_field_type(
        &mut self,
        out: &mut String,
        indent: &str,
        idx: usize,
        val: &str,
    ) -> Option<()> {
        self.fun.invalidate_state_value_field(idx);
        let llvm_ty = self
            .ctx
            .field_types
            .get(idx)
            .cloned()
            .unwrap_or_else(|| "i64".to_string());
        let gep = self.fun.gen_reg();
        writeln!(
            out,
            "{}{} = getelementptr inbounds %State, ptr %state, i32 0, i32 {}",
            indent, gep, idx
        )
        .ok();
        writeln!(
            out,
            "{}store {} {}, ptr {}, align {}",
            indent,
            llvm_ty,
            val,
            gep,
            self.align_of(&llvm_ty)
        )
        .ok();
        Some(())
    }

    /// Ensure the value register has the expected LLVM type, inserting
    /// trunc/zext/bitcast as needed. Returns the possibly-converted register name.
    /// 2026-10-05 (BUGS.md int-literal-float-init): VALUE-semantic register
    /// coercion to a declared scalar type. `ensure_typed_value` reinterprets
    /// bit patterns (its (i64,float) arm bitcasts — right for `as`-cast
    /// storage adaptation); a DECLARED binding needs the VALUE converted:
    /// `let acc: Float = 0` must store sitofp(i64 0) = +0.0f, not the low
    /// bits. Handles (Ptr / struct / coll registers that are i64 by ABI)
    /// and unknown combos return the register unchanged — a visible clang
    /// error, never a silent miscompile.
    /// The declared LLVM return type of a Briev-defined callee, spelled the
    /// way `emit_definition` spells the `define` line (`llvm_ret_abi_type`).
    /// `None` for symbols the frontend did not define (C-runtime helpers,
    /// frgn imports) — those keep the legacy ABI the declare site spells.
    pub(crate) fn defn_declared_return_ll(&self, fname: &str) -> Option<String> {
        let tys = self.ctx.defn_return_types.get(fname)?;
        let first = tys.first()?;
        Some(self.llvm_ret_abi_type(first))
    }

    pub(crate) fn coerce_register_value(
        &mut self,
        out: &mut String,
        indent: &str,
        val: &crate::backend::llvm::TypedRegister,
        want_ty: &Type,
    ) -> crate::backend::llvm::TypedRegister {
        // 2026-12-18 (#274): slice value -> typed pointer (the same decay as
        // the call-argument rule, for let/assign coercion). Internal Ptr
        // representations are i64 handles; the emitter records that width so
        // the next pointer consumer converts it through the canonical path.
        if matches!(val.ty, Type::Slice { .. }) && matches!(want_ty, Type::Ptr(_)) {
            let ptr_word = self.ptr_int_ty();
            let ptr = self.fun.gen_reg();
            writeln!(
                out,
                "{indent}{ptr} = extractvalue {} {}, 0",
                slice_llvm_type(),
                val.name
            )
            .ok();
            self.fun.record_value_width(ptr.clone(), "ptr");
            let handle = self.fun.gen_reg();
            writeln!(out, "{indent}{handle} = ptrtoint ptr {ptr} to {ptr_word}").ok();
            self.fun.record_value_width(handle.clone(), ptr_word);
            return crate::backend::llvm::TypedRegister {
                name: handle,
                ty: want_ty.clone(),
            };
        }
        // Handle-like declared types: the register IS the value (i64 handle
        // ABI); no conversion exists or is wanted. The test is the STRUCT
        // TABLES (ensure_typed_value's rule), never the bare variant —
        // fundamental names surface as Custom("Float")/Custom("Int") and
        // MUST convert.
        let is_handle_ty = |t: &Type| match t {
            Type::Custom(n) | Type::Applied(n, _) => {
                self.ctx.struct_types.contains_key(n)
                    || self.ctx.obj_types.contains(n)
                    || self.ctx.coll_storage.contains_key(n)
            }
            Type::Ptr(_) | Type::Vector(_, _) => true,
            _ => false,
        };
        if is_handle_ty(want_ty) || is_handle_ty(&val.ty) {
            return val.clone();
        }
        let want_ll = self.llvm_type(want_ty);
        // 2026-10-25: boxed Bool/Char parameter registers are i64 in SSA
        // even though their Briev binding type reports flexible Int. Use the
        // physical width before choosing trunc/ext.
        let have_ll =
            if self.fun.boxed_scalar_regs.contains(&val.name) || val.name.starts_with("%ac") {
                "i64".to_string()
            } else {
                self.llvm_type(&val.ty)
            };
        if have_ll == want_ll {
            return val.clone();
        }
        if let (Some(have_bits), Some(want_bits)) = (
            have_ll
                .strip_prefix('i')
                .and_then(|n| n.parse::<u32>().ok()),
            want_ll
                .strip_prefix('i')
                .and_then(|n| n.parse::<u32>().ok()),
        ) {
            let op = if have_bits > want_bits {
                "trunc"
            } else if self.is_protocol_member(&val.ty, "UInt") {
                "zext"
            } else {
                "sext"
            };
            let r = self.fun.gen_reg();
            writeln!(
                out,
                "{}{} = {} {} {} to {}",
                indent, r, op, have_ll, val.name, want_ll
            )
            .ok();
            return crate::backend::llvm::TypedRegister {
                name: r,
                ty: want_ty.clone(),
            };
        }
        let r = self.fun.gen_reg();
        let emitted = match (have_ll.as_str(), want_ll.as_str()) {
            ("i64", "float") => {
                writeln!(out, "{}{} = sitofp i64 {} to float", indent, r, val.name).is_ok()
            }
            ("i64", "double") => {
                writeln!(out, "{}{} = sitofp i64 {} to double", indent, r, val.name).is_ok()
            }
            ("float", "double") => {
                writeln!(out, "{}{} = fpext float {} to double", indent, r, val.name).is_ok()
            }
            ("double", "float") => writeln!(
                out,
                "{}{} = fptrunc double {} to float",
                indent, r, val.name
            )
            .is_ok(),
            ("float", "i64") | ("double", "i64") => writeln!(
                out,
                "{}{} = fptosi {} {} to i64",
                indent, r, have_ll, val.name
            )
            .is_ok(),
            ("i64", "i32") => {
                writeln!(out, "{}{} = trunc i64 {} to i32", indent, r, val.name).is_ok()
            }
            ("i64", "i8") => {
                writeln!(out, "{}{} = trunc i64 {} to i8", indent, r, val.name).is_ok()
            }
            ("i8", "i64") | ("i32", "i64") => writeln!(
                out,
                "{}{} = zext {} {} to i64",
                indent, r, have_ll, val.name
            )
            .is_ok(),
            ("i32", "float") => {
                writeln!(out, "{}{} = sitofp i32 {} to float", indent, r, val.name).is_ok()
            }
            ("float", "i32") => {
                writeln!(out, "{}{} = fptosi float {} to i32", indent, r, val.name).is_ok()
            }
            // 2026-11-26: floating-width family (Float16 ↔ Float32 ↔ Float64)
            // and the integer↔half pairs. Missing before, so a Float16 return
            // or binding kept a `float` register and emitted `ret half
            // <floatreg>` (invalid IR). Value-semantic: fpext widens, fptrunc
            // narrows, sitofp/fptosi convert to/from an integer of any width
            // (the width comes from the operand, never a guessed literal).
            ("half", "float") | ("half", "double") => writeln!(
                out,
                "{}{} = fpext {} {} to {}",
                indent, r, have_ll, val.name, want_ll
            )
            .is_ok(),
            ("float", "half") | ("double", "half") => writeln!(
                out,
                "{}{} = fptrunc {} {} to {}",
                indent, r, have_ll, val.name, want_ll
            )
            .is_ok(),
            (_, "half") if have_ll.starts_with('i') => writeln!(
                out,
                "{}{} = sitofp {} {} to half",
                indent, r, have_ll, val.name
            )
            .is_ok(),
            ("half", _) if want_ll.starts_with('i') => writeln!(
                out,
                "{}{} = fptosi half {} to {}",
                indent, r, val.name, want_ll
            )
            .is_ok(),
            _ => false,
        };
        if !emitted {
            // Unknown combo: leave the register; the type mismatch surfaces
            // at clang (visible), never silently reinterpreted.
            return val.clone();
        }
        crate::backend::llvm::TypedRegister {
            name: r.to_string(),
            ty: want_ty.clone(),
        }
    }

    /// Lower a value into a declared scalar element/slot with VALUE semantics,
    /// then adapt the result to the slot's physical storage interpretation.
    ///
    /// 2026-12-18 (#309): element stores used to call `ensure_typed_value`
    /// directly. That helper is the storage/ABI adapter and intentionally
    /// reinterprets bit patterns (`i64 -> float` trunc+bitcast); using it for
    /// a declared `Float` element made an accepted `Int` expression store
    /// `f32::from_bits(n)` instead of the numeric `sitofp` value. The
    /// value-semantic conversion belongs here, before storage adaptation.
    /// Undo: remove this helper and restore the direct `ensure_typed_value`
    /// calls only together with a replacement that keeps numeric stores
    /// value-semantic.
    pub(crate) fn coerce_scalar_store_value(
        &mut self,
        out: &mut String,
        indent: &str,
        target: ScalarStoreValue<'_>,
    ) -> String {
        let coerced = self.coerce_register_value(out, indent, target.val, target.want_ty);
        self.ensure_typed_value(
            out,
            indent,
            target.slot_llvm_ty,
            &coerced.name,
            Some(coerced.ty.clone()),
            None,
        )
    }

    /// Normalize a value register to the target pointer-sized integer handle.
    pub(crate) fn pointer_handle_of(
        &mut self,
        out: &mut String,
        indent: &str,
        reg: &crate::backend::llvm::TypedRegister,
    ) -> String {
        // A `Ptr<T>` VALUE is an integer handle by internal convention even
        // though llvm_type(Ptr) spells "ptr"; adapt_to_i64 returns that handle
        // unchanged and converts genuine String/Blob ptr registers.
        //
        // 2026-12-07 (wasm32 re-baseline): the WIDTH of the operand decides the
        // conversion, not a hardcoded `i64`. An operand already at the target
        // word (an `inline_field_handle` projection on wasm32, recorded `i32`
        // by the emission) needs no narrowing; `zext i64 <i32 reg> to i32` was
        // the invalid cast that followed the record-first `inline_field_handle`
        // change (`struct_field_projection_arg` @main on wasm32). Record-first
        // (Golden Rule 26): the emitted width is the fact; the `i64`-wide
        // path is byte-for-byte as before.
        let hw = format!("i{}", self.ctx.int_bits);
        match self.fun.value_width(reg.name.as_str()) {
            // The operand is already at the target word — the handle lives there
            // (an `inline_field_handle` projection on wasm32). No conversion.
            Some(w) if w == hw => return reg.name.clone(),
            // The operand is an integer at another width (a boxed i64 handle
            // from `close_struct_image`). Narrow or widen to the word; the
            // recorded width travels with the result (Golden Rule 26).
            Some(w) if w.starts_with('i') && w != hw => {
                let owned = w.to_string();
                let t = self.fun.gen_reg();
                // Widths are NUMBERS, not string lengths: `i64` → `i32` is a
                // narrowing even though both spell three characters.
                let from_bits: u64 = owned[1..].parse().unwrap_or(64);
                let to_bits: u64 = hw[1..].parse().unwrap_or(32);
                let op = if from_bits > to_bits { "trunc" } else { "zext" };
                writeln!(
                    out,
                    "{}{} = {} {} {} to {}",
                    indent, t, op, owned, reg.name, hw
                )
                .ok();
                self.fun.record_value_width(&t, &hw);
                return t;
            }
            _ => {}
        }
        let wide = self.adapt_to_i64(out, indent, reg);
        if hw == "i64" {
            wide
        } else {
            let narrow = self.fun.gen_reg();
            writeln!(out, "{}{} = trunc i64 {} to {}", indent, narrow, wide, hw).ok();
            narrow
        }
    }

    /// Emit an inttoptr from a pointer-sized handle.
    /// Emit `inttoptr`, taking the source width from the register's RECORD.
    ///
    /// `inttoptr` requires its source width to match the operand exactly, and the
    /// backend hardcodes `i64` at ~40 sites. That is invisible on x86-64 — where the
    /// word IS 64 — and produced nine of the twenty-seven invalid programs in the
    /// 2026-11-25 cross-target sweep. Measured shape (`new_occupancy`):
    ///
    /// ```llvm
    ///     %t1_p = call ptr @malloc(i64 %t5)
    ///     %t1   = ptrtoint ptr %t1_p to i32     ; the handle lives at the WORD
    ///     ...
    ///     %t23  = inttoptr i64 %t1 to ptr       ; but %t1 is i32
    /// ```
    ///
    /// The fallback is deliberately `i64` and NOT `ctx.int_bits`: a blanket "always
    /// the target word" was tried first and broke 72 more programs, because plenty of
    /// operands really are i64 and carry no record (`%ac{i}` conversion slots are the
    /// clear case: `inttoptr i32 %ac0` is as invalid as the bug it replaced). So this
    /// changes the emission ONLY where the backend already knows the operand's width,
    /// and leaves every other site byte-for-byte as it was.
    pub(crate) fn inttoptr_word(
        &mut self,
        out: &mut String,
        indent: &str,
        dst: &str,
        operand: &str,
    ) {
        let width = match self.fun.value_width(operand) {
            // A `ptr` record means the operand is ALREADY a pointer, so there is
            // nothing to convert: `inttoptr i64 %t0` over `%t0 = inttoptr ... to ptr`
            // was the arena_smoke/spsc_smoke invalid IR. The identity has to be
            // emitted rather than skipped because the caller consumes `dst`.
            Some(w) if w == "ptr" => {
                writeln!(out, "{indent}{dst} = bitcast ptr {operand} to ptr").ok();
                self.fun.record_value_width(dst.to_string(), "ptr");
                return;
            }
            // A non-integer, non-pointer record (a float image) cannot be an
            // `inttoptr` source; fall back rather than emit malformed IR.
            Some(w) if w.starts_with('i') => w.to_string(),
            _ => FunctionContext::handle_int_ty().to_string(),
        };
        writeln!(out, "{indent}{dst} = inttoptr {width} {operand} to ptr").ok();
        // The result is a pointer by construction; saying so is what stops the next
        // consumer from re-boxing it (stage B: a producer records what it emitted).
        self.fun.record_value_width(dst.to_string(), "ptr");
    }

    pub(crate) fn pointer_from_handle(
        &mut self,
        out: &mut String,
        indent: &str,
        handle: &str,
    ) -> String {
        // 2026-11-25 (wave-11 S2, revised): the source width of `inttoptr` must
        // match the operand exactly, but a NAME-keyed record cannot be trusted to
        // say which form this particular register holds — names are reused across
        // bodies and across `--split` modules, and a stale `ptr` entry is exactly
        // issue #119. An attempt to select the width from the record here
        // reintroduced that bug (`store ptr %t11` where
        // `%t11 = trunc i64 %t10 to i32`, caught by `mistyped_operands` on
        // `generic_wasm_scan.rbv`), so the record is deliberately NOT consulted:
        // a handle's SSA form is the target word by documented convention, and
        // making the WIDTH type-directed is S3's job — where the value carries its
        // own LLVM type instead of being looked up by name.
        //
        // 2026-12-07 (wasm32 re-baseline): the convention says TARGET word, and
        // the operand's own record says what it was actually emitted as. The
        // record wins — a `ptrtoint ... to i32` handle (an inline struct literal,
        // `emit_struct_literal_handle`) passed through this helper emitted
        // `inttoptr i64 <i32> to ptr`, which the emitted-module check rejected
        // (`struct_field_projection_arg` @proj on wasm32). A `ptr` record means
        // the operand is already a pointer, so the conversion is an identity
        // bitcast, as `inttoptr_word` does; an integer record narrows or widens
        // to the target word first and is recorded, so the next consumer sees
        // the fact. Absent record: the target word, exactly as before (the
        // #119-safe path is unchanged).
        let ptr = self.fun.gen_reg();
        let hw = format!("i{}", self.ctx.int_bits);
        match self.fun.value_width(handle) {
            Some(w) if w == "ptr" => {
                writeln!(out, "{}{} = bitcast ptr {} to ptr", indent, ptr, handle).ok();
                self.fun.record_value_width(ptr.clone(), "ptr");
            }
            Some(w) if w.starts_with('i') => {
                let owned = w.to_string();
                if owned == hw {
                    writeln!(
                        out,
                        "{}{} = inttoptr {} {} to ptr",
                        indent, ptr, owned, handle
                    )
                    .ok();
                    self.fun.record_value_width(ptr.clone(), "ptr");
                } else {
                    let t = self.fun.gen_reg();
                    // Widths are NUMBERS, not string lengths: `i64` → `i32` is a
                    // narrowing even though both spell three characters.
                    let from_bits: u64 = owned[1..].parse().unwrap_or(64);
                    let to_bits: u64 = hw[1..].parse().unwrap_or(32);
                    let op = if from_bits > to_bits { "trunc" } else { "zext" };
                    writeln!(
                        out,
                        "{}{} = {} {} {} to {}",
                        indent, t, op, owned, handle, hw
                    )
                    .ok();
                    self.fun.record_value_width(&t, &hw);
                    writeln!(out, "{}{} = inttoptr {} {} to ptr", indent, ptr, hw, &t).ok();
                    self.fun.record_value_width(ptr.clone(), "ptr");
                }
            }
            _ => {
                writeln!(out, "{}{} = inttoptr {} {} to ptr", indent, ptr, hw, handle).ok();
                self.fun.record_value_width(ptr.clone(), "ptr");
            }
        }
        ptr
    }

    /// Box a handle-typed value for an integer slot of the given width.
    ///
    /// 2026-11-24 (BUGS.md wasm32 width class): a handle (Ptr / struct / object
    /// value) lives at the TARGET word width in SSA — i32 on wasm32, i64 on a
    /// 64-bit target — while a boxed slot is i64. The design's own rule
    /// (`adapt_to_i64`) is to widen at the boxing boundary; this is that step
    /// for callers that hold only a register name. The register's recorded
    /// width wins when present (`reg_value_ll`); otherwise the target word
    /// width is the documented SSA width for a handle. Non-handle types, and
    /// widths that already agree, are returned untouched, so a 64-bit build
    /// emits nothing new.
    fn box_handle_for_slot(
        &mut self,
        out: &mut String,
        indent: &str,
        val: &str,
        briev_ty: &Type,
        slot_llvm_ty: &str,
    ) -> String {
        // 2026-11-28 (router): String/Blob are ptr-REPRESENTED values — a
        // String-register stored into an i64 slot must ptrtoint (the router
        // plain-global `let path: String = current_path()` stored the raw
        // ptr). is_protocol_member is the rule-18 membership test.
        let handle_like = matches!(
            briev_ty,
            Type::Ptr(_) | Type::PtrConst(_) | Type::LayoutPtr(_)
        ) || matches!(briev_ty, Type::Custom(n) if self.ctx.struct_types.contains_key(n) || self.ctx.obj_types.contains(n))
            || matches!(briev_ty, Type::Applied(n, _) if self.ctx.struct_types.contains_key(n) || self.ctx.obj_types.contains(n))
            || self.is_protocol_member(briev_ty, "String")
            || self.is_protocol_member(briev_ty, "Blob");
        if !handle_like {
            return val.to_string();
        }
        let from = self
            .fun
            .value_llvm_ty
            .get(val)
            .cloned()
            .unwrap_or_else(|| format!("i{}", self.ctx.int_bits));
        if from == *slot_llvm_ty {
            return val.to_string();
        }
        // 2026-11-28 (RC1): a ptr-RECORDED handle at an integer slot is a
        // ptrtoint, not an int conversion — convert_int_width correctly
        // declines non-iN spellings, and the fall-through stored the raw ptr
        // into the i64 slot (plain_ptr_smoke's `store i64 %t0` over a ptr).
        if from == "ptr" && slot_llvm_ty.starts_with('i') {
            let t = self.fun.gen_reg();
            writeln!(out, "{indent}{t} = ptrtoint ptr {val} to {slot_llvm_ty}").ok();
            self.fun.record_value_width(&t, slot_llvm_ty);
            return t;
        }
        self.convert_int_width(out, indent, val, &from, slot_llvm_ty)
            .unwrap_or_else(|| val.to_string())
    }

    /// `box_handle_for_slot` for the plain-global publish sites, which know the
    /// global's name but not its Briev type in scope.
    pub(crate) fn box_plain_global_value(
        &mut self,
        out: &mut String,
        indent: &str,
        name: &str,
        val: &str,
        slot_llvm_ty: &str,
    ) -> String {
        let ty = self
            .ctx
            .plain_global_types
            .get(name)
            .map(|(t, _)| t.clone())
            .unwrap_or_else(Type::int);
        self.box_handle_for_slot(out, indent, val, &ty, slot_llvm_ty)
    }

    /// Widen or narrow an integer register to `to` (zext when growing, trunc
    /// when shrinking). Handles are unsigned addresses, so this never signs.
    /// `None` when either side is not a plain `iN` — the caller keeps its
    /// existing behaviour rather than inventing a conversion.
    /// The LLVM width of an operand that is already in a register.
    ///
    /// Asked in this order, and never guessed:
    ///   1. what the register was RECORDED as (the channel knows when a value's
    ///      physical form differs from its Briev type — a boxed handle, a runtime
    ///      call's fixed-width result);
    ///   2. otherwise what the Briev type resolves to for this target.
    ///
    /// A literal is not an option. `i64` written where a value happens to be the
    /// target word is the single most common defect in this backend (103
    /// `inttoptr i64` sites against 65 places that already ask `ctx.int_bits`),
    /// and it is invisible on x86-64 because there the guess is right.
    pub(crate) fn operand_width(&self, reg: &TypedRegister) -> String {
        if let Some(recorded) = self.fun.value_width(&reg.name) {
            return recorded.to_string();
        }
        self.llvm_type(&reg.ty)
    }

    /// The LLVM width a register was EMITTED as, with the emitted text
    /// harvested first: the record when the body has one, else the Briev
    /// type's lowering.
    ///
    /// `operand_width` asks the same question but never harvests, so it can
    /// miss a definition the caller has just written into `out`. This is the
    /// honest form for a call site that holds its own output buffer (Golden
    /// Rule 26: the emission is the fact; the type is a guess).
    pub(crate) fn emitted_operand_width(&mut self, out: &str, reg: &TypedRegister) -> String {
        self.harvest_emitted_widths(out);
        self.fun
            .value_llvm_ty
            .get(&reg.name)
            .cloned()
            .unwrap_or_else(|| self.llvm_type(&reg.ty))
    }

    /// Land an emitted value register at the function's declared return width
    /// (`fun.fn_ret_ty`) and return the register that carries it.
    ///
    /// The SOURCE width is the register's EMITTED width, never
    /// `llvm_type(reg.ty)` alone. The two disagree exactly where a value is
    /// promoted to the machine word while its Briev type lowers narrow: a
    /// boxed `Bool` parameter is `%ac0 = zext i8 %arg0 to i64` while
    /// `llvm_type(Bool)` is `i8` — the declared return ABI — so the type-only
    /// comparison saw `i8 == i8` and emitted `ret i8 %ac0`, invalid IR
    /// (issue #204). The same shape reaches this helper through a guard arm
    /// (`when c { term true; }; term def;`) and a `match` fallback arm
    /// (`A(b) => b, B => def`), which both hand back the parameter register.
    ///
    /// Conversions, in order: a float width difference (fpext/fptrunc), the
    /// integer word to a `ptr` ABI (inttoptr), a `Ptr` value to its `ptr` ABI,
    /// then any remaining integer width difference (zext/trunc).
    fn land_fixed_array_operand(
        &mut self,
        out: &mut String,
        indent: &str,
        reg: &TypedRegister,
        val_ty: String,
    ) -> (String, String) {
        let ret_ty = self.fun.fn_ret_ty.clone();
        // 2026-12-23: a fixed-array place (a struct field or local storage)
        // reaches the return edge as its address, while the array return ABI
        // is the aggregate image. Load the image before `ret`.
        if matches!(reg.ty, Type::Vector(..)) && val_ty == "ptr" && ret_ty.starts_with('[') {
            let image = self.fixed_array_value(out, indent, reg, &ret_ty);
            return (image, ret_ty);
        }
        (reg.name.clone(), val_ty)
    }

    pub(super) fn land_return_value(
        &mut self,
        out: &mut String,
        indent: &str,
        reg: &TypedRegister,
    ) -> String {
        let val_ty = self.emitted_operand_width(out, reg);
        let (name, val_ty) = self.land_fixed_array_operand(out, indent, reg, val_ty);
        let ret_ty = self.fun.fn_ret_ty.clone();
        if val_ty == ret_ty {
            // A `Ptr` value stored as the target word needs the inttoptr even
            // when `llvm_type(Ptr) == "ptr"` already matches the ABI.
            if val_ty == "ptr" && matches!(reg.ty, Type::Ptr(_)) {
                let c = self.fun.gen_reg();
                self.inttoptr_word(out, indent, &c, &name);
                return c;
            }
            return name.clone();
        }
        if let Some(op) = super::fp_cast_op(&val_ty, &ret_ty) {
            // 2026-11-22 (#153): a Float-category value at a different float
            // width than the declared result — the typechecker admits the
            // family, the width lane must land it.
            let c = self.fun.gen_reg();
            writeln!(
                out,
                "{}{} = {} {} {} to {}",
                indent, c, op, val_ty, name, ret_ty
            )
            .ok();
            return c;
        }
        if val_ty == "i64" && ret_ty == "ptr" {
            let c = self.fun.gen_reg();
            self.inttoptr_word(out, indent, &c, &name);
            return c;
        }
        // 2026-12-07 (wasm32 re-baseline): the target word at a `ptr` ABI —
        // the `i64` arm above only sees the BOXED word. On wasm32 a `Ptr` value
        // emitted as the i32 target word (an `as Int` result, a call result
        // recorded at the word width) falls through to `ret ptr <i32 reg>`,
        // which the verifier rejects (`arena_smoke` `ret ptr %t24`). Route it
        // through the same record-first inttoptr as the i64 case.
        if ret_ty == "ptr" && val_ty.starts_with('i') {
            let c = self.fun.gen_reg();
            self.inttoptr_word(out, indent, &c, &name);
            return c;
        }
        if val_ty == "ptr" && ret_ty.starts_with('i') {
            // A genuine pointer (a String/Data value, an aggregate image)
            // landing in an integer ABI slot — the reverse of the inttoptr
            // above (the callable-txn lane's original `ptr` → `i64` arm).
            let c = self.fun.gen_reg();
            writeln!(out, "{}{} = ptrtoint ptr {} to {}", indent, c, name, ret_ty).ok();
            self.fun.record_value_width(c.clone(), ret_ty.clone());
            return c;
        }
        if let Some(c) = self.convert_int_width(out, indent, &name, &val_ty, &ret_ty) {
            return c;
        }
        name.clone()
    }

    /// Convert a value register to the LLVM type of the local slot it is
    /// stored into, including the handle↔pointer cases
    /// `adapt_emitted_to_width` leaves alone.
    ///
    /// A struct VALUE is the boxed word handle (`i64`, `llvm_ret_abi_type`)
    /// while a struct local's slot holds the image ADDRESS (`ptr`,
    /// `llvm_type`) — the convention `bind_mutable_parameter` seeds a
    /// reassignable struct parameter with and `emit_identifier_load` reads
    /// back at. Storing the handle into the `ptr` slot emitted `store ptr
    /// %t14` with `%t14` defined `i64` (issue #205).
    pub(crate) fn adapt_emitted_to_slot(
        &mut self,
        out: &mut String,
        indent: &str,
        val: &TypedRegister,
        slot_ty: &str,
    ) -> String {
        let from = self.emitted_operand_width(out, val);
        if from == slot_ty {
            return val.name.clone();
        }
        if slot_ty == "ptr" {
            // `inttoptr_word` emits the identity bitcast for an operand it
            // already knows is a pointer and the recorded-width inttoptr
            // otherwise, so an integer handle becomes one at its own width.
            let c = self.fun.gen_reg();
            self.inttoptr_word(out, indent, &c, &val.name);
            return c;
        }
        if from == "ptr" {
            let c = self.fun.gen_reg();
            writeln!(
                out,
                "{}{} = ptrtoint ptr {} to {}",
                indent, c, val.name, slot_ty
            )
            .ok();
            self.fun.record_value_width(c.clone(), slot_ty.to_string());
            return c;
        }
        self.convert_int_width(out, indent, &val.name, &from, slot_ty)
            .unwrap_or_else(|| val.name.clone())
    }

    /// 2026-11-28 (wasm32 width-channel completion, RC1): adapt `val` to `to`
    /// using its RECORDED emitted width, never the Briev type. Harvests first
    /// so an already-emitted `load i64` is visible, then converts (zext/trunc)
    /// only when the record disagrees with `to`.
    ///
    /// Returns `val` unchanged when the record is absent (never invent — the
    /// unknown case keeps today's behaviour, which is why x86-64 stays
    /// byte-identical: every native record is already `i64`) or already equal.
    pub(crate) fn adapt_emitted_to_width(
        &mut self,
        out: &mut String,
        indent: &str,
        val: &str,
        to: &str,
    ) -> String {
        self.harvest_emitted_widths(out);
        let recorded = self.fun.value_llvm_ty.get(val).cloned();
        match recorded {
            Some(from) if from != to && from.starts_with('i') && to.starts_with('i') => self
                .convert_int_width(out, indent, val, &from, to)
                .unwrap_or_else(|| val.to_string()),
            _ => val.to_string(),
        }
    }

    /// 2026-11-28 (wasm32 width-channel completion, RC1): narrow `val` to
    /// `to` when its RECORDED emitted width is wider. The one-directional
    /// sibling of `convert_int_width`'s both-ways form: the wasm32 debt is
    /// exclusively "i64 word consumed at i32" — widening a narrow record
    /// (i8 bool at an i64 op) broke 4 native tests because the consumer
    /// declares the narrow width. Unknown/shorter records return `val`.
    pub(crate) fn narrow_emitted_to_width(
        &mut self,
        out: &mut String,
        indent: &str,
        val: &str,
        to: &str,
    ) -> String {
        self.harvest_emitted_widths(out);
        let recorded = self.fun.value_llvm_ty.get(val).cloned();
        let width_of = |w: &str| -> Option<u32> { w[1..].parse::<u32>().ok() };
        let (to_bits, from_bits) = match (width_of(to), recorded.as_deref().and_then(width_of)) {
            (Some(t), Some(f)) => (t, f),
            _ => return val.to_string(),
        };
        if from_bits <= to_bits {
            return val.to_string();
        }
        self.convert_int_width(out, indent, val, recorded.as_deref().unwrap(), to)
            .unwrap_or_else(|| val.to_string())
    }

    pub(crate) fn convert_int_width(
        &mut self,
        out: &mut String,
        indent: &str,
        val: &str,
        from: &str,
        to: &str,
    ) -> Option<String> {
        let width = |ty: &str| -> Option<u32> { ty.strip_prefix('i')?.parse().ok() };
        let (from_bits, to_bits) = (width(from)?, width(to)?);
        if from_bits == to_bits {
            return None;
        }
        let op = if from_bits < to_bits { "zext" } else { "trunc" };
        let result = self.fun.gen_reg();
        writeln!(out, "{indent}{result} = {op} {from} {val} to {to}").ok();
        // 2026-11-28 (RC1): the converted register's record must move WITH it
        // — an unrecorded result falls back to the Briev type at the next
        // consumer, which is exactly the type-derived guess this channel
        // exists to replace (the rehash `%t311` trunc consumed by
        // `icmp eq i64` was the measured failure).
        self.fun.record_value_width(result.clone(), to);
        Some(result)
    }

    pub(crate) fn ensure_typed_value(
        &mut self,
        out: &mut String,
        indent: &str,
        expected_llvm_ty: &str,
        val: &str,
        briev_ty: Option<Type>,
        _universe: Option<&crate::type_universe::TypeUniverse>,
    ) -> String {
        // 2026-08-13 (merge fix): Ptr<T> and struct/collection HANDLES are
        // stored as i64 (their llvm_type maps to "ptr" but the register is an
        // integer handle) — returned unchanged so a state-slot store never
        // double-ptrtoints them. Only genuine ptr registers (String/Data
        // values) convert in the ("ptr","i64") arm below.
        if let Some(ref bt) = briev_ty {
            if matches!(bt, Type::Ptr(_))
                || matches!(bt, Type::Custom(n) if self.ctx.struct_types.contains_key(n) || self.ctx.obj_types.contains(n))
                || matches!(bt, Type::Applied(n, _) if self.ctx.struct_types.contains_key(n) || self.ctx.obj_types.contains(n))
            {
                // 2026-11-24 (BUGS.md wasm32 width class): this pass-through
                // assumed a handle register is ALREADY at the slot width. A
                // handle lives at the target word width in SSA (i32 on wasm32)
                // while a boxed slot is i64, so the assumption holds only on
                // 64-bit targets. On wasm32 it emitted `store i64 %t21` for an
                // i32 `%t21` and LLVM rejected the module. Consult the RECORDED
                // register width and convert only when it differs; an unknown
                // width still passes through, so the ptr-typed arms below can
                // never double-ptrtoint a handle.
                let recorded = self.fun.value_llvm_ty.get(val).cloned();
                if let Some(from) = recorded {
                    if from != *expected_llvm_ty {
                        if let Some(converted) =
                            self.convert_int_width(out, indent, val, &from, expected_llvm_ty)
                        {
                            return converted;
                        }
                    }
                }
                return val.to_string();
            }
        }
        let Some(ref bt) = briev_ty else {
            return val.to_string();
        };
        let actual_ty = self.llvm_type(bt);
        if actual_ty == expected_llvm_ty {
            return val.to_string();
        }
        let actual_ty_clone = actual_ty.to_string();
        match (actual_ty.as_ref(), expected_llvm_ty) {
            // 2026-11-03: LLVM bitcasts require equal widths. Preserve the
            // Float32 image in the low word and zero-extend the carrier;
            // retire when all storage conversions share destination lowering.
            ("float", "i64") => {
                let bits = self.fun.gen_reg();
                let carrier = self.fun.gen_reg();
                writeln!(out, "{indent}{bits} = bitcast float {val} to i32").ok();
                writeln!(out, "{indent}{carrier} = zext i32 {bits} to i64").ok();
                carrier
            }
            ("double", "i64") => {
                let r = self.fun.gen_reg();
                writeln!(
                    out,
                    "{}{} = bitcast {} {} to i64",
                    indent, r, actual_ty_clone, val
                )
                .ok();
                r
            }
            ("i64", "double") => {
                let r = self.fun.gen_reg();
                writeln!(out, "{}{} = bitcast i64 {} to double", indent, r, val).ok();
                r
            }
            ("i64", "float") => {
                let tr = self.fun.gen_reg();
                writeln!(out, "{}{} = trunc i64 {} to i32", indent, tr, val).ok();
                let r = self.fun.gen_reg();
                writeln!(out, "{}{} = bitcast i32 {} to float", indent, r, tr).ok();
                r
            }
            // 2026-11-26: floating-width family (Float16 ↔ Float32 ↔ Float64).
            // The destination slot is a real floating width; convert the VALUE
            // (fpext/fptrunc). Leaving `val` unchanged emitted
            // `store half <floatreg>` — invalid IR (BUGS.md). A bitcast is
            // impossible across differing widths.
            ("float", "double") | ("half", "float") | ("half", "double") => {
                let r = self.fun.gen_reg();
                writeln!(
                    out,
                    "{indent}{r} = fpext {actual_ty_clone} {val} to {expected_llvm_ty}"
                )
                .ok();
                r
            }
            ("double", "float") | ("float", "half") | ("double", "half") => {
                let r = self.fun.gen_reg();
                writeln!(
                    out,
                    "{indent}{r} = fptrunc {actual_ty_clone} {val} to {expected_llvm_ty}"
                )
                .ok();
                r
            }
            // Integer ↔ half storage adaptation, mirroring the integer↔float
            // arms: keep the 16-bit image in the low word. The integer width
            // comes from the operand (`actual_ty_clone` / `expected_llvm_ty`),
            // never a guessed literal.
            (_, "half") if actual_ty.starts_with('i') => {
                let tr = self.fun.gen_reg();
                writeln!(out, "{indent}{tr} = trunc {actual_ty_clone} {val} to i16").ok();
                let r = self.fun.gen_reg();
                writeln!(out, "{indent}{r} = bitcast i16 {tr} to half").ok();
                r
            }
            ("half", _) if expected_llvm_ty.starts_with('i') => {
                let bits = self.fun.gen_reg();
                writeln!(out, "{indent}{bits} = bitcast half {val} to i16").ok();
                let r = self.fun.gen_reg();
                writeln!(out, "{indent}{r} = zext i16 {bits} to {expected_llvm_ty}").ok();
                r
            }
            ("i8", "i64") => {
                let r = self.fun.gen_reg();
                writeln!(out, "{}{} = zext i8 {} to i64", indent, r, val).ok();
                r
            }
            ("i32", "i64") => {
                let r = self.fun.gen_reg();
                writeln!(out, "{}{} = zext i32 {} to i64", indent, r, val).ok();
                r
            }
            // 2026-08-13 (merge fix): state-slot adaptation. A String/Data
            // value is a `ptr` ([len][bytes]) while the slot is i64 (the
            // %State struct stores most slots as i64) — store the pointer
            // as its integer address. A boxed i64 value into an i8 slot
            // (Bool state fields) or i32 slot truncates. (Callers skip this
            // for struct/collection HANDLES, whose registers are already i64
            // though their type maps to "ptr".)
            ("ptr", "i64") => {
                let r = self.fun.gen_reg();
                writeln!(out, "{}{} = ptrtoint ptr {} to i64", indent, r, val).ok();
                r
            }
            ("i64", "i8") => {
                let r = self.fun.gen_reg();
                writeln!(out, "{}{} = trunc i64 {} to i8", indent, r, val).ok();
                r
            }
            ("i64", "i32") => {
                let r = self.fun.gen_reg();
                writeln!(out, "{}{} = trunc i64 {} to i32", indent, r, val).ok();
                r
            }
            _ => val.to_string(),
        }
    }
}

/// Labels + bound inputs for [`LlvmBackend::emit_watchdog_gate`] —
/// `counter_reg` feeds `within N cycles`; `start_reg` feeds
/// `within N ms`; the fire path branches to `exit_label` and the
/// continue path falls into `hold_label`.
pub(crate) struct WatchdogGateLabels<'a> {
    pub counter_reg: Option<&'a str>,
    pub start_reg: Option<&'a str>,
    pub hold_label: &'a str,
    pub exit_label: &'a str,
}

impl LlvmBackend {
    /// 2026-10-17 (readiness gate 1): the watchdog LIVENESS GATE for the
    /// dispatch paths that previously dropped it (direct-SSA loop, InlineSsa,
    /// version-DAG, reactor tick). Semantics mirror the counter engine's
    /// `.cmwd_` gate (2026-08-01 C2/C3): CONTINUE while `?[cond]` holds —
    /// plus `within N cycles` against `counter_reg` and `within N ms`
    /// against `start_reg` when present — and on FALSE fire the on-fire
    /// handler (or `watchdog_fail` for a required watchdog) and branch to
    /// `exit_label` (the dispatch loop's exit). Control flow: this helper
    /// emits the condition, the branch, the fire block, and then the
    /// `hold_label:` block header, leaving `cur_block` at `hold_label` —
    /// the caller continues the loop body there.
    ///
    /// The counter engine's inline gate is left untouched (existing,
    /// proven path — Rule 6); this helper is the additive form for the
    /// four new sites. A `cycles_bound` with no `counter_reg`, or a
    /// `deadline_ns` with no `start_reg`, must be refused by the CALLER
    /// before reaching here — a bound this engine cannot evaluate must
    /// never be silently ignored.
    /// The `within N cycles` / `within N ms` conjunction of the watchdog
    /// liveness gate (readiness gate 1): folds the counter and deadline
    /// bounds into `continue_cond` and returns the folded register. A bound
    /// without its measurement input (no counter phi / no start clock) is
    /// skipped — the CALLER must refuse that combination before calling.
    fn watchdog_bounds_conj(
        &mut self,
        out: &mut String,
        indent: &str,
        wd: &crate::ast::top::WatchdogSpec,
        counter_reg: Option<&str>,
        start_reg: Option<&str>,
        mut continue_cond: String,
    ) -> String {
        if let Some(cyc) = wd.cycles_bound {
            if let Some(counter) = counter_reg {
                let exp = self.fun.gen_reg();
                writeln!(
                    out,
                    "{}{} = icmp slt i64 {}, {}",
                    indent, exp, counter, cyc as i64
                )
                .ok();
                let andr = self.fun.gen_reg();
                writeln!(
                    out,
                    "{}{} = and i1 {}, {}",
                    indent, andr, continue_cond, exp
                )
                .ok();
                continue_cond = andr;
            }
        }
        if let Some(secs) = wd.deadline_ns {
            if let Some(start) = start_reg {
                let nsym = if self.ctx.defn_params.contains_key("rt_now_ns") {
                    "rt_now_ns"
                } else {
                    "__briev_now"
                };
                let nst = if self.ctx.defn_takes_state(nsym) {
                    "%state"
                } else {
                    ""
                };
                let now = self.fun.gen_reg();
                writeln!(out, "{}{} = call i64 @{}({})", indent, now, nsym, nst).ok();
                let el = self.fun.gen_reg();
                writeln!(out, "{}{} = sub i64 {}, {}", indent, el, now, start).ok();
                let db = self.fun.gen_reg();
                writeln!(out, "{}{} = add i64 0, {}", indent, db, secs as i64).ok();
                let exp = self.fun.gen_reg();
                writeln!(out, "{}{} = icmp slt i64 {}, {}", indent, exp, el, db).ok();
                let andr = self.fun.gen_reg();
                writeln!(
                    out,
                    "{}{} = and i1 {}, {}",
                    indent, andr, continue_cond, exp
                )
                .ok();
                continue_cond = andr;
            }
        }
        continue_cond
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn emit_watchdog_gate(
        &mut self,
        out: &mut String,
        indent: &str,
        wd: &crate::ast::top::WatchdogSpec,
        g: &WatchdogGateLabels<'_>,
    ) {
        self.fun.invalidate_state_value_cache();
        let n = self.fun.txn_counter;
        self.fun.txn_counter += 1;
        let fire_label = format!(".wsf_{}", n);
        let cond_reg = self.emit_expr(out, &wd.condition, indent);
        let bool_reg = self.as_bool_reg(out, indent, &cond_reg);
        let counter_reg = g.counter_reg.as_deref();
        let start_reg = g.start_reg.as_deref();
        let continue_cond =
            self.watchdog_bounds_conj(out, indent, wd, counter_reg, start_reg, bool_reg);
        writeln!(
            out,
            "{}br i1 {}, label %{}, label %{}",
            indent, continue_cond, g.hold_label, fire_label
        )
        .ok();
        writeln!(out, "{}:", fire_label).ok();
        self.fun.cur_block = Some(fire_label.clone());
        if let Some(on_fire) = &wd.on_fire {
            let call_reg = self.fun.gen_reg();
            let args: Vec<Expr> = match &on_fire.arg {
                Some(name) => vec![Expr::Identifier(name.clone())],
                None => Vec::new(),
            };
            self.emit_user_call(out, &call_reg, &on_fire.handler, &args, indent);
        } else if wd.is_required {
            let wd_state = self.ctx.state_prefix("watchdog_fail");
            writeln!(out, "{}call i64 @watchdog_fail({wd_state})", indent).ok();
        }
        writeln!(out, "{}br label %{}", indent, g.exit_label).ok();
        writeln!(out, "{}:", g.hold_label).ok();
        self.fun.cur_block = Some(g.hold_label.to_string());
        self.fun.invalidate_state_value_cache();
    }

    /// Readiness gate 1: the lightweight-async phase does not run the bodies
    /// through the sequential path, so a watchdog there would drop silently —
    /// refuse it loudly.
    fn refuse_lightweight_watchdogs(&self) {
        for (name, wd) in &self.ctx.async_phase_watchdogs {
            if wd.is_some() {
                eprintln!(
                    "error: node '{}' declares a watchdog, but its async dispatch is \
the lightweight variant, which does not run the watchdog gate. Give the node a \
bounded counter with increments (a counter-fold dispatch honors the watchdog).",
                    name
                );
                std::process::exit(1);
            }
        }
    }

    /// Readiness gate 1: the phase-entry clock for `within N ms` watchdog
    /// deadlines (captured once when any async node carries one).
    fn async_phase_deadline_start(&mut self, out: &mut String) -> Option<String> {
        let any = self
            .ctx
            .async_phase_watchdogs
            .iter()
            .any(|(_, w)| w.as_ref().map_or(false, |w| w.deadline_ns.is_some()));
        if !any {
            return None;
        }
        let nsym = if self.ctx.defn_params.contains_key("rt_now_ns") {
            "rt_now_ns"
        } else {
            "__briev_now"
        };
        let nst = if self.ctx.defn_takes_state(nsym) {
            "%state"
        } else {
            ""
        };
        let s = self.fun.gen_reg();
        writeln!(out, "  {} = call i64 @{}({})", s, nsym, nst).ok();
        Some(s)
    }

    /// Readiness gate 1: the per-async-node watchdog gate — after the node's
    /// body, continue while ?[cond] holds; on false fire the handler and
    /// halt the main convergence loop (`.end` — the Family-H phase is
    /// sequential, so the halt is deterministic). `within N cycles` is
    /// refused: the async phase has no counter.
    fn emit_async_node_watchdog_gate(
        &mut self,
        out: &mut String,
        name: &str,
        wd: &crate::ast::top::WatchdogSpec,
        deadline_start: Option<&str>,
    ) {
        if wd.cycles_bound.is_some() {
            eprintln!(
                "error: node '{}' declares a watchdog `within {} cycles`, but its \
dispatch is the async phase — a cycle bound needs a counter-fold dispatch (a bounded \
counter with increments). Give the node a bounded counter or drop the cycles bound.",
                name,
                wd.cycles_bound.unwrap()
            );
            std::process::exit(1);
        }
        let hold = format!(".wsh_{}", name);
        let g = WatchdogGateLabels {
            counter_reg: None,
            start_reg: deadline_start,
            hold_label: &hold,
            exit_label: ".end",
        };
        self.emit_watchdog_gate(out, "  ", wd, &g);
    }
}
